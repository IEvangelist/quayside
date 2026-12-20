//! One path through every layer of an image: each layer that added it, changed it, wrote it again
//! unchanged, or deleted it, and how it was deleted (a whiteout, a whited-out or emptied folder,
//! or a file taking the place of a folder above it).

use std::sync::Arc;

use serde::Serialize;

use super::{
    index::{Entry, Kind, LayerIndex, normalize},
    tree::differs,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryChange {
    Added,
    Modified,
    /// Written again with the same contents and metadata: no change, but the bytes are stored twice.
    Unchanged,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RemovalCause {
    /// `.wh.<name>` for the path itself.
    Whiteout,
    /// `.wh.<name>` for a folder above it.
    FolderWhiteout,
    /// `.wh..wh..opq` in a folder above it, emptying that folder before the layer adds its own files.
    Opaque,
    /// A file or link took the place of a folder above it.
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sighting {
    /// Position in the chain, base first.
    pub layer: usize,
    pub change: HistoryChange,
    /// What the layer wrote, or for a removal what it removed (`index::Kind` as a number).
    pub kind: u8,
    pub size: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: i64,
    pub link: String,
    pub cause: Option<RemovalCause>,
    /// The path the removal came from: the whited-out or emptied folder, or the file that replaced one.
    pub via: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHistory {
    pub path: String,
    pub sightings: Vec<Sighting>,
    /// Whether the path is in the image's final filesystem.
    pub present: bool,
}

fn sighting(layer: usize, change: HistoryChange, e: &Entry, cause: Option<(RemovalCause, String)>) -> Sighting {
    let (cause, via) = cause.map_or((None, None), |(c, v)| (Some(c), Some(v)));
    Sighting { layer, change, kind: e.kind as u8, size: e.size, mode: e.mode, uid: e.uid, gid: e.gid, mtime: e.mtime, link: e.link.clone(), cause, via }
}

/// Folders above `path`, nearest first: `a/b/c` gives `a/b`, then `a`.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(path.rsplit_once('/').map(|(d, _)| d), |d| d.rsplit_once('/').map(|(p, _)| p))
}

/// What removes `path` in `layer`, if anything, in the order overlay filesystems apply them.
fn removal(layer: &LayerIndex, path: &str) -> Option<(RemovalCause, String)> {
    let has = |list: &[String], p: &str| list.binary_search_by(|s| s.as_str().cmp(p)).is_ok();
    if has(&layer.whiteouts, path) {
        return Some((RemovalCause::Whiteout, path.to_string()));
    }
    ancestors(path)
        .find_map(|dir| {
            if has(&layer.whiteouts, dir) {
                Some(RemovalCause::FolderWhiteout)
            } else if has(&layer.opaque, dir) {
                Some(RemovalCause::Opaque)
            } else if layer.find(dir).is_some_and(|e| e.kind != Kind::Dir) {
                Some(RemovalCause::Replaced)
            } else {
                None
            }
            .map(|cause| (cause, dir.to_string()))
        })
}

/// Every layer in `layers` (base first, all read) that touched `path`. Folders list only the
/// layers that added, changed or removed them; files also list layers that wrote them again
/// unchanged, since those copies take space too.
pub fn history(layers: &[Arc<LayerIndex>], path: &str) -> FileHistory {
    let path = normalize(path).unwrap_or_default();
    let mut sightings = Vec::new();
    let mut current: Option<&Entry> = None;
    for (n, layer) in layers.iter().enumerate() {
        let before = current;
        let removed = before.and_then(|_| removal(layer, &path));
        match layer.find(&path) {
            Some(e) => {
                let change = match before {
                    None => HistoryChange::Added,
                    Some(b) if differs(b, e) => HistoryChange::Modified,
                    Some(_) => HistoryChange::Unchanged,
                };
                if change != HistoryChange::Unchanged || e.kind != Kind::Dir {
                    sightings.push(sighting(n, change, e, None));
                }
                current = Some(e);
            }
            None => {
                if let (Some(b), Some(cause)) = (before, removed) {
                    sightings.push(sighting(n, HistoryChange::Removed, b, Some(cause)));
                    current = None;
                }
            }
        }
    }
    FileHistory { present: current.is_some(), path, sightings }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::index::tests::{index_of, layer};

    fn chain(layers: &[&[(&str, &str)]]) -> Vec<Arc<LayerIndex>> {
        layers.iter().map(|items| Arc::new(index_of(&layer(items)).index)).collect()
    }

    /// Each sighting as `layer change [cause via]`.
    fn story(h: &FileHistory) -> Vec<String> {
        h.sightings
            .iter()
            .map(|s| {
                let change = format!("{:?}", s.change).to_lowercase();
                match (&s.cause, &s.via) {
                    (Some(c), Some(v)) => format!("{} {change} {c:?} {v}", s.layer),
                    _ => format!("{} {change}", s.layer),
                }
            })
            .collect()
    }

    #[test]
    fn writes_are_added_modified_or_unchanged() {
        let layers = chain(&[&[("etc/", ""), ("etc/motd", "hello")], &[("etc/motd", "hello")], &[("etc/motd", "welcome")], &[("usr/bin/x", "x")]]);
        let h = history(&layers, "/etc/motd");
        assert_eq!(h.path, "etc/motd");
        assert_eq!(story(&h), ["0 added", "1 unchanged", "2 modified"]);
        assert_eq!(h.sightings[2].size, 7);
        assert!(h.present);
    }

    #[test]
    fn removals_say_how_they_happened() {
        let layers = chain(&[
            &[("etc/", ""), ("etc/motd", "hi"), ("var/cache/apk/index", "i"), ("opt/tool/bin", "b")],
            &[("etc/.wh.motd", ""), ("var/cache/apk/.wh..wh..opq", ""), ("opt/.wh.tool", "")],
            &[("etc/motd", "back"), ("var/cache/apk/index", "i"), ("opt/tool/bin", "b")],
            &[("var/cache", "a file now"), ("opt/tool/.wh..wh..opq", ""), ("opt/tool/bin", "b2")],
        ]);
        assert_eq!(story(&history(&layers, "etc/motd")), ["0 added", "1 removed Whiteout etc/motd", "2 added"]);
        let index = history(&layers, "var/cache/apk/index");
        assert_eq!(story(&index), ["0 added", "1 removed Opaque var/cache/apk", "2 added", "3 removed Replaced var/cache"]);
        assert_eq!(index.sightings[1].size, 1, "a removal describes what was removed");
        assert!(!index.present);
        // Emptied and refilled in the same layer: a write, compared with what was there before.
        assert_eq!(story(&history(&layers, "opt/tool/bin")), ["0 added", "1 removed FolderWhiteout opt/tool", "2 added", "3 modified"]);
    }

    #[test]
    fn folders_skip_unchanged_rewrites_and_unknown_paths_have_no_history() {
        let layers = chain(&[&[("usr/", ""), ("usr/a", "a")], &[("usr/", ""), ("usr/b", "b")], &[("usr/.wh.a", "")]]);
        assert_eq!(story(&history(&layers, "usr")), ["0 added"]);
        assert_eq!(story(&history(&layers, "usr/a")), ["0 added", "2 removed Whiteout usr/a"]);
        let none = history(&layers, "nowhere/at/all");
        assert!(none.sightings.is_empty() && !none.present);
        // Whiting out something that isn't there removes nothing.
        let ghost = chain(&[&[("a", "1")], &[(".wh.b", "")]]);
        assert!(history(&ghost, "b").sightings.is_empty());
    }
}
