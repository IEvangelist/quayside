//! The filesystem as of a layer: either that layer's own changes, or everything up to it merged
//! the way overlay filesystems do (whiteouts delete, opaque folders hide what was below), with
//! each path marked added, modified or removed by the chosen layer.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Bound,
    sync::Arc,
};

use serde::Serialize;

use super::index::{Entry, Kind, LayerIndex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    None = 0,
    Added = 1,
    Modified = 2,
    Removed = 3,
}

/// One row of the tree, as a JSON array to keep large trees small:
/// `[name, parent, kind, change, size, mode, uid, gid, mtime, link, layer]`. `parent` is the
/// index of an earlier node (or -1 for the root), `layer` the position in the chain the path's
/// contents come from (or -1 for folders that are only implied by their contents).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node(pub String, pub i32, pub u8, pub u8, pub u64, pub u32, pub u32, pub u32, pub i64, pub String, pub i32);

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub added: u32,
    pub modified: u32,
    pub removed: u32,
    pub added_bytes: u64,
    pub modified_bytes: u64,
    pub removed_bytes: u64,
    /// Files, links and other non-folders shown (not counting removed ones), and their size.
    pub files: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerTree {
    pub nodes: Vec<Node>,
    /// False when earlier layers aren't read yet, so this layer's files can't be marked added
    /// or modified (only its deletions are known).
    pub baseline: bool,
    pub totals: Totals,
}

/// Each path's current version: (position in the chain, entry index in that layer).
pub(super) type Merged<'a> = BTreeMap<&'a str, (usize, usize)>;

fn under<'a>(map: &Merged<'a>, dir: &str) -> Vec<(&'a str, (usize, usize))> {
    let prefix = format!("{dir}/");
    map.range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded)).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, v)| (*k, *v)).collect()
}

fn remove_under(map: &mut Merged<'_>, dir: &str) {
    for (k, _) in under(map, dir) {
        map.remove(k);
    }
}

pub(super) fn apply<'a>(map: &mut Merged<'a>, layers: &'a [Arc<LayerIndex>], n: usize) {
    let layer = &layers[n];
    for dir in &layer.opaque {
        remove_under(map, dir);
    }
    for path in &layer.whiteouts {
        map.remove(path.as_str());
        remove_under(map, path);
    }
    for (i, e) in layer.entries.iter().enumerate() {
        // A file or link replacing a folder takes everything that was inside it.
        if e.kind != Kind::Dir && map.get(e.path.as_str()).is_some_and(|&(l, j)| layers[l].entries[j].kind == Kind::Dir) {
            remove_under(map, &e.path);
        }
        map.insert(e.path.as_str(), (n, i));
    }
}

pub(super) fn merged(layers: &[Arc<LayerIndex>], upto: usize) -> Merged<'_> {
    let mut map = Merged::new();
    for n in 0..upto {
        apply(&mut map, layers, n);
    }
    map
}

/// Whether a later version of a path differs from the one below it in a way people care about.
pub(super) fn differs(before: &Entry, after: &Entry) -> bool {
    before.kind != after.kind
        || before.mode != after.mode
        || before.uid != after.uid
        || before.gid != after.gid
        || before.link != after.link
        || (after.kind == Kind::File && (before.size != after.size || before.hash != after.hash))
}

struct Item<'a> {
    entry: Option<&'a Entry>,
    layer: i32,
    change: Change,
}

/// Builds the tree for layer `n` of `layers` (base first). `layers` holds the indexes that are
/// available; `None` for an earlier layer that isn't read yet, which only the own-layer view
/// tolerates.
pub fn build(layers: &[Option<Arc<LayerIndex>>], n: usize, merged_view: bool) -> Option<LayerTree> {
    let own = layers.get(n)?.as_ref()?;
    let baseline = layers[..n].iter().all(Option::is_some);
    if merged_view && !baseline {
        return None;
    }
    let present: Vec<Arc<LayerIndex>> = if baseline { layers[..=n].iter().map(|l| l.clone().unwrap_or_default()).collect() } else { vec![own.clone()] };
    let current = if baseline { n } else { 0 };
    let base = if baseline { merged(&present, current) } else { Merged::new() };
    let entry_at = |(l, i): (usize, usize)| &present[l].entries[i];

    let mut items: BTreeMap<&str, Item> = BTreeMap::new();
    let change_of = |e: &Entry| match base.get(e.path.as_str()) {
        _ if !baseline => Change::None,
        None => Change::Added,
        Some(&at) if differs(entry_at(at), e) => Change::Modified,
        Some(_) => Change::None,
    };
    if merged_view {
        let mut all = base.clone();
        apply(&mut all, &present, current);
        for (path, at) in all {
            let e = entry_at(at);
            let change = if at.0 == current { change_of(e) } else { Change::None };
            items.insert(path, Item { entry: Some(e), layer: at.0 as i32, change });
        }
    } else {
        for e in &own.entries {
            items.insert(e.path.as_str(), Item { entry: Some(e), layer: n as i32, change: change_of(e) });
        }
    }

    // What this layer deleted: whiteouts, and whatever an opaque folder hides.
    let mut removed: Vec<(&str, Option<(usize, usize)>)> = Vec::new();
    if baseline {
        for path in &own.whiteouts {
            if let Some((k, &at)) = base.get_key_value(path.as_str()) {
                removed.push((k, Some(at)));
            }
            removed.extend(under(&base, path).into_iter().map(|(k, at)| (k, Some(at))));
        }
        for dir in &own.opaque {
            removed.extend(under(&base, dir).into_iter().filter(|(k, _)| own.find(k).is_none()).map(|(k, at)| (k, Some(at))));
        }
    } else {
        removed.extend(own.whiteouts.iter().map(|p| (p.as_str(), None)));
    }
    for (path, at) in removed {
        items.entry(path).or_insert(Item { entry: at.map(entry_at), layer: at.map_or(-1, |a| if baseline { a.0 as i32 } else { -1 }), change: Change::Removed });
    }

    Some(tree(items, baseline))
}

fn tree(items: BTreeMap<&str, Item>, baseline: bool) -> LayerTree {
    let mut nodes: Vec<Node> = Vec::with_capacity(items.len() + 64);
    let mut index: HashMap<&str, usize> = HashMap::with_capacity(items.len());
    let mut totals = Totals::default();

    fn parent_of<'p>(nodes: &mut Vec<Node>, index: &mut HashMap<&'p str, usize>, path: &'p str) -> i32 {
        let Some((dir, _)) = path.rsplit_once('/') else { return -1 };
        if let Some(&i) = index.get(dir) {
            return i as i32;
        }
        // A folder only implied by what's inside it.
        let parent = parent_of(nodes, index, dir);
        let name = dir.rsplit('/').next().unwrap_or(dir).to_string();
        nodes.push(Node(name, parent, Kind::Dir as u8, Change::None as u8, 0, 0, 0, 0, 0, String::new(), -1));
        index.insert(dir, nodes.len() - 1);
        (nodes.len() - 1) as i32
    }

    // Sorted paths put every folder before what's inside it, so parents always come first.
    for (path, item) in &items {
        let parent = parent_of(&mut nodes, &mut index, path);
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        let node = match item.entry {
            Some(e) => Node(name, parent, e.kind as u8, item.change as u8, e.size, e.mode, e.uid, e.gid, e.mtime, e.link.clone(), item.layer),
            None => Node(name, parent, Kind::Other as u8, item.change as u8, 0, 0, 0, 0, 0, String::new(), item.layer),
        };
        let is_dir = node.2 == Kind::Dir as u8;
        if !is_dir {
            let size = node.4;
            match item.change {
                Change::Added => {
                    totals.added += 1;
                    totals.added_bytes += size;
                }
                Change::Modified => {
                    totals.modified += 1;
                    totals.modified_bytes += size;
                }
                Change::Removed => {
                    totals.removed += 1;
                    totals.removed_bytes += size;
                }
                Change::None => {}
            }
            if item.change != Change::Removed {
                totals.files += 1;
                totals.bytes += size;
            }
        }
        nodes.push(node);
        index.insert(path, nodes.len() - 1);
    }

    // Folder sizes are what's inside them. Children always come after their parent, so a reverse
    // pass sees every subtree whole before adding it to the folder above.
    let removed = Change::Removed as u8;
    for i in (0..nodes.len()).rev() {
        let parent = nodes[i].1;
        if parent < 0 {
            continue;
        }
        let p = parent as usize;
        if nodes[i].3 == removed && nodes[p].3 != removed {
            continue;
        }
        nodes[p].4 += nodes[i].4;
    }
    LayerTree { nodes, baseline, totals }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::index::tests::{index_of, layer};

    fn chain(layers: &[&[(&str, &str)]]) -> Vec<Option<Arc<LayerIndex>>> {
        layers.iter().map(|items| Some(Arc::new(index_of(&layer(items)).index))).collect()
    }

    /// Every node as `path change`, with `+` added, `~` modified, `-` removed and nothing for unchanged.
    fn marks(tree: &LayerTree) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        for node in &tree.nodes {
            let path = if node.1 < 0 { node.0.clone() } else { format!("{}/{}", paths[node.1 as usize].split(' ').next().unwrap(), node.0) };
            let mark = ["", " +", " ~", " -"][node.3 as usize];
            paths.push(format!("{path}{mark}"));
        }
        paths
    }

    fn base() -> Vec<(&'static str, &'static str)> {
        vec![("etc/", ""), ("etc/motd", "hello"), ("etc/hosts", "localhost"), ("var/", ""), ("var/cache/", ""), ("var/cache/a", "a"), ("var/cache/b", "b")]
    }

    #[test]
    fn a_layer_alone_marks_what_it_added_changed_and_deleted() {
        let layers = chain(&[&base(), &[("etc/", ""), ("etc/hosts", "127.0.0.1"), ("etc/motd", "hello"), ("etc/new", "n"), ("etc/.wh.gone", ""), ("var/.wh.cache", "")]]);
        let tree = build(&layers, 1, false).unwrap();
        assert!(tree.baseline);
        assert_eq!(marks(&tree), ["etc", "etc/hosts ~", "etc/motd", "etc/new +", "var", "var/cache -", "var/cache/a -", "var/cache/b -"]);
        assert_eq!((tree.totals.added, tree.totals.modified, tree.totals.removed), (1, 1, 2));
        assert_eq!(tree.totals.removed_bytes, 2);
    }

    #[test]
    fn opaque_folders_hide_everything_below_them_that_isnt_added_again() {
        let layers = chain(&[&base(), &[("var/cache/.wh..wh..opq", ""), ("var/cache/b", "b2")]]);
        let own = build(&layers, 1, false).unwrap();
        assert_eq!(marks(&own), ["var", "var/cache", "var/cache/a -", "var/cache/b ~"]);
        let all = build(&layers, 1, true).unwrap();
        assert_eq!(marks(&all), ["etc", "etc/hosts", "etc/motd", "var", "var/cache", "var/cache/a -", "var/cache/b ~"]);
    }

    #[test]
    fn everything_up_to_a_layer_merges_in_order() {
        let layers = chain(&[&base(), &[("etc/.wh.motd", "")], &[("etc/motd", "back"), ("opt/tool", "t")]]);
        let at_two = build(&layers, 1, true).unwrap();
        assert_eq!(marks(&at_two), ["etc", "etc/hosts", "etc/motd -", "var", "var/cache", "var/cache/a", "var/cache/b"]);
        let at_three = build(&layers, 2, true).unwrap();
        assert_eq!(marks(&at_three), ["etc", "etc/hosts", "etc/motd +", "opt", "opt/tool +", "var", "var/cache", "var/cache/a", "var/cache/b"]);
        // The implied `opt` folder has no layer of its own; files point at the layer holding them.
        let opt = at_three.nodes.iter().find(|n| n.0 == "opt").unwrap();
        assert_eq!(opt.10, -1);
        assert_eq!(at_three.nodes.iter().find(|n| n.0 == "hosts").unwrap().10, 0);
        assert_eq!(opt.4, 1, "folders are as big as what's inside them");
    }

    #[test]
    fn identical_rewrites_are_not_changes() {
        let mut again = base();
        again.retain(|(p, _)| *p != "var/cache/a");
        let layers = chain(&[&base(), &again]);
        assert!(build(&layers, 1, false).unwrap().nodes.iter().all(|n| n.3 == Change::None as u8));
    }

    #[test]
    fn a_file_replacing_a_folder_takes_its_contents() {
        let layers = chain(&[&base(), &[("var/cache", "now a file")]]);
        assert_eq!(marks(&build(&layers, 1, true).unwrap()), ["etc", "etc/hosts", "etc/motd", "var", "var/cache ~"]);
    }

    #[test]
    fn without_earlier_layers_only_deletions_are_known() {
        let mut layers = chain(&[&base(), &[("etc/new", "n"), ("etc/.wh.motd", "")]]);
        layers[0] = None;
        assert!(build(&layers, 1, true).is_none());
        let tree = build(&layers, 1, false).unwrap();
        assert!(!tree.baseline);
        assert_eq!(marks(&tree), ["etc", "etc/motd -", "etc/new"]);
    }
}
