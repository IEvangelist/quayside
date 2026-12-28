//! Sizes: what each disk's file takes on the drive, and what's used inside it, read with `df` in
//! the distro or WSL Containers session that has it while that runs. The looks inside only read:
//! `df`, the distro's memory cgroup and `/proc/meminfo`, as the distro's default user.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;

use crate::engine::cli;

/// How long a look inside one distro or session may take. They run side by side, after the page
/// already shows what it read from outside, so a slow WSL fills rows in late rather than holding
/// the page up.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// What a disk's file takes on the drive.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FileSize {
    /// Bytes allocated on the drive: less than the length for a sparse file.
    pub on_disk: u64,
    pub length: u64,
    pub sparse: bool,
}

/// The file's length, what it takes on the drive and whether it's sparse. None when it's gone.
pub fn file_size(path: &Path) -> Option<FileSize> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
        use windows_sys::Win32::{
            Foundation::SetLastError,
            Storage::FileSystem::{FILE_ATTRIBUTE_SPARSE_FILE, GetCompressedFileSizeW, INVALID_FILE_SIZE},
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut high = 0u32;
        // SAFETY: `wide` is NUL-terminated and outlives the call; `high` receives the upper half.
        // The last error is cleared first, since INVALID_FILE_SIZE is also a size's lower half.
        let low = unsafe {
            SetLastError(0);
            GetCompressedFileSizeW(wide.as_ptr(), &mut high)
        };
        let allocated = if low == INVALID_FILE_SIZE && std::io::Error::last_os_error().raw_os_error().unwrap_or(0) != 0 {
            meta.len()
        } else {
            (u64::from(high) << 32) | u64::from(low)
        };
        Some(FileSize { on_disk: allocated, length: meta.len(), sparse: meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0 })
    }
    #[cfg(not(windows))]
    {
        Some(FileSize { on_disk: meta.len(), length: meta.len(), sparse: false })
    }
}

/// One file system as `df -kP` printed it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Df {
    pub mount: String,
    pub size: u64,
    pub used: u64,
    pub free: u64,
}

/// The VM's memory as `/proc/meminfo` gives it, from inside any distro (they share one kernel).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemInside {
    pub total_bytes: u64,
    /// Held by programs: what isn't free and isn't cache.
    pub used_bytes: u64,
    /// The page cache and reclaimable kernel memory, which Reclaim Now gives back.
    pub cache_bytes: u64,
    pub free_bytes: u64,
}

/// What a look inside a distro or session found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub df: Vec<Df>,
    /// The distro's own memory, from its cgroup (`isolateDistroCgroup`, on by default).
    pub cgroup_bytes: Option<u64>,
    pub memory: Option<MemInside>,
}

impl Probe {
    pub fn at(&self, mount: &str) -> Option<&Df> {
        self.df.iter().find(|d| d.mount == mount)
    }
}

/// The looks inside a running distro: `/` and a data disk's mount, the distro's cgroup and the VM's
/// memory. Lines start with what they are, so the parser never guesses.
pub const DISTRO_PROBE: &str = "for m in / /mnt/quayside-data; do df -kP \"$m\" 2>/dev/null | tail -n +2 | sed 's/^/df /'; done\necho \"cgroup $(cat /sys/fs/cgroup/memory.current 2>/dev/null)\"\ngrep -E '^(MemTotal|MemFree|Buffers|Cached|SReclaimable|Shmem):' /proc/meminfo\n";

/// The same inside WSL Containers' session, whose images and containers are on `/var/lib/docker`.
pub const SESSION_PROBE: &str =
    "df -kP /var/lib/docker 2>/dev/null | tail -n +2 | sed 's/^/df /'\ngrep -E '^(MemTotal|MemFree|Buffers|Cached|SReclaimable|Shmem):' /proc/meminfo\n";

/// Reads what a probe printed. A mount listed twice (a folder that isn't a mount point reports the
/// file system it's on) keeps its first line.
pub fn parse_probe(text: &str) -> Probe {
    let mut probe = Probe::default();
    let mut mem = std::collections::HashMap::<String, u64>::new();
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["df", _fs, size, used, free, _capacity, mount @ ..] if !mount.is_empty() => {
                let kib = |s: &str| s.parse::<u64>().ok().map(|k| k.saturating_mul(1024));
                let mount = mount.join(" ");
                if let (Some(size), Some(used), Some(free)) = (kib(size), kib(used), kib(free))
                    && !probe.df.iter().any(|d| d.mount == mount)
                {
                    probe.df.push(Df { mount, size, used, free });
                }
            }
            ["cgroup", bytes] => probe.cgroup_bytes = bytes.parse().ok(),
            [key, value, ..] if key.ends_with(':') => {
                if let Ok(kib) = value.parse::<u64>() {
                    mem.insert(key.trim_end_matches(':').to_string(), kib.saturating_mul(1024));
                }
            }
            _ => {}
        }
    }
    probe.memory = mem_inside(&mem);
    probe
}

fn mem_inside(mem: &std::collections::HashMap<String, u64>) -> Option<MemInside> {
    let get = |k: &str| mem.get(k).copied().unwrap_or(0);
    let total = *mem.get("MemTotal")?;
    let free = get("MemFree");
    // Shared memory sits in Cached but isn't given back by dropping caches.
    let cache = (get("Buffers") + get("Cached") + get("SReclaimable")).saturating_sub(get("Shmem"));
    let used = total.saturating_sub(free).saturating_sub(cache);
    Some(MemInside { total_bytes: total, used_bytes: used, cache_bytes: cache, free_bytes: free })
}

/// The arguments that run `script` in `distro` as its default user, with nothing on its command
/// line but the script.
pub fn in_distro(distro: &str, script: &str) -> Vec<String> {
    ["-d", distro, "--exec", "sh", "-c", script].iter().map(|s| s.to_string()).collect()
}

/// The arguments that run `script` in WSL Containers' session `session`, as root.
pub fn in_session(session: &str, script: &str) -> Vec<String> {
    ["--session", session, "system", "session", "run", "sh", "-c", script].iter().map(|s| s.to_string()).collect()
}

/// Runs a probe, giving up quietly after `PROBE_TIMEOUT`: a look that doesn't answer leaves the
/// numbers unknown rather than holding up the page.
pub async fn run(exe: &Path, args: Vec<String>) -> Option<Probe> {
    let out = cli::capture(exe, &args, PROBE_TIMEOUT).await.ok()?;
    let probe = parse_probe(&out.stdout);
    (out.success || !probe.df.is_empty() || probe.memory.is_some()).then_some(probe)
}

/// A distro or session to look into, and where its answer goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Distro(String),
    Session(String),
}

/// Looks inside every target at once.
pub async fn probe_all(wsl: &Path, wslc: Option<&Path>, targets: &[Target]) -> Vec<(Target, Option<Probe>)> {
    let mut set = tokio::task::JoinSet::new();
    for (index, target) in targets.iter().enumerate() {
        let (exe, args): (PathBuf, Vec<String>) = match target {
            Target::Distro(name) => (wsl.to_path_buf(), in_distro(name, DISTRO_PROBE)),
            Target::Session(name) => match wslc {
                Some(wslc) => (wslc.to_path_buf(), in_session(name, SESSION_PROBE)),
                None => continue,
            },
        };
        set.spawn(async move { (index, run(&exe, args).await) });
    }
    let mut found: Vec<Option<Probe>> = vec![None; targets.len()];
    while let Some(joined) = set.join_next().await {
        if let Ok((index, probe)) = joined {
            found[index] = probe;
        }
    }
    targets.iter().cloned().zip(found).collect()
}

/// About what compacting frees: what the file takes less what's used inside, less what ext4 and
/// the VHDX format keep for themselves. None while what's used inside isn't known.
pub fn reclaimable(on_disk: u64, used: Option<u64>) -> Option<u64> {
    let used = used?;
    Some(on_disk.saturating_sub(used.saturating_add(used / 20).saturating_add(256 << 20)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_distro_probe() {
        // As Alpine's BusyBox prints it, with a data disk mounted and a mount that isn't one.
        let text = "df /dev/sdh 1055762868 318228 1001741168 1% /\r\ndf /dev/sdj 33554432 12582912 20971520 38% /mnt/quayside-data\ndf /dev/sdh 1055762868 318228 1001741168 1% /\ncgroup 11862016\nMemTotal:       28555088 kB\nMemFree:        19268468 kB\nMemAvailable:   26441692 kB\nBuffers:          845424 kB\nCached:          6156664 kB\nShmem:             81240 kB\nSReclaimable:     597928 kB\n";
        let p = parse_probe(text);
        assert_eq!(p.df.len(), 2, "a mount listed twice keeps its first line");
        assert_eq!(p.at("/").map(|d| d.used), Some(318_228 * 1024));
        assert_eq!(p.at("/mnt/quayside-data").map(|d| (d.size, d.free)), Some((33_554_432 * 1024, 20_971_520 * 1024)));
        assert_eq!(p.cgroup_bytes, Some(11_862_016));
        let m = p.memory.unwrap();
        assert_eq!(m.total_bytes, 28_555_088 * 1024);
        assert_eq!(m.cache_bytes, (845_424 + 6_156_664 + 597_928 - 81_240) * 1024, "shared memory isn't cache that drops");
        assert_eq!(m.used_bytes + m.cache_bytes + m.free_bytes, m.total_bytes);
    }

    #[test]
    fn unknown_parts_stay_unknown() {
        let p = parse_probe("cgroup \ndf: /mnt/quayside-data: can't find mount point\n");
        assert_eq!((p.df.len(), p.cgroup_bytes, p.memory), (0, None, None), "cgroup v1 prints nothing after the word");
        assert_eq!(parse_probe("").memory, None);
    }

    #[test]
    fn probes_only_read_and_pass_nothing_through_a_shell() {
        let args = in_distro("Ubuntu-24.04", DISTRO_PROBE);
        assert_eq!(args[..5], ["-d", "Ubuntu-24.04", "--exec", "sh", "-c"], "no -u root: a look needs no more than the distro's default user");
        let session = in_session("wslc-cli-me", SESSION_PROBE);
        assert_eq!(session[..5], ["--session", "wslc-cli-me", "system", "session", "run"]);
        for script in [DISTRO_PROBE, SESSION_PROBE] {
            for word in ["rm ", "echo 1", "> /", "mount ", "fstrim", "kill"] {
                assert!(!script.contains(word), "a probe must only read: {word}");
            }
        }
    }

    #[test]
    fn reclaimable_leaves_room_for_the_file_system() {
        const GIB: u64 = 1 << 30;
        assert_eq!(reclaimable(46 * GIB, Some(12 * GIB)), Some(46 * GIB - 12 * GIB - 12 * GIB / 20 - (256 << 20)));
        assert_eq!(reclaimable(GIB, Some(GIB)), Some(0), "never negative");
        assert_eq!(reclaimable(10 * GIB, None), None);
    }
}
