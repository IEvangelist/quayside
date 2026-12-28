//! Two images side by side: what containers from each start with, which layers they share, and
//! how their merged filesystems differ. Layers with the same `diff_id` hold the same bytes, so a
//! path whose current version comes from the same entry of a shared layer is equal without
//! looking any further.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound,
    sync::Arc,
};

use serde::Serialize;

use super::{
    archive::RunConfig,
    index::{Entry, Kind, LayerIndex, normalize},
    tree::Merged,
};

pub const ADDED: u8 = 1;
pub const CHANGED: u8 = 2;
pub const REMOVED: u8 = 3;

/// What differs about a changed path, as bits of a row's `what`.
pub const DIFF_KIND: u8 = 1;
pub const DIFF_SIZE: u8 = 2;
pub const DIFF_CONTENT: u8 = 4;
pub const DIFF_MODE: u8 = 8;
pub const DIFF_OWNER: u8 = 16;
pub const DIFF_LINK: u8 = 32;

/// One image with its layers read: `chain` holds their diff_ids and `instructions` the step
/// that made each (or an empty string), base first.
pub struct Image<'a> {
    pub chain: &'a [String],
    pub layers: &'a [Arc<LayerIndex>],
    pub instructions: &'a [String],
}

// ───────────── What the images are ─────────────

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OsRelease {
    pub id: String,
    pub name: String,
    pub version: String,
    pub pretty: String,
}

impl OsRelease {
    /// Reads `/etc/os-release`: `KEY=value` lines, values optionally quoted.
    pub fn parse(text: &str) -> Option<OsRelease> {
        let mut os = OsRelease::default();
        for line in text.lines() {
            let Some((key, raw)) = line.trim().split_once('=') else { continue };
            let raw = raw.trim();
            let value = raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')).or_else(|| raw.strip_prefix('\'').and_then(|v| v.strip_suffix('\''))).unwrap_or(raw);
            let value = value.replace("\\\"", "\"").replace("\\$", "$").replace("\\\\", "\\");
            match key {
                "ID" => os.id = value,
                "NAME" => os.name = value,
                "VERSION_ID" => os.version = value,
                "PRETTY_NAME" => os.pretty = value,
                _ => {}
            }
        }
        (!os.id.is_empty() || !os.name.is_empty() || !os.pretty.is_empty()).then_some(os)
    }

    pub fn label(&self) -> String {
        if !self.pretty.is_empty() {
            return self.pretty.clone();
        }
        let name = if self.name.is_empty() { &self.id } else { &self.name };
        if self.version.is_empty() { name.clone() } else { format!("{name} {}", self.version) }
    }
}

/// Finds the base OS from `/etc/os-release` (or `/usr/lib/os-release`), following links.
/// `read` returns the first bytes of a file entry in a layer.
pub fn os_release(map: &Merged, layers: &[Arc<LayerIndex>], read: &dyn Fn(usize, &Entry) -> Option<Vec<u8>>) -> Option<OsRelease> {
    for start in ["etc/os-release", "usr/lib/os-release"] {
        let mut path = start.to_string();
        for _ in 0..8 {
            let Some(&(l, i)) = map.get(path.as_str()) else { break };
            let entry = &layers[l].entries[i];
            match entry.kind {
                Kind::Symlink => {
                    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
                    let target = if entry.link.starts_with('/') { entry.link.clone() } else { format!("{dir}/{}", entry.link) };
                    let Some(next) = normalize(&target) else { break };
                    path = next;
                }
                Kind::File | Kind::Hardlink => return read(l, entry).and_then(|bytes| OsRelease::parse(&String::from_utf8_lossy(&bytes))),
                _ => break,
            }
        }
    }
    None
}

/// A setting on each side, `None` where that image doesn't have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pair {
    pub key: String,
    pub a: Option<String>,
    pub b: Option<String>,
}

impl Pair {
    pub fn changed(&self) -> bool {
        self.a != self.b
    }
}

/// Every key in either map, in order, with each side's value.
fn pairs(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<Pair> {
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter().map(|k| Pair { key: k.clone(), a: a.get(k).cloned(), b: b.get(k).cloned() }).collect()
}

fn env_map(config: Option<&RunConfig>) -> BTreeMap<String, String> {
    let lines = config.map(|c| c.env.as_slice()).unwrap_or_default();
    lines.iter().map(|line| line.split_once('=').map_or_else(|| (line.clone(), String::new()), |(k, v)| (k.to_string(), v.to_string()))).collect()
}

fn set_map(items: Option<&[String]>) -> BTreeMap<String, String> {
    items.unwrap_or_default().iter().map(|i| (i.clone(), String::new())).collect()
}

/// An exec-form list as a Dockerfile writes it: `["node", "server.js"]`.
fn argv(items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| serde_json::to_string(items).unwrap_or_default())
}

fn text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_string())
}

/// What's known about one image before its files are compared.
pub struct About<'a> {
    pub platform: Option<String>,
    pub config: Option<&'a RunConfig>,
    pub os: Option<OsRelease>,
    /// Every layer's uncompressed size, added up.
    pub bytes: u64,
    pub layers: usize,
}

/// The semantic side of a comparison. Every list holds both images' values by key; a key whose
/// values match is unchanged. Package lists can join these the same way, by name.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Semantic {
    pub os: [Option<OsRelease>; 2],
    pub platform: [Option<String>; 2],
    pub bytes: [u64; 2],
    pub layers: [usize; 2],
    /// Whether each image's run settings are known; one that isn't has no values below.
    pub config: [bool; 2],
    /// `entrypoint`, `cmd`, `user`, `workdir`, `stopSignal` and `healthcheck`, where either has one.
    pub settings: Vec<Pair>,
    pub env: Vec<Pair>,
    pub labels: Vec<Pair>,
    pub ports: Vec<Pair>,
    pub volumes: Vec<Pair>,
}

pub fn semantic(a: About, b: About) -> Semantic {
    let setting = |key: &str, get: fn(&RunConfig) -> Option<String>| Pair { key: key.to_string(), a: a.config.and_then(get), b: b.config.and_then(get) };
    let settings = [
        setting("entrypoint", |c| argv(&c.entrypoint)),
        setting("cmd", |c| argv(&c.cmd)),
        setting("user", |c| text(&c.user)),
        setting("workdir", |c| text(&c.working_dir)),
        setting("stopSignal", |c| text(&c.stop_signal)),
        setting("healthcheck", |c| argv(&c.healthcheck)),
    ]
    .into_iter()
    .filter(|p| p.a.is_some() || p.b.is_some())
    .collect();
    let labels = |c: Option<&RunConfig>| c.map(|c| c.labels.clone()).unwrap_or_default();
    Semantic {
        settings,
        env: pairs(&env_map(a.config), &env_map(b.config)),
        labels: pairs(&labels(a.config), &labels(b.config)),
        ports: pairs(&set_map(a.config.map(|c| c.exposed_ports.as_slice())), &set_map(b.config.map(|c| c.exposed_ports.as_slice()))),
        volumes: pairs(&set_map(a.config.map(|c| c.volumes.as_slice())), &set_map(b.config.map(|c| c.volumes.as_slice()))),
        config: [a.config.is_some(), b.config.is_some()],
        os: [a.os, b.os],
        platform: [a.platform, b.platform],
        bytes: [a.bytes, b.bytes],
        layers: [a.layers, b.layers],
    }
}

// ───────────── Packages ─────────────

/// A package whose versions differ between the images, paired by type and name. A side lists
/// every version it has (an image can carry one package at several versions), or is `None`
/// when that image doesn't have the package at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageChange {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    pub a: Option<String>,
    pub b: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageDiff {
    /// By type, then name.
    pub changes: Vec<PackageChange>,
    /// Packages with the same versions in both.
    pub unchanged: u32,
}

/// Pairs two package lists by type and name; a package differs when its set of versions does.
pub fn diff_packages(a: &[crate::sbom::Package], b: &[crate::sbom::Package]) -> PackageDiff {
    fn versions(list: &[crate::sbom::Package]) -> BTreeMap<(&str, &str), BTreeSet<&str>> {
        let mut map: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
        for p in list {
            map.entry((p.kind.as_str(), p.name.as_str())).or_default().insert(p.version.as_str());
        }
        map
    }
    let (va, vb) = (versions(a), versions(b));
    let keys: BTreeSet<&(&str, &str)> = va.keys().chain(vb.keys()).collect();
    let joined = |v: Option<&BTreeSet<&str>>| v.map(|v| v.iter().copied().collect::<Vec<_>>().join(", "));
    let mut diff = PackageDiff::default();
    for key in keys {
        let (x, y) = (va.get(key), vb.get(key));
        if x == y {
            diff.unchanged += 1;
            continue;
        }
        diff.changes.push(PackageChange { kind: key.0.to_string(), name: key.1.to_string(), a: joined(x), b: joined(y) });
    }
    diff
}

// ───────────── Layers ─────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LayerStatus {
    /// The same layer in both: nothing to compare.
    Shared,
    /// A layer in each, in the same place between shared ones, with different contents.
    Changed,
    /// Only in the second image.
    Added,
    /// Only in the first image.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerRef {
    /// Position in its image, base first.
    pub index: usize,
    pub diff_id: String,
    /// Uncompressed size.
    pub size: u64,
    /// Files, links and other non-folders in the layer, deletions not counted.
    pub files: u32,
    pub instruction: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LayerPair {
    pub status: LayerStatus,
    pub a: Option<LayerRef>,
    pub b: Option<LayerRef>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerTotals {
    pub shared: u32,
    pub shared_bytes: u64,
    pub changed: u32,
    pub added: u32,
    pub removed: u32,
    /// Bytes of layers only one image has (changed ones included).
    pub only_bytes: [u64; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LayerDiff {
    pub pairs: Vec<LayerPair>,
    pub totals: LayerTotals,
}

fn layer_ref(image: &Image, index: usize) -> LayerRef {
    let layer = &image.layers[index];
    LayerRef {
        index,
        diff_id: image.chain[index].clone(),
        size: layer.tar_size,
        files: layer.entries.iter().filter(|e| e.kind != Kind::Dir).count() as u32,
        instruction: image.instructions.get(index).cloned().unwrap_or_default(),
    }
}

/// Lines two chains of layer IDs up by their longest run of shared layers in order: each item is a
/// position in either chain or both. Both positions with the same ID is a shared layer; both with
/// different IDs is a layer that changed between two shared ones; one alone was added or removed.
pub fn align(a: &[String], b: &[String]) -> Vec<(Option<usize>, Option<usize>)> {
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * (m + 1) + j] = if a[i] == b[j] { lcs[(i + 1) * (m + 1) + j + 1] + 1 } else { lcs[(i + 1) * (m + 1) + j].max(lcs[i * (m + 1) + j + 1]) };
        }
    }
    let mut matches = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * (m + 1) + j] >= lcs[i * (m + 1) + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    matches.push((n, m));

    let mut aligned = Vec::with_capacity(n.max(m));
    let (mut i, mut j) = (0, 0);
    for (mi, mj) in matches {
        let (gap_a, gap_b) = (mi - i, mj - j);
        for k in 0..gap_a.max(gap_b) {
            aligned.push(((k < gap_a).then_some(i + k), (k < gap_b).then_some(j + k)));
        }
        if mi < n {
            aligned.push((Some(mi), Some(mj)));
        }
        (i, j) = (mi + 1, mj + 1);
    }
    aligned
}

/// Lines the two chains up by their longest run of shared layers in order; between two shared
/// layers, the ones each image has there pair up as changed, and the rest are added or removed.
pub fn diff_layers(a: &Image, b: &Image) -> LayerDiff {
    let mut pairs = Vec::new();
    let mut totals = LayerTotals::default();
    for (x, y) in align(a.chain, b.chain) {
        let left = x.map(|i| layer_ref(a, i));
        let right = y.map(|j| layer_ref(b, j));
        let status = match (x, y) {
            (Some(i), Some(j)) if a.chain[i] == b.chain[j] => {
                totals.shared += 1;
                totals.shared_bytes += left.as_ref().map_or(0, |l| l.size);
                pairs.push(LayerPair { status: LayerStatus::Shared, a: left, b: right });
                continue;
            }
            (Some(_), Some(_)) => {
                totals.changed += 1;
                LayerStatus::Changed
            }
            (Some(_), None) => {
                totals.removed += 1;
                LayerStatus::Removed
            }
            _ => {
                totals.added += 1;
                LayerStatus::Added
            }
        };
        totals.only_bytes[0] += left.as_ref().map_or(0, |l| l.size);
        totals.only_bytes[1] += right.as_ref().map_or(0, |r| r.size);
        pairs.push(LayerPair { status, a: left, b: right });
    }
    LayerDiff { pairs, totals }
}

// ───────────── Files ─────────────

/// `[path, change, kind, sizeA, sizeB, modeA, modeB, layerA, layerB, what, linkA, linkB]`: one
/// path that differs between the merged filesystems, as a JSON array to keep long lists small.
/// The layers are positions in each image (-1 on the side without the path), and `what` holds
/// the `DIFF_*` bits of a changed path.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileRow(pub String, pub u8, pub u8, pub u64, pub u64, pub u32, pub u32, pub i32, pub i32, pub u8, pub String, pub String);

impl FileRow {
    /// `added`, `removed` or `changed`.
    pub fn change(&self) -> &'static str {
        match self.1 {
            ADDED => "added",
            REMOVED => "removed",
            _ => "changed",
        }
    }

    /// What differs about a changed path, in words.
    pub fn differences(&self) -> Vec<&'static str> {
        [(DIFF_KIND, "type"), (DIFF_SIZE, "size"), (DIFF_CONTENT, "content"), (DIFF_MODE, "permissions"), (DIFF_OWNER, "owner"), (DIFF_LINK, "link target")]
            .into_iter()
            .filter(|(bit, _)| self.9 & bit != 0)
            .map(|(_, word)| word)
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTotals {
    pub added: u32,
    pub added_bytes: u64,
    pub removed: u32,
    pub removed_bytes: u64,
    pub changed: u32,
    /// The changed files' size in each image.
    pub changed_bytes: [u64; 2],
    /// Files that are the same in both.
    pub unchanged: u32,
    /// Files, links and other non-folders in each merged filesystem, and their size.
    pub files: [u32; 2],
    pub bytes: [u64; 2],
}

fn what_differs(x: &Entry, y: &Entry) -> u8 {
    let mut what = 0;
    if x.kind != y.kind {
        what |= DIFF_KIND;
    }
    if x.kind == Kind::File && y.kind == Kind::File {
        if x.size != y.size {
            what |= DIFF_SIZE;
        }
        if x.hash != y.hash {
            what |= DIFF_CONTENT;
        }
    }
    if x.mode != y.mode {
        what |= DIFF_MODE;
    }
    if x.uid != y.uid || x.gid != y.gid {
        what |= DIFF_OWNER;
    }
    if x.link != y.link {
        what |= DIFF_LINK;
    }
    what
}

fn has_children(map: &Merged, dir: &str) -> bool {
    let prefix = format!("{dir}/");
    map.range::<str, _>((Bound::Included(prefix.as_str()), Bound::Unbounded)).next().is_some_and(|(k, _)| k.starts_with(&prefix))
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Compares two merged filesystems (from `tree::merged`). Folders show up only when they're
/// empty and on one side, or their own access changed; otherwise their files speak for them.
/// Rows come grouped by folder, folders in path order. `None` when `cancelled` says to stop.
pub fn diff_files(a: &Image, b: &Image, ma: &Merged, mb: &Merged, cancelled: &dyn Fn() -> bool) -> Option<(Vec<FileRow>, FileTotals)> {
    use std::cmp::Ordering;
    let mut rows = Vec::new();
    let mut totals = FileTotals::default();
    let (mut ia, mut ib) = (ma.iter().peekable(), mb.iter().peekable());
    fn entry_of<'a>(image: &Image<'a>, (l, i): (usize, usize)) -> &'a Entry {
        &image.layers[l].entries[i]
    }
    let mut steps = 0u32;
    loop {
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(8192) && cancelled() {
            return None;
        }
        let order = match (ia.peek(), ib.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some((pa, _)), Some((pb, _))) => pa.cmp(pb),
        };
        match order {
            Ordering::Less => {
                let (path, &at) = ia.next()?;
                let e = entry_of(a, at);
                if e.kind == Kind::Dir {
                    if !has_children(ma, path) {
                        rows.push(FileRow(format!("/{path}"), REMOVED, e.kind as u8, 0, 0, e.mode, 0, at.0 as i32, -1, 0, String::new(), String::new()));
                    }
                    continue;
                }
                totals.files[0] += 1;
                totals.bytes[0] += e.size;
                totals.removed += 1;
                totals.removed_bytes += e.size;
                rows.push(FileRow(format!("/{path}"), REMOVED, e.kind as u8, e.size, 0, e.mode, 0, at.0 as i32, -1, 0, e.link.clone(), String::new()));
            }
            Ordering::Greater => {
                let (path, &at) = ib.next()?;
                let e = entry_of(b, at);
                if e.kind == Kind::Dir {
                    if !has_children(mb, path) {
                        rows.push(FileRow(format!("/{path}"), ADDED, e.kind as u8, 0, 0, 0, e.mode, -1, at.0 as i32, 0, String::new(), String::new()));
                    }
                    continue;
                }
                totals.files[1] += 1;
                totals.bytes[1] += e.size;
                totals.added += 1;
                totals.added_bytes += e.size;
                rows.push(FileRow(format!("/{path}"), ADDED, e.kind as u8, 0, e.size, 0, e.mode, -1, at.0 as i32, 0, String::new(), e.link.clone()));
            }
            Ordering::Equal => {
                let ((path, &at_a), (_, &at_b)) = (ia.next()?, ib.next()?);
                let (x, y) = (entry_of(a, at_a), entry_of(b, at_b));
                for (side, e) in [x, y].into_iter().enumerate() {
                    if e.kind != Kind::Dir {
                        totals.files[side] += 1;
                        totals.bytes[side] += e.size;
                    }
                }
                // The same entry of the same layer: identical, whatever it holds.
                let shared = a.chain[at_a.0] == b.chain[at_b.0] && at_a.1 == at_b.1;
                let what = if shared { 0 } else { what_differs(x, y) };
                if what == 0 {
                    if y.kind != Kind::Dir {
                        totals.unchanged += 1;
                    }
                    continue;
                }
                if y.kind != Kind::Dir || x.kind != Kind::Dir {
                    totals.changed += 1;
                    totals.changed_bytes[0] += x.size;
                    totals.changed_bytes[1] += y.size;
                }
                rows.push(FileRow(format!("/{path}"), CHANGED, y.kind as u8, x.size, y.size, x.mode, y.mode, at_a.0 as i32, at_b.0 as i32, what, x.link.clone(), y.link.clone()));
            }
        }
    }
    rows.sort_by(|x, y| folder(&x.0).cmp(folder(&y.0)).then_with(|| x.0.cmp(&y.0)));
    Some((rows, totals))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{
        index::tests::{index_of, layer},
        tree,
    };

    fn indexes(layers: &[&[(&str, &str)]]) -> (Vec<String>, Vec<Arc<LayerIndex>>) {
        layers
            .iter()
            .map(|items| {
                let indexed = index_of(&layer(items));
                (indexed.diff_id, Arc::new(indexed.index))
            })
            .unzip()
    }

    struct Built {
        chain: Vec<String>,
        layers: Vec<Arc<LayerIndex>>,
        instructions: Vec<String>,
    }

    impl Built {
        fn new(layers: &[&[(&str, &str)]]) -> Built {
            let (chain, layers) = indexes(layers);
            let instructions = (0..chain.len()).map(|i| format!("RUN step {}", i + 1)).collect();
            Built { chain, layers, instructions }
        }
        fn image(&self) -> Image<'_> {
            Image { chain: &self.chain, layers: &self.layers, instructions: &self.instructions }
        }
    }

    /// Each row as `+ /path`, `- /path` or `~ /path (bits)`.
    fn files(a: &Built, b: &Built) -> (Vec<String>, FileTotals) {
        let (ma, mb) = (tree::merged(&a.layers, a.layers.len()), tree::merged(&b.layers, b.layers.len()));
        let (rows, totals) = diff_files(&a.image(), &b.image(), &ma, &mb, &|| false).unwrap();
        let shown = rows
            .iter()
            .map(|r| match r.1 {
                ADDED => format!("+ {}", r.0),
                REMOVED => format!("- {}", r.0),
                _ => format!("~ {} ({})", r.0, r.9),
            })
            .collect();
        (shown, totals)
    }

    fn base() -> Vec<(&'static str, &'static str)> {
        vec![("etc/", ""), ("etc/motd", "hello"), ("etc/hosts", "localhost"), ("var/", ""), ("var/cache/", ""), ("var/cache/a", "a"), ("var/cache/b", "b")]
    }

    #[test]
    fn identical_images_have_no_differences() {
        let a = Built::new(&[&base(), &[("app/main.js", "one")]]);
        let (rows, totals) = files(&a, &a);
        assert!(rows.is_empty());
        assert_eq!((totals.unchanged, totals.files, totals.bytes), (5, [5, 5], [19, 19]));
    }

    #[test]
    fn files_are_added_removed_and_changed_by_content() {
        let a = Built::new(&[&base(), &[("app/", ""), ("app/main.js", "one"), ("app/old.js", "x")]]);
        let b = Built::new(&[&base(), &[("app/", ""), ("app/main.js", "three"), ("app/new.js", "y"), ("app/same", "s")], &[("app/same", "s")]]);
        let (rows, totals) = files(&a, &b);
        assert_eq!(rows, ["~ /app/main.js (6)", "+ /app/new.js", "- /app/old.js", "+ /app/same"]);
        assert_eq!((totals.added, totals.removed, totals.changed, totals.changed_bytes), (2, 1, 1, [3, 5]));
        // Rewritten with the same bytes in a later layer: still the same file.
        let c = Built::new(&[&base(), &[("app/", ""), ("app/main.js", "one"), ("app/old.js", "x")], &[("app/main.js", "one")]]);
        assert!(files(&a, &c).0.is_empty());
    }

    #[test]
    fn whiteouts_and_opaque_folders_are_merged_before_comparing() {
        let a = Built::new(&[&base()]);
        let b = Built::new(&[&base(), &[("etc/.wh.motd", ""), ("var/cache/.wh..wh..opq", ""), ("var/cache/c", "c")]]);
        let (rows, totals) = files(&a, &b);
        assert_eq!(rows, ["- /etc/motd", "- /var/cache/a", "- /var/cache/b", "+ /var/cache/c"]);
        assert_eq!((totals.removed, totals.removed_bytes, totals.added), (3, 7, 1));
        // A deleted folder takes everything in it; an emptied one shows up once, as a folder.
        let gone = Built::new(&[&base(), &[("var/.wh.cache", "")]]);
        assert_eq!(files(&a, &gone).0, ["- /var/cache/a", "- /var/cache/b"]);
        let emptied = Built::new(&[&base(), &[("var/cache/.wh..wh..opq", "")]]);
        assert_eq!(files(&a, &emptied).0, ["- /var/cache/a", "- /var/cache/b"]);
        assert_eq!(files(&emptied, &a).0, ["+ /var/cache/a", "+ /var/cache/b"]);
        let empty_dir = Built::new(&[&base(), &[("srv/", "")]]);
        assert_eq!(files(&a, &empty_dir).0, ["+ /srv"]);
    }

    #[test]
    fn mode_owner_kind_and_link_changes_are_told_apart() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut add = |path: &str, mode: u32, uid: u64, kind: tar::EntryType, link: Option<&str>, body: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_path(path).unwrap();
            h.set_mode(mode);
            h.set_uid(uid);
            h.set_gid(uid);
            h.set_entry_type(kind);
            if let Some(link) = link {
                h.set_link_name(link).unwrap();
            }
            h.set_size(body.len() as u64);
            h.set_cksum();
            tar.append(&h, body).unwrap();
        };
        add("bin/run", 0o755, 0, tar::EntryType::Regular, None, b"#!");
        add("etc/conf", 0o644, 1000, tar::EntryType::Regular, None, b"c");
        add("etc/link", 0o777, 0, tar::EntryType::Symlink, Some("conf"), b"");
        add("srv", 0o755, 0, tar::EntryType::Directory, None, b"");
        let changed = index_of(&tar.into_inner().unwrap());
        let a = Built::new(&[&[("bin/run", "#!"), ("etc/conf", "c"), ("etc/link", "-> other"), ("srv", "a file")]]);
        let b = Built { chain: vec![changed.diff_id], layers: vec![Arc::new(changed.index)], instructions: vec![String::new()] };
        let (rows, _) = files(&a, &b);
        let bits = |path: &str| rows.iter().find(|r| r.contains(&format!(" {path} "))).cloned().unwrap_or_default();
        assert_eq!(bits("/bin/run"), "~ /bin/run (8)", "mode only");
        assert_eq!(bits("/etc/conf"), "~ /etc/conf (16)", "owner only");
        assert_eq!(bits("/etc/link"), "~ /etc/link (32)", "link target only");
        assert!(bits("/srv").contains(&format!("({})", DIFF_KIND | DIFF_MODE)), "file became a folder: {rows:?}");
    }

    #[test]
    fn shared_layers_line_up_and_the_rest_pair_by_position() {
        let a = Built::new(&[&base(), &[("app/a", "1")], &[("app/b", "2")], &[("app/c", "3")]]);
        let b = Built::new(&[&base(), &[("app/a", "1")], &[("app/b", "two")], &[("app/c", "3")], &[("app/d", "4")]]);
        let diff = diff_layers(&a.image(), &b.image());
        let statuses: Vec<_> = diff.pairs.iter().map(|p| (p.status, p.a.as_ref().map(|l| l.index), p.b.as_ref().map(|l| l.index))).collect();
        assert_eq!(
            statuses,
            [
                (LayerStatus::Shared, Some(0), Some(0)),
                (LayerStatus::Shared, Some(1), Some(1)),
                (LayerStatus::Changed, Some(2), Some(2)),
                (LayerStatus::Shared, Some(3), Some(3)),
                (LayerStatus::Added, None, Some(4)),
            ]
        );
        let t = &diff.totals;
        assert_eq!((t.shared, t.changed, t.added, t.removed), (3, 1, 1, 0));
        assert_eq!(t.shared_bytes, a.layers[0].tar_size + a.layers[1].tar_size + a.layers[3].tar_size);
        assert_eq!(diff.pairs[2].b.as_ref().unwrap().instruction, "RUN step 3");

        let unrelated = Built::new(&[&[("x", "x")]]);
        let diff = diff_layers(&a.image(), &unrelated.image());
        assert_eq!(diff.pairs.iter().map(|p| p.status).collect::<Vec<_>>(), [LayerStatus::Changed, LayerStatus::Removed, LayerStatus::Removed, LayerStatus::Removed]);
    }

    #[test]
    fn os_release_is_found_through_links() {
        let release = "NAME=\"Alpine Linux\"\nID=alpine\nVERSION_ID=3.22.2\nPRETTY_NAME=\"Alpine Linux v3.22\"\n";
        let tar = layer(&[("etc/os-release", "-> ../usr/lib/os-release"), ("usr/lib/os-release", release)]);
        let layers = vec![Arc::new(index_of(&tar).index)];
        let map = tree::merged(&layers, 1);
        let read = |_: usize, e: &Entry| Some(tar[e.offset as usize..(e.offset + e.size) as usize].to_vec());
        let os = os_release(&map, &layers, &read).unwrap();
        assert_eq!((os.id.as_str(), os.version.as_str(), os.label()), ("alpine", "3.22.2", "Alpine Linux v3.22".to_string()));
        assert_eq!(OsRelease::parse("ID=debian\nVERSION_ID='12'\n").unwrap().label(), "debian 12");
        assert!(OsRelease::parse("# nothing").is_none());
    }

    #[test]
    fn packages_pair_by_type_and_name_and_differ_by_their_versions() {
        let p = |kind: &str, name: &str, version: &str| crate::sbom::Package {
            name: name.into(),
            version: version.into(),
            kind: kind.into(),
            licenses: Vec::new(),
            path: None,
            layer: None,
            purl: None,
        };
        let a = [p("apk", "musl", "1.2.5-r10"), p("apk", "zlib", "1.3.1-r2"), p("npm", "ms", "2.1.3"), p("npm", "ms", "2.0.0"), p("npm", "debug", "4.3.7"), p("apk", "busybox", "1.37.0-r18")];
        let b = [p("apk", "musl", "1.2.5-r10"), p("apk", "zlib", "1.3.1-r3"), p("npm", "ms", "2.1.3"), p("deb", "zlib", "1:1.2.13"), p("npm", "debug", "4.3.7"), p("npm", "debug", "4.3.7"), p("npm", "express", "5.1.0")];
        let diff = diff_packages(&a, &b);
        let shown: Vec<String> = diff.changes.iter().map(|c| format!("{} {}: {:?} -> {:?}", c.kind, c.name, c.a, c.b)).collect();
        assert_eq!(
            shown,
            [
                "apk busybox: Some(\"1.37.0-r18\") -> None",
                "apk zlib: Some(\"1.3.1-r2\") -> Some(\"1.3.1-r3\")",
                "deb zlib: None -> Some(\"1:1.2.13\")",
                "npm express: None -> Some(\"5.1.0\")",
                "npm ms: Some(\"2.0.0, 2.1.3\") -> Some(\"2.1.3\")",
            ]
        );
        // The same version found twice is still the same package.
        assert_eq!(diff.unchanged, 2, "musl and debug");
        assert_eq!(diff_packages(&a, &a).changes, []);
    }

    #[test]
    fn settings_env_labels_ports_and_volumes_pair_by_key() {
        let a = RunConfig {
            env: vec!["PATH=/usr/bin".into(), "NODE_VERSION=22.1.0".into(), "OLD=1".into()],
            cmd: vec!["node".into()],
            user: "node".into(),
            exposed_ports: vec!["3000/tcp".into()],
            labels: [("maintainer".into(), "a".into())].into(),
            ..Default::default()
        };
        let b = RunConfig {
            env: vec!["PATH=/usr/bin".into(), "NODE_VERSION=22.2.0".into(), "NEW".into()],
            cmd: vec!["node".into(), "server.js".into()],
            exposed_ports: vec!["3000/tcp".into(), "9229/tcp".into()],
            volumes: vec!["/data".into()],
            labels: [("maintainer".into(), "a".into())].into(),
            ..Default::default()
        };
        let about = |config| About { platform: Some("linux/amd64".into()), config, os: None, bytes: 1, layers: 1 };
        let s = semantic(about(Some(&a)), about(Some(&b)));
        let show = |pairs: &[Pair]| pairs.iter().map(|p| format!("{}: {:?} -> {:?}", p.key, p.a, p.b)).collect::<Vec<_>>();
        assert_eq!(show(&s.settings), ["cmd: Some(\"[\\\"node\\\"]\") -> Some(\"[\\\"node\\\",\\\"server.js\\\"]\")", "user: Some(\"node\") -> None"]);
        assert_eq!(s.env.iter().filter(|p| p.changed()).map(|p| p.key.as_str()).collect::<Vec<_>>(), ["NEW", "NODE_VERSION", "OLD"]);
        assert_eq!(s.env.iter().find(|p| p.key == "NEW").unwrap().b.as_deref(), Some(""));
        assert_eq!(s.ports.iter().filter(|p| p.changed()).map(|p| p.key.as_str()).collect::<Vec<_>>(), ["9229/tcp"]);
        assert_eq!(show(&s.volumes), ["/data: None -> Some(\"\")"]);
        assert!(!s.labels[0].changed());
        assert_eq!(s.config, [true, true]);

        let unknown = semantic(about(Some(&a)), about(None));
        assert_eq!(unknown.config, [true, false]);
        assert!(unknown.env.iter().all(|p| p.b.is_none()));
    }

    #[test]
    fn run_settings_are_read_leniently() {
        let value = serde_json::json!({
            "Env": ["A=1"], "Cmd": "node server.js", "Entrypoint": null, "User": "",
            "ExposedPorts": { "80/tcp": {} }, "Volumes": null, "Labels": { "v": 2 },
            "Healthcheck": { "Test": ["CMD", "true"] }, "WorkingDir": "/app"
        });
        let c = RunConfig::from_value(&value);
        assert_eq!((c.env, c.cmd, c.entrypoint), (vec!["A=1".to_string()], vec!["node server.js".to_string()], Vec::<String>::new()));
        assert_eq!((c.exposed_ports, c.working_dir.as_str(), c.labels["v"].as_str()), (vec!["80/tcp".to_string()], "/app", "2"));
        assert_eq!(c.healthcheck, ["CMD", "true"]);
        assert_eq!(RunConfig::from_value(&serde_json::Value::Null), RunConfig::default());
    }
}
