//! Where layer indexes and their uncompressed tars live: Quayside's cache folder, keyed by each
//! layer's `diff_id`, so a base layer shared by many images (or seen both locally and in a
//! registry) is read once. The folder is bounded; the least recently used layers go first.

use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use serde::{Serialize, de::DeserializeOwned};

use super::index::{self, LayerIndex};
use crate::locks::LockExt;

/// The most the layer cache keeps on disk. One image larger than this is still kept whole while
/// it's the one being browsed.
pub const CACHE_CAP: u64 = 4 << 30;
/// Parsed indexes kept in memory, by total entries, so switching layers and views doesn't reread them.
const MEMORY_CAP_ENTRIES: usize = 1_500_000;
/// Half-written files older than this are leftovers from a crash or a killed job.
const STALE_TEMP: Duration = Duration::from_secs(60 * 60);
const MAX_IMAGE_SUMMARIES: usize = 500;

/// The hex part of a `sha256:` digest, the only form used to name cache files, so a digest can
/// never point outside the cache.
pub fn digest_hex(digest: &str) -> io::Result<&str> {
    let hex = digest.strip_prefix("sha256:").unwrap_or_default();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(hex)
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "That isn't a layer digest."))
    }
}

#[derive(Clone)]
pub struct Cache {
    root: PathBuf,
}

static MEMORY: Mutex<Vec<(PathBuf, Arc<LayerIndex>)>> = Mutex::new(Vec::new());

impl Cache {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn tar_path(&self, diff_id: &str) -> io::Result<PathBuf> {
        Ok(self.dir("blobs").join(format!("{}.tar", digest_hex(diff_id)?)))
    }

    fn index_path(&self, diff_id: &str) -> io::Result<PathBuf> {
        Ok(self.dir("index").join(format!("{}.idx", digest_hex(diff_id)?)))
    }

    fn alias_path(&self, blob: &str) -> io::Result<PathBuf> {
        Ok(self.dir("aliases").join(digest_hex(blob)?))
    }

    /// Remembers that the compressed blob `blob` holds the layer `diff_id`, so the next archive or
    /// download that names the blob is recognized without decompressing it again.
    pub fn remember_blob(&self, blob: &str, diff_id: &str) -> io::Result<()> {
        digest_hex(diff_id)?;
        if blob == diff_id {
            return Ok(());
        }
        crate::persist::write_cache(&self.alias_path(blob)?, diff_id.as_bytes())
    }

    /// The layer a blob was found to hold: itself when it's an uncompressed layer, or what
    /// `remember_blob` recorded for a compressed one.
    pub fn layer_of_blob(&self, blob: &str) -> String {
        self.alias_path(blob)
            .ok()
            .and_then(|p| fs::read_to_string(p).ok())
            .filter(|id| digest_hex(id).is_ok())
            .unwrap_or_else(|| blob.to_string())
    }

    /// Whether a layer is ready to browse: its index and its tar are both here.
    pub fn has(&self, diff_id: &str) -> bool {
        matches!((self.index_path(diff_id), self.tar_path(diff_id)), (Ok(i), Ok(t)) if i.is_file() && t.is_file())
    }

    /// The uncompressed size of a cached layer.
    pub fn tar_size(&self, diff_id: &str) -> Option<u64> {
        fs::metadata(self.tar_path(diff_id).ok()?).ok().map(|m| m.len())
    }

    /// A new, uniquely named file for work in progress, inside the cache so it can be renamed into place.
    pub fn temp_file(&self) -> io::Result<(PathBuf, File)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = self.dir("tmp");
        fs::create_dir_all(&dir)?;
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
        let path = dir.join(format!("{}-{stamp:x}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let file = File::create(&path)?;
        Ok((path, file))
    }

    /// Moves a finished tar into place and writes its index. The tar goes first, so an index on
    /// disk always has its tar.
    pub fn commit(&self, diff_id: &str, tar: &Path, layer: &LayerIndex) -> io::Result<()> {
        let target = self.tar_path(diff_id)?;
        fs::create_dir_all(self.dir("blobs"))?;
        if target.is_file() {
            // Another job got here first with the same bytes, and a reader may have it open.
            let _ = fs::remove_file(tar);
        } else if let Err(e) = fs::rename(tar, &target) {
            let _ = fs::remove_file(tar);
            if !target.is_file() {
                return Err(e);
            }
        }
        crate::persist::write_cache(&self.index_path(diff_id)?, &index::encode(layer))
    }

    /// A layer's index, from memory when it was used recently. Marks the layer as used.
    pub fn load(&self, diff_id: &str) -> io::Result<Arc<LayerIndex>> {
        let path = self.index_path(diff_id)?;
        {
            let mut memory = MEMORY.lock_safe();
            if let Some(i) = memory.iter().position(|(p, _)| *p == path) {
                let hit = memory.remove(i);
                let layer = hit.1.clone();
                memory.push(hit);
                return Ok(layer);
            }
        }
        let layer = Arc::new(index::decode(&fs::read(&path)?)?);
        self.touch(diff_id);
        let mut memory = MEMORY.lock_safe();
        memory.retain(|(p, _)| *p != path);
        memory.push((path, layer.clone()));
        while memory.len() > 1 && memory.iter().map(|(_, l)| l.entries.len()).sum::<usize>() > MEMORY_CAP_ENTRIES {
            memory.remove(0);
        }
        Ok(layer)
    }

    /// Marks a layer as recently used, so eviction takes others first.
    pub fn touch(&self, diff_id: &str) {
        for path in [self.tar_path(diff_id), self.index_path(diff_id)].into_iter().flatten() {
            if let Ok(file) = File::options().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
        }
    }

    /// Removes the least recently used layers until the cache fits `cap`, never touching `keep`.
    /// Returns how many layers were removed.
    pub fn evict(&self, cap: u64, keep: &HashSet<String>) -> usize {
        self.sweep_temp();
        let mut layers: Vec<(SystemTime, u64, String)> = fs::read_dir(self.dir("blobs"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let hex = name.strip_suffix(".tar")?;
                let meta = e.metadata().ok()?;
                let diff_id = format!("sha256:{hex}");
                digest_hex(&diff_id).ok()?;
                let index = self.index_path(&diff_id).ok().and_then(|p| fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0);
                Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len() + index, diff_id))
            })
            .collect();
        let mut total: u64 = layers.iter().map(|l| l.1).sum();
        layers.sort();
        let mut removed = 0;
        for (_, size, diff_id) in layers {
            if total <= cap {
                break;
            }
            if keep.contains(&diff_id) {
                continue;
            }
            // A layer that's open for reading can't be deleted on Windows; it'll go next time.
            let index_gone = self.index_path(&diff_id).map(|p| fs::remove_file(&p).is_ok() || !p.exists()).unwrap_or(false);
            if index_gone && self.tar_path(&diff_id).is_ok_and(|p| fs::remove_file(p).is_ok()) {
                total = total.saturating_sub(size);
                removed += 1;
            }
        }
        let gone: Vec<PathBuf> = MEMORY.lock_safe().iter().map(|(p, _)| p.clone()).filter(|p| !p.exists()).collect();
        MEMORY.lock_safe().retain(|(p, _)| !gone.contains(p));
        // A blob's alias is only useful while its layer is here.
        for entry in fs::read_dir(self.dir("aliases")).into_iter().flatten().flatten() {
            let target = fs::read_to_string(entry.path()).unwrap_or_default();
            if !self.has(&target) {
                let _ = fs::remove_file(entry.path());
            }
        }
        removed
    }

    fn sweep_temp(&self) {
        for entry in fs::read_dir(self.dir("tmp")).into_iter().flatten().flatten() {
            let old = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE_TEMP);
            if old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn summary_path(&self, key: &str) -> io::Result<PathBuf> {
        let key = key.strip_prefix("sha256:").unwrap_or(key);
        if key.len() < 12 || key.len() > 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "That isn't an image ID."));
        }
        Ok(self.dir("images").join(format!("{}.json", key.to_ascii_lowercase())))
    }

    /// What Quayside learned about an image's layers last time, so reopening it is instant.
    pub fn load_summary<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        crate::persist::load_json(&self.summary_path(key).ok()?)
    }

    pub fn save_summary<T: Serialize>(&self, key: &str, value: &T) -> io::Result<()> {
        crate::persist::write_cache(&self.summary_path(key)?, &serde_json::to_vec_pretty(value).map_err(io::Error::other)?)?;
        let mut summaries: Vec<(SystemTime, PathBuf)> = fs::read_dir(self.dir("images"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        if summaries.len() > MAX_IMAGE_SUMMARIES {
            summaries.sort();
            for (_, path) in summaries.iter().take(summaries.len() - MAX_IMAGE_SUMMARIES) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::index::tests::{index_of, layer};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-layers-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put(cache: &Cache, items: &[(&str, &str)]) -> String {
        let tar = layer(items);
        let indexed = index_of(&tar);
        let (path, _) = cache.temp_file().unwrap();
        fs::write(&path, &tar).unwrap();
        cache.commit(&indexed.diff_id, &path, &indexed.index).unwrap();
        indexed.diff_id
    }

    #[test]
    fn layers_are_keyed_by_digest_and_nothing_else() {
        let cache = Cache::new(temp("keys"));
        let id = format!("sha256:{}", "a".repeat(64));
        assert!(cache.tar_path(&id).unwrap().ends_with(format!("blobs/{}.tar", "a".repeat(64))));
        for bad in ["sha256:../../etc", "sha256:ABC", "md5:abc", &format!("sha256:{}", "g".repeat(64)), &format!("sha256:{}/x", "a".repeat(62))] {
            assert!(cache.tar_path(bad).is_err(), "{bad}");
        }
        assert!(cache.summary_path("..\\..\\x").is_err());
        assert!(cache.summary_path("sha256:c96c11305a41").is_ok());
    }

    #[test]
    fn committed_layers_load_back_and_the_oldest_are_evicted_first() {
        let root = temp("evict");
        let cache = Cache::new(root.clone());
        let old = put(&cache, &[("old.txt", "old data")]);
        let kept = put(&cache, &[("kept.txt", "kept data")]);
        let new = put(&cache, &[("new.txt", "new data")]);
        assert!(cache.has(&old) && cache.has(&new));
        assert_eq!(cache.load(&new).unwrap().entries[0].path, "new.txt");
        let past = SystemTime::now() - Duration::from_secs(3600);
        for id in [&old, &kept] {
            File::options().write(true).open(cache.tar_path(id).unwrap()).unwrap().set_modified(past).unwrap();
        }
        let footprint = |id: &str| cache.tar_size(id).unwrap() + fs::metadata(cache.index_path(id).unwrap()).unwrap().len();
        let removed = cache.evict(footprint(&kept) + footprint(&new), &HashSet::from([kept.clone()]));
        assert_eq!(removed, 1);
        assert!(!cache.has(&old));
        assert!(cache.has(&kept), "layers in use are never evicted");
        assert!(cache.has(&new));
        let _ = fs::remove_dir_all(root);
    }

    fn shipped_index() -> LayerIndex {
        use index::{Entry, Kind};
        let entry = |path: &str, kind, size, mode, link: &str, offset, hash| Entry { path: path.into(), kind, size, mode, uid: 1000, gid: 1000, mtime: 1_740_823_200, link: link.into(), offset, hash };
        LayerIndex {
            entries: vec![
                entry("app", Kind::Dir, 0, 0o755, "", 0, 0),
                entry("app/server.js", Kind::File, 12, 0o644, "", 1536, 0x9e37_79b9_7f4a_7c15),
                entry("app/start", Kind::Symlink, 0, 0o777, "server.js", 0, 0),
            ],
            whiteouts: vec!["app/old.js".into()],
            opaque: vec!["tmp".into()],
            tar_size: 3584,
        }
    }

    #[test]
    fn layers_cached_by_0_1_2_still_load() {
        use crate::persist::fixtures;
        let image = "c96c11305a41f2dd9c4ff3e8d1e5f1f2c6a7b8e9d0a1b2c3d4e5f60718293a4b";
        let layer = "8d3ac3489996423f53d6087c81180006263b79f206d3fdec9e66f0e27ceb8759";
        let root = fixtures::state_dir(&[("v0.1.2/image-layers.json", &format!("images/{image}.json")), ("v0.1.2/layer.idx", &format!("index/{layer}.idx"))]);
        let cache = Cache::new(root.clone());
        let summary: crate::layers::ImageLayers = cache.load_summary(&format!("sha256:{image}")).expect("the summary reads");
        fixtures::assert_none_quarantined(&root);
        assert_eq!((summary.reference.as_str(), summary.platform.as_deref(), summary.remote), ("node:22-alpine", Some("linux/amd64"), false));
        assert_eq!(summary.layers.iter().map(|l| (l.size, l.ready)).collect::<Vec<_>>(), [(8_121_856, true), (3584, false)]);
        assert_eq!(summary.steps.iter().map(|s| s.layer).collect::<Vec<_>>(), [Some(0), None, Some(1)]);
        // Changing the index format means bumping index::VERSION, which makes this a miss the layer is reread for.
        assert_eq!(*cache.load(&format!("sha256:{layer}")).unwrap(), shipped_index());
        let _ = fs::remove_dir_all(root);
    }
}
