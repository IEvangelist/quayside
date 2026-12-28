//! A data disk of its own for an engine in a WSL distro: Docker Engine's images, containers,
//! volumes, build cache and daemon settings, or the k3s cluster's state, live on a dynamic ext4 VHDX
//! next to the distro's disk. Updating or resetting the distro's system disk leaves them alone, and
//! the disk's size limit can be raised (never lowered).
//!
//! - The disk is `quayside-data.vhdx`, made with the Windows virtual disk API, so its file takes
//!   only the space its data needs. A new one has a 32 GiB limit, or twice what the engine holds
//!   when existing data moves onto it; the limit goes up to 64 TiB.
//! - Quayside attaches it to WSL's VM with `wsl --mount --vhd --bare` before each start, which
//!   needs no administrator rights. WSL's system distro formats and grows it, because the k3s
//!   distro (Alpine) has no e2fsprogs.
//! - Inside the distro, `/etc/quayside/data-disk` names the disk by file system UUID and lists the
//!   folders kept on it. `/usr/local/sbin/quayside-data-mount` mounts it on `/mnt/quayside-data`
//!   and binds each folder there. dockerd and containerd require a systemd unit that runs it (the
//!   start script runs it without systemd, and before k3s), so an engine never starts on the empty
//!   folders of the system disk.
//! - `wsl --unmount` detaches a disk even while it's mounted, cutting it off under the engine. So
//!   it's unmounted inside the distro first and detached only once the kernel has no ext4 mount of
//!   it.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{
    ACTION_TIMEOUT, QUERY_TIMEOUT, cli,
    error::{EngineError, EngineResult},
    model::Support,
    strings,
};

pub const FILE_NAME: &str = "quayside-data.vhdx";
pub const LABEL: &str = "quayside-data";
pub const INITIAL_LIMIT: u64 = 32 << 30;
pub const MAX_LIMIT: u64 = 64 << 40;
pub const CONF: &str = "/etc/quayside/data-disk";
pub const MOUNT_SCRIPT: &str = "/usr/local/sbin/quayside-data-mount";
const MOUNT: &str = "/mnt/quayside-data";
const OLD: &str = ".quayside-old";
const ALREADY_ATTACHED: &str = "WSL_E_USER_VHD_ALREADY_ATTACHED";
const COPY_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

pub const DOCKER_DIRS: &[&str] = &["/var/lib/docker", "/var/lib/containerd", "/etc/docker"];
pub const K3S_DIRS: &[&str] = &["/var/lib/rancher", "/var/lib/kubelet", "/etc/rancher"];
/// k3s's image store. Alpine's tools can't copy the extended attributes its layers need, so it
/// starts empty on the data disk and k3s pulls its images again.
const K3S_SKIPPED: &str = "k3s/agent/containerd";

/// Whose data a disk holds.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    Docker,
    Kubernetes,
}

impl Owner {
    pub fn label(self) -> &'static str {
        match self {
            Owner::Docker => "Docker Engine",
            Owner::Kubernetes => "Kubernetes",
        }
    }

    pub fn dirs(self) -> &'static [&'static str] {
        match self {
            Owner::Docker => DOCKER_DIRS,
            Owner::Kubernetes => K3S_DIRS,
        }
    }
}

/// An engine's distro and the folder its disks live in.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub owner: Owner,
    pub distro: String,
    /// The distro's folder: where its `ext4.vhdx` is and a new data disk goes.
    pub base: PathBuf,
}

impl Target {
    pub fn vhdx(&self) -> PathBuf {
        self.base.join(FILE_NAME)
    }
}

// ───────────── What the distro keeps ─────────────

/// `/etc/quayside/data-disk`: plain `key=value` lines that the mount script reads with `sed`, so
/// nothing in it is ever run by a shell.
#[derive(Debug, Clone, PartialEq)]
pub struct Conf {
    pub uuid: String,
    pub vhdx: PathBuf,
    pub dirs: Vec<String>,
}

impl Conf {
    pub fn render(&self) -> String {
        format!(
            "# Written by Quayside: the data disk this engine's folders live on.\nuuid={}\nvhdx={}\ndirs={}\n",
            self.uuid,
            self.vhdx.display(),
            self.dirs.join(" ")
        )
    }

    pub fn parse(text: &str) -> Option<Conf> {
        let value = |key: &str| text.lines().find_map(|l| l.trim_end_matches('\r').strip_prefix(key)?.strip_prefix('=').map(str::to_string));
        let uuid = value("uuid").filter(|u| valid_uuid(u))?;
        let vhdx = value("vhdx").filter(|v| !v.trim().is_empty())?;
        let dirs: Vec<String> = value("dirs")?.split_whitespace().map(str::to_string).collect();
        (!dirs.is_empty()).then_some(Conf { uuid, vhdx: PathBuf::from(vhdx), dirs })
    }
}

/// A file system UUID as `blkid` prints it: hex and dashes.
pub fn valid_uuid(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A whole SCSI disk as the VM names it: `sde`, `sdaa`.
fn valid_disk(name: &str) -> bool {
    name.strip_prefix("sd").is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase()))
}

/// Mounts the disk named in the conf file and binds each folder to it. Safe to run again.
const MOUNT_SH: &str = r#"#!/bin/sh
# Written by Quayside. Mounts this engine's data disk and binds the folders it keeps there.
# Quayside attaches the disk to WSL before it starts the engine; without it this fails, so the
# engine doesn't start on the empty folders of the system disk.
conf=/etc/quayside/data-disk
uuid=$(sed -n 's/^uuid=//p' "$conf")
dirs=$(sed -n 's/^dirs=//p' "$conf")
[ -n "$uuid" ] || { echo "$conf doesn't name a data disk." >&2; exit 1; }
dev=$(findfs "UUID=$uuid" 2>/dev/null) || dev=$(blkid | grep -F "UUID=\"$uuid\"" | cut -d: -f1 | head -n 1)
[ -n "$dev" ] || { echo "Quayside's data disk isn't attached to WSL. Start the engine from Quayside." >&2; exit 1; }
mkdir -p /mnt/quayside-data
mountpoint -q /mnt/quayside-data || mount -t ext4 "$dev" /mnt/quayside-data || exit 1
for d in $dirs; do
  mkdir -p "/mnt/quayside-data$d" "$d"
  mountpoint -q "$d" || mount -o bind "/mnt/quayside-data$d" "$d" || exit 1
done
"#;

const UNIT: &str = "[Unit]\nDescription=Quayside's data disk for Docker Engine\nBefore=containerd.service docker.service\nStartLimitIntervalSec=0\n\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/usr/local/sbin/quayside-data-mount\n";
const DROP_IN: &str = "[Unit]\nRequires=quayside-data.service\nAfter=quayside-data.service\n";
const UNIT_FILES: &[&str] = &[
    "/etc/systemd/system/quayside-data.service",
    "/etc/systemd/system/docker.service.d/quayside-data.conf",
    "/etc/systemd/system/containerd.service.d/quayside-data.conf",
];

/// Installs the conf file and mount script, and for Docker Engine under systemd the unit dockerd
/// and containerd require. `$1` is the conf file's text.
fn install_script(owner: Owner) -> String {
    let mut s = format!(
        "set -e\nmkdir -p /etc/quayside /usr/local/sbin\nprintf '%s' \"$1\" > {CONF}\ncat > {MOUNT_SCRIPT} <<'QUAYSIDE'\n{MOUNT_SH}QUAYSIDE\nchmod 0755 {MOUNT_SCRIPT}\n"
    );
    if owner == Owner::Docker {
        s.push_str("if [ -d /run/systemd/system ]; then\nmkdir -p /etc/systemd/system/docker.service.d /etc/systemd/system/containerd.service.d\n");
        s.push_str(&format!("cat > {} <<'QUAYSIDE'\n{UNIT}QUAYSIDE\n", UNIT_FILES[0]));
        for drop_in in &UNIT_FILES[1..] {
            s.push_str(&format!("cat > {drop_in} <<'QUAYSIDE'\n{DROP_IN}QUAYSIDE\n"));
        }
        s.push_str("systemctl daemon-reload\nfi\n");
    }
    s
}

/// Unmounts the folders and the disk inside the distro, then waits until the kernel has no ext4
/// mount of the disk left anywhere (`/sys/fs/ext4/<disk>` is global). `$1` is the UUID.
fn unmount_script(dirs: &[String]) -> String {
    let rev: Vec<&str> = dirs.iter().rev().map(String::as_str).collect();
    format!(
        "for d in {}; do if mountpoint -q \"$d\"; then umount \"$d\" || exit 1; fi; done\nif mountpoint -q {MOUNT}; then umount {MOUNT} || exit 1; fi\n{}",
        rev.join(" "),
        GATE
    )
}

/// Fails while the disk with UUID `$1` is still mounted anywhere in the VM.
const GATE: &str = "dev=$(findfs \"UUID=$1\" 2>/dev/null) || dev=$(blkid | grep -F \"UUID=\\\"$1\\\"\" | cut -d: -f1 | head -n 1)\n[ -n \"$dev\" ] || exit 0\ni=0\nwhile [ -e \"/sys/fs/ext4/${dev#/dev/}\" ]; do\n  i=$((i+1)); [ $i -lt 40 ] || { echo \"The data disk is still in use inside WSL.\" >&2; exit 1; }\n  sleep 0.5\ndone\n";

/// Stops what uses Docker Engine's folders.
const DOCKER_STOP: &str = "if [ -d /run/systemd/system ]; then systemctl stop docker.socket docker.service containerd.service; else service docker stop; service containerd stop; fi >/dev/null 2>&1; true";

/// Copies each folder onto the disk mounted on /mnt/quayside-data. `$@` are the folders.
fn copy_script(owner: Owner) -> String {
    let copy = match owner {
        // GNU cp keeps the extended attributes and whiteouts of overlay layers.
        Owner::Docker => "cp -a \"$d/.\" \"/mnt/quayside-data$d/\"".to_string(),
        Owner::Kubernetes => format!("(cd \"$d\" && tar -cf - --exclude ./{K3S_SKIPPED} .) | (cd \"/mnt/quayside-data$d\" && tar -xpf -)"),
    };
    format!("set -e\nfor d in \"$@\"; do\n  mkdir -p \"/mnt/quayside-data$d\"\n  if [ -d \"$d\" ]; then {copy}; fi\ndone\nsync\n")
}

/// Moves each folder aside and mounts the data disk in its place.
fn swap_script(dirs: &[String]) -> String {
    format!("set -e\nfor d in {}; do\n  if [ -e \"$d\" ]; then mv \"$d\" \"$d{OLD}\"; fi\n  mkdir -p \"$d\"\ndone\n{MOUNT_SCRIPT}\n", dirs.join(" "))
}

/// Puts everything back the way it was before the data moved: unmounts, brings back each folder
/// that was moved aside, and removes Quayside's files. A folder it can't bring back is kept as it is.
fn undo_script(dirs: &[String]) -> String {
    let rev: Vec<&str> = dirs.iter().rev().map(String::as_str).collect();
    format!(
        "for d in {rev}; do if mountpoint -q \"$d\"; then umount \"$d\"; fi; done\nif mountpoint -q {MOUNT}; then umount {MOUNT}; fi\nfor d in {all}; do\n  if [ -e \"$d{OLD}\" ]; then\n    rmdir \"$d\" 2>/dev/null || true\n    if [ -e \"$d\" ]; then echo \"Kept $d{OLD}: $d isn't empty.\" >&2; else mv \"$d{OLD}\" \"$d\"; fi\n  fi\ndone\nrm -f {CONF} {MOUNT_SCRIPT} {units}\nif [ -d /run/systemd/system ]; then systemctl daemon-reload; fi\ntrue\n",
        rev = rev.join(" "),
        all = dirs.join(" "),
        units = UNIT_FILES.join(" ")
    )
}

fn cleanup_script(dirs: &[String]) -> String {
    let olds: Vec<String> = dirs.iter().map(|d| format!("\"{d}{OLD}\"")).collect();
    format!("rm -rf {}", olds.join(" "))
}

/// Checks the new disk is the empty one Quayside just made, then formats it. `$1` is the disk's
/// name, `$2` the size it should have. Prints the new file system's UUID.
const FORMAT: &str = "dev=/dev/$1\n[ \"$(cat /sys/block/$1/size)\" = \"$(($2 / 512))\" ] || { echo \"$dev isn't the size of the new data disk.\" >&2; exit 3; }\nif ls /sys/block/$1 | grep -q \"^$1\"; then echo \"$dev has partitions.\" >&2; exit 4; fi\nblkid -p \"$dev\" >/dev/null 2>&1; [ $? -eq 2 ] || { echo \"$dev already holds a file system.\" >&2; exit 5; }\nmkfs.ext4 -q -L quayside-data -m 0 -G 4096 -E lazy_itable_init=1,lazy_journal_init=1,nodiscard \"$dev\" >&2\nblkid -s UUID -o value \"$dev\"\n";

/// Checks and grows the unmounted file system with UUID `$1` to fill its disk.
const GROW: &str = "dev=$(blkid -U \"$1\") || { echo \"WSL doesn't show the data disk.\" >&2; exit 1; }\ne2fsck -f -p \"$dev\" >&2; [ $? -le 1 ] || { echo \"The data disk's file system has errors e2fsck couldn't fix.\" >&2; exit 1; }\nresize2fs \"$dev\" >&2\n";

/// How full the engine's folders are, from inside its distro. `$1` is the first folder.
const USAGE: &str = "if [ -f /etc/quayside/data-disk ]; then cat /etc/quayside/data-disk; fi\necho \"df $(df -kP \"$1\" | tail -n 1)\"\nuuid=$(sed -n 's/^uuid=//p' /etc/quayside/data-disk 2>/dev/null)\nif [ -n \"$uuid\" ]; then dev=$(findfs \"UUID=$uuid\" 2>/dev/null) && echo \"sectors $(cat /sys/class/block/${dev#/dev/}/size)\"; fi\n";

/// What the usage script printed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GuestUsage {
    pub conf: Option<Conf>,
    pub size_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    /// The data disk's device size, which is its limit.
    pub device_bytes: Option<u64>,
}

pub fn parse_usage(text: &str) -> GuestUsage {
    let mut usage = GuestUsage { conf: Conf::parse(text), ..Default::default() };
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["df", _, size, used, free, ..] => {
                let kib = |s: &str| s.parse::<u64>().ok().map(|k| k * 1024);
                (usage.size_bytes, usage.used_bytes, usage.free_bytes) = (kib(size), kib(used), kib(free));
            }
            ["sectors", n] => usage.device_bytes = n.parse::<u64>().ok().map(|s| s * 512),
            _ => {}
        }
    }
    usage
}

/// The disks the VM sees, from `ls /sys/block`.
pub fn disks(ls: &str) -> Vec<String> {
    ls.split_whitespace().filter(|n| valid_disk(n)).map(str::to_string).collect()
}

/// The one disk in `after` that wasn't in `before`.
pub fn added_disk(before: &[String], after: &[String]) -> Option<String> {
    let mut added = after.iter().filter(|d| !before.contains(d));
    match (added.next(), added.next()) {
        (Some(d), None) => Some(d.clone()),
        _ => None,
    }
}

const GIB: u64 = 1 << 30;

/// The limit for a new disk holding `used` bytes: twice that in whole GiB, and at least 32 GiB.
pub fn first_limit(used: u64) -> u64 {
    used.saturating_mul(2).div_ceil(GIB).saturating_mul(GIB).clamp(INITIAL_LIMIT, MAX_LIMIT)
}

fn human(bytes: u64) -> String {
    if bytes < GIB { format!("{} MiB", bytes.div_ceil(1 << 20)) } else { gib(bytes) }
}

fn gib(bytes: u64) -> String {
    let g = bytes as f64 / GIB as f64;
    if g >= 1024.0 {
        format!("{:.1} TiB", g / 1024.0)
    } else if g.fract() == 0.0 {
        format!("{g:.0} GiB")
    } else {
        format!("{g:.1} GiB")
    }
}

/// Why `new` can't be the disk's limit, if it can't: it only goes up, to 64 TiB, and no further
/// than the drive holding it could ever hold.
pub fn check_limit(current: u64, new: u64, drive_total: Option<u64>) -> Option<String> {
    if new <= current {
        return Some(format!("The limit only goes up, and it's {} already.", gib(current)));
    }
    if new > MAX_LIMIT {
        return Some(format!("A data disk can't be larger than {}.", gib(MAX_LIMIT)));
    }
    match drive_total {
        Some(total) if new > total => Some(format!("{} is more than the whole drive holds ({}).", gib(new), gib(total))),
        _ => None,
    }
}

/// The lines of a `wsl.exe` error worth showing, and what to do when WSL can't attach disks.
pub fn wsl_message(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
        .filter(|l| !l.is_empty() && !l.starts_with("If this error was unexpected"))
        .collect();
    if lines.iter().any(|l| l.contains("Invalid command line option") || l.contains("--mount")) {
        return "This version of WSL can't attach disks. Update it with wsl --update, then try again.".into();
    }
    lines.join(" ")
}

// ───────────── The disk file ─────────────

#[cfg(windows)]
mod vhd {
    use std::{os::windows::ffi::OsStrExt, path::Path};

    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::Vhd::*,
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn vhdx() -> VIRTUAL_STORAGE_TYPE {
        VIRTUAL_STORAGE_TYPE { DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_VHDX, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT }
    }

    fn check(code: u32) -> std::io::Result<()> {
        if code == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code as i32)) }
    }

    struct Disk(HANDLE);

    impl Drop for Disk {
        fn drop(&mut self) {
            // SAFETY: the handle came from OpenVirtualDisk or CreateVirtualDisk and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(path: &Path, access: VIRTUAL_DISK_ACCESS_MASK) -> std::io::Result<Disk> {
        let (path, kind) = (wide(path), vhdx());
        let mut handle: HANDLE = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call; the handle is closed by `Disk`.
        check(unsafe { OpenVirtualDisk(&kind, path.as_ptr(), access, OPEN_VIRTUAL_DISK_FLAG_NONE, std::ptr::null(), &mut handle) })?;
        Ok(Disk(handle))
    }

    /// A dynamic VHDX with 1 MiB blocks, so scattered writes grow the file little.
    pub fn create(path: &Path, size: u64) -> std::io::Result<()> {
        let (path, kind) = (wide(path), vhdx());
        let mut params = CREATE_VIRTUAL_DISK_PARAMETERS { Version: CREATE_VIRTUAL_DISK_VERSION_2, ..Default::default() };
        params.Anonymous.Version2 = CREATE_VIRTUAL_DISK_PARAMETERS_0_1 {
            MaximumSize: size,
            BlockSizeInBytes: 1 << 20,
            SectorSizeInBytes: 512,
            PhysicalSectorSizeInBytes: 4096,
            ..Default::default()
        };
        let mut handle: HANDLE = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call; the handle is closed by `Disk`.
        check(unsafe {
            CreateVirtualDisk(
                &kind,
                path.as_ptr(),
                VIRTUAL_DISK_ACCESS_NONE,
                std::ptr::null_mut(),
                CREATE_VIRTUAL_DISK_FLAG_NONE,
                0,
                &params,
                std::ptr::null(),
                &mut handle,
            )
        })?;
        drop(Disk(handle));
        Ok(())
    }

    /// The disk's limit. Readable while WSL doesn't have it attached.
    pub fn virtual_size(path: &Path) -> std::io::Result<u64> {
        let disk = open(path, VIRTUAL_DISK_ACCESS_GET_INFO)?;
        let mut info = GET_VIRTUAL_DISK_INFO { Version: GET_VIRTUAL_DISK_INFO_SIZE, ..Default::default() };
        let mut size = std::mem::size_of::<GET_VIRTUAL_DISK_INFO>() as u32;
        // SAFETY: `info` is as large as `size` says.
        check(unsafe { GetVirtualDiskInformation(disk.0, &mut size, &mut info, std::ptr::null_mut()) })?;
        // SAFETY: GET_VIRTUAL_DISK_INFO_SIZE fills the Size member.
        Ok(unsafe { info.Anonymous.Size.VirtualSize })
    }

    /// Raises the limit. WSL mustn't have the disk attached.
    pub fn resize(path: &Path, size: u64) -> std::io::Result<()> {
        let disk = open(path, VIRTUAL_DISK_ACCESS_GET_INFO | VIRTUAL_DISK_ACCESS_METAOPS)?;
        let mut params = RESIZE_VIRTUAL_DISK_PARAMETERS { Version: RESIZE_VIRTUAL_DISK_VERSION_1, ..Default::default() };
        params.Anonymous.Version1.NewSize = size;
        // SAFETY: `params` is valid for the call, which runs synchronously without an OVERLAPPED.
        check(unsafe { ResizeVirtualDisk(disk.0, RESIZE_VIRTUAL_DISK_FLAG_NONE, &params, std::ptr::null()) })
    }
}

#[cfg(not(windows))]
mod vhd {
    use std::path::Path;

    fn unsupported() -> std::io::Error {
        std::io::Error::new(std::io::ErrorKind::Unsupported, "data disks are Windows VHDX files")
    }

    pub fn create(_path: &Path, _size: u64) -> std::io::Result<()> {
        Err(unsupported())
    }

    pub fn virtual_size(_path: &Path) -> std::io::Result<u64> {
        Err(unsupported())
    }

    pub fn resize(_path: &Path, _size: u64) -> std::io::Result<()> {
        Err(unsupported())
    }
}

pub use vhd::virtual_size;
/// For the WSL disk live tests, which make a throwaway data disk of their own.
#[cfg(all(test, windows))]
pub use vhd::create as create_vhdx;

// ───────────── Talking to WSL ─────────────

fn wsl_exe() -> EngineResult<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]).ok_or_else(|| EngineError::Unsupported("WSL isn't available.".into()))
}

/// `sh -c <script> quayside <args>` as root in `distro`, or in WSL's system distro beside it. The
/// script is always one of this module's; values go in as positional arguments.
fn sh(system: bool, distro: &str, script: &str, args: &[&str]) -> Vec<String> {
    let mut all = if system { strings(&["--system"]) } else { Vec::new() };
    all.extend(strings(&["-d", distro, "-u", "root", "--exec", "sh", "-c", script, "quayside"]));
    all.extend(args.iter().map(|a| a.to_string()));
    all
}

async fn guest(wsl: &Path, distro: &str, script: &str, args: &[&str], timeout: Duration) -> EngineResult<String> {
    cli::run(wsl, &sh(false, distro, script, args), timeout).await
}

async fn system(wsl: &Path, distro: &str, script: &str, args: &[&str], timeout: Duration) -> EngineResult<String> {
    cli::run(wsl, &sh(true, distro, script, args), timeout).await
}

async fn attach(wsl: &Path, vhdx: &Path) -> EngineResult<()> {
    let out = cli::capture(wsl, &["--mount".into(), "--vhd".into(), vhdx.display().to_string(), "--bare".into()], Duration::from_secs(120)).await?;
    let text = format!("{}\n{}", out.stdout, out.stderr);
    if out.success || text.contains(ALREADY_ATTACHED) {
        return Ok(());
    }
    Err(EngineError::Command { message: format!("WSL couldn't attach the data disk {}.", vhdx.display()), detail: Some(wsl_message(&text)) })
}

/// Detaches the disk from WSL's VM. Only ever after the gate says nothing has it mounted.
async fn detach(wsl: &Path, vhdx: &Path) {
    let _ = cli::capture(wsl, &["--unmount".into(), vhdx.display().to_string()], Duration::from_secs(60)).await;
}

/// The conf file in a distro, if it has one.
pub async fn read_conf(wsl: &Path, distro: &str) -> EngineResult<Option<Conf>> {
    let text = guest(wsl, distro, &format!("cat {CONF} 2>/dev/null; true"), &[], QUERY_TIMEOUT).await?;
    Ok(Conf::parse(&text))
}

/// Attaches the distro's data disk to WSL, when it has one, so the engine can start. Starts the
/// distro to read which disk that is.
pub async fn attach_for(distro: &str) -> EngineResult<()> {
    if !cfg!(windows) {
        return Ok(());
    }
    let wsl = wsl_exe()?;
    let Some(conf) = read_conf(&wsl, distro).await? else { return Ok(()) };
    if !conf.vhdx.is_file() {
        return Err(EngineError::Io(format!(
            "{distro}'s data disk isn't at {} anymore. Put the file back there, then start the engine again.",
            conf.vhdx.display()
        )));
    }
    attach(&wsl, &conf.vhdx).await
}

// ───────────── Status ─────────────

/// An engine's data disk, or the distro's system disk its data is on, for Storage.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DataDisk {
    pub owner: Owner,
    pub label: String,
    pub distro: String,
    /// Its data is on a data disk of its own.
    pub separate: bool,
    /// The data disk's file, once it has one.
    pub path: Option<String>,
    /// The file's size on the Windows drive.
    pub file_bytes: Option<u64>,
    /// Read from inside the distro, only while it runs.
    pub used_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    /// How large it can grow.
    pub limit_bytes: Option<u64>,
    pub running: bool,
    #[serde(flatten)]
    pub support: Support,
}

async fn running(wsl: &Path, distro: &str) -> bool {
    let out = cli::run(wsl, &strings(&["--list", "--running", "--quiet"]), QUERY_TIMEOUT).await.unwrap_or_default();
    super::location::running_names(&out).iter().any(|n| n.eq_ignore_ascii_case(distro))
}

/// How full the engine's disk is and how large it can grow. A stopped distro isn't started just
/// to look: what's known then comes from the data disk's file.
pub async fn status(target: &Target) -> DataDisk {
    let mut disk = DataDisk {
        owner: target.owner,
        label: target.owner.label().into(),
        distro: target.distro.clone(),
        separate: false,
        path: None,
        file_bytes: None,
        used_bytes: None,
        free_bytes: None,
        limit_bytes: None,
        running: false,
        support: Support::Available,
    };
    let wsl = match wsl_exe() {
        Ok(w) if cfg!(windows) => w,
        _ => {
            disk.support = Support::Unsupported { reason: "Data disks are for engines in WSL, on Windows.".into() };
            return disk;
        }
    };
    let file = |path: &Path| std::fs::metadata(path).ok().map(|m| m.len());
    disk.running = running(&wsl, &target.distro).await;
    if disk.running {
        let usage = guest(&wsl, &target.distro, USAGE, &[target.owner.dirs()[0]], QUERY_TIMEOUT).await.map(|t| parse_usage(&t)).unwrap_or_default();
        (disk.used_bytes, disk.free_bytes) = (usage.used_bytes, usage.free_bytes);
        match usage.conf {
            Some(conf) => {
                disk.separate = true;
                disk.file_bytes = file(&conf.vhdx);
                disk.path = Some(conf.vhdx.display().to_string());
                disk.limit_bytes = usage.device_bytes.or(usage.size_bytes);
            }
            None => disk.limit_bytes = usage.size_bytes,
        }
    } else if target.vhdx().is_file() {
        disk.separate = true;
        disk.file_bytes = file(&target.vhdx());
        disk.path = Some(target.vhdx().display().to_string());
        disk.limit_bytes = virtual_size(&target.vhdx()).ok();
    }
    disk
}

// ───────────── Stopping and starting the engine ─────────────

/// What moving data or raising a limit needs from the engine that owns the disk.
pub trait Engine: Clone + Send + Sync + 'static {
    /// Stops whatever uses the engine's folders. True when it was running, so it starts again after.
    fn stop(&self) -> impl Future<Output = EngineResult<bool>> + Send;
    /// Starts it again; the data disk is attached by then.
    fn start(&self) -> impl Future<Output = EngineResult<()>> + Send;
    /// Counts of what must still be there after the data moves, compared before and after.
    fn inventory(&self) -> impl Future<Output = EngineResult<String>> + Send;
}

/// Docker Engine in its WSL distro.
#[derive(Clone)]
pub struct Docker {
    pub wsl: PathBuf,
    pub distro: String,
}

impl Docker {
    pub fn new(distro: &str) -> EngineResult<Docker> {
        Ok(Docker { wsl: wsl_exe()?, distro: distro.into() })
    }
}

impl Engine for Docker {
    async fn stop(&self) -> EngineResult<bool> {
        guest(&self.wsl, &self.distro, DOCKER_STOP, &[], ACTION_TIMEOUT).await.map(|_| true)
    }

    async fn start(&self) -> EngineResult<()> {
        super::wsl::keep_alive(&self.wsl, &self.distro);
        cli::run(&self.wsl, &super::docker::start_args(&self.distro), ACTION_TIMEOUT).await.map(drop)
    }

    async fn inventory(&self) -> EngineResult<String> {
        let script = "for i in 1 2 3 4 5 6 7 8 9 10; do docker info >/dev/null 2>&1 && break; sleep 1; done\necho \"images $(docker image ls -aq | wc -l) containers $(docker ps -aq | wc -l) volumes $(docker volume ls -q | wc -l)\"";
        guest(&self.wsl, &self.distro, script, &[], ACTION_TIMEOUT).await.map(|s| s.trim().to_string())
    }
}

/// Runs a cleanup if the work it guards ends early: failed, or cancelled by dropping its future.
struct Undo(Option<Pin<Box<dyn Future<Output = ()> + Send>>>);

impl Undo {
    fn new(f: impl Future<Output = ()> + Send + 'static) -> Undo {
        Undo(Some(Box::pin(f)))
    }

    async fn now(mut self) {
        if let Some(f) = self.0.take() {
            f.await;
        }
    }

    fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for Undo {
    fn drop(&mut self) {
        if let Some(f) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(f);
        }
    }
}

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// Unmounts the disk in the distro, waits until nothing has it mounted, and detaches it.
async fn release(wsl: &Path, distro: &str, conf: &Conf) -> EngineResult<()> {
    guest(wsl, distro, &unmount_script(&conf.dirs), &[&conf.uuid], ACTION_TIMEOUT).await.map_err(|e| EngineError::Command {
        message: format!("The data disk is still in use inside {distro}, so Quayside left it attached."),
        detail: Some(e.to_string()),
    })?;
    detach(wsl, &conf.vhdx).await;
    Ok(())
}

// ───────────── Moving data onto a data disk ─────────────

/// Moves an engine's data from its distro's system disk onto a new data disk. The engine stops
/// while it copies. Its old folders stay until it answers from the new disk with the same images,
/// containers and volumes; anything going wrong (or cancelling) puts everything back.
pub async fn separate<E: Engine>(target: &Target, engine: E, log: Log<'_>) -> EngineResult<()> {
    let wsl = wsl_exe()?;
    let distro = target.distro.as_str();
    if read_conf(&wsl, distro).await?.is_some() {
        return Err(EngineError::InvalidInput(format!("{}'s data is on a data disk of its own already.", target.owner.label())));
    }
    let vhdx = target.vhdx();
    if vhdx.exists() {
        return Err(EngineError::InvalidInput(format!("{} already exists. Move it away, then try again.", vhdx.display())));
    }
    let dirs: Vec<String> = target.owner.dirs().iter().map(|d| d.to_string()).collect();
    let used_kib = guest(&wsl, distro, "du -skx \"$@\" 2>/dev/null | awk '{s+=$1} END {print s+0}'", target.owner.dirs(), ACTION_TIMEOUT).await?;
    let used = used_kib.trim().parse::<u64>().unwrap_or(0).saturating_mul(1024);
    let limit = first_limit(used);
    super::location::ensure_room(&target.base, used)?;
    let before = if target.owner == Owner::Docker {
        engine.start().await?;
        Some(engine.inventory().await?)
    } else {
        None
    };

    log(format!("Creating a data disk that can grow to {} in {}…", gib(limit), target.base.display()));
    let listed = disks(&system(&wsl, distro, "ls /sys/block", &[], QUERY_TIMEOUT).await?);
    vhd::create(&vhdx, limit).map_err(|e| EngineError::Io(format!("Couldn't create {}: {e}", vhdx.display())))?;

    // From here on, failing or cancelling puts everything back and starts the engine again if it ran.
    let restart = Arc::new(AtomicBool::new(target.owner == Owner::Docker));
    let undo = {
        let (wsl, distro, vhdx, dirs, engine, restart) = (wsl.clone(), distro.to_string(), vhdx.clone(), dirs.clone(), engine.clone(), restart.clone());
        Undo::new(async move {
            // The patterns don't match this script's own command line, so it isn't killed too.
            let _ = guest(&wsl, &distro, "pkill -f 'cp -a .*/mnt/quayside[-]data'; pkill -f 'tar -c[f] - --exclude'; true", &[], QUERY_TIMEOUT).await;
            let _ = guest(&wsl, &distro, &undo_script(&dirs), &[], ACTION_TIMEOUT).await;
            detach(&wsl, &vhdx).await;
            let _ = std::fs::remove_file(&vhdx);
            if restart.load(Ordering::Relaxed) {
                let _ = engine.start().await;
            }
        })
    };
    let result = async {
        attach(&wsl, &vhdx).await?;
        let mut device = None;
        for _ in 0..40 {
            device = added_disk(&listed, &disks(&system(&wsl, distro, "ls /sys/block", &[], QUERY_TIMEOUT).await?));
            if device.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let device = device.ok_or_else(|| EngineError::Io("WSL attached the data disk but doesn't show it.".into()))?;
        log("Formatting it…".into());
        let uuid = system(&wsl, distro, FORMAT, &[&device, &limit.to_string()], ACTION_TIMEOUT).await?.trim().to_string();
        if !valid_uuid(&uuid) {
            return Err(EngineError::Io("Formatting the data disk didn't give it an ID.".into()));
        }
        let conf = Conf { uuid, vhdx: vhdx.clone(), dirs: dirs.clone() };

        log(format!("Stopping {}…", target.owner.label()));
        let was_running = engine.stop().await?;
        if was_running {
            restart.store(true, Ordering::Relaxed);
        }
        log(format!("Copying {} of data…", human(used)));
        guest(&wsl, distro, &format!("set -e\nmkdir -p {MOUNT}\nmount -t ext4 /dev/$1 {MOUNT}"), &[&device], ACTION_TIMEOUT).await?;
        guest(&wsl, distro, &copy_script(target.owner), target.owner.dirs(), COPY_TIMEOUT).await?;
        guest(&wsl, distro, &install_script(target.owner), &[&conf.render()], ACTION_TIMEOUT).await?;
        guest(&wsl, distro, &swap_script(&dirs), &[], ACTION_TIMEOUT).await?;
        if was_running || target.owner == Owner::Docker {
            log(format!("Starting {} from the data disk…", target.owner.label()));
            engine.start().await?;
        }
        if let Some(before) = &before {
            let after = engine.inventory().await?;
            if &after != before {
                return Err(EngineError::Command {
                    message: format!("{} didn't show the same data from the data disk, so Quayside put it back.", target.owner.label()),
                    detail: Some(format!("Before: {before}\nAfter: {after}")),
                });
            }
        }
        Ok::<(), EngineError>(())
    }
    .await;
    if let Err(e) = result {
        log("Putting the data back where it was…".into());
        undo.now().await;
        return Err(e);
    }
    undo.disarm();
    log("Removing the old copy from the system disk…".into());
    if guest(&wsl, distro, &cleanup_script(&dirs), &[], ACTION_TIMEOUT).await.is_err() {
        log(format!("Couldn't remove the old copy; it's in each folder with {OLD} added to its name."));
    }
    Ok(())
}

// ───────────── Raising the limit ─────────────

/// Raises the data disk's limit to `new` bytes (whole MiB). The engine stops while WSL lets go of
/// the disk and starts again after.
pub async fn raise<E: Engine>(target: &Target, engine: E, new: u64, log: Log<'_>) -> EngineResult<()> {
    let wsl = wsl_exe()?;
    let distro = target.distro.as_str();
    let conf = read_conf(&wsl, distro)
        .await?
        .ok_or_else(|| EngineError::InvalidInput(format!("{}'s data isn't on a data disk of its own yet.", target.owner.label())))?;
    let new = new.div_ceil(1 << 20) << 20;
    let usage = parse_usage(&guest(&wsl, distro, USAGE, &[conf.dirs[0].as_str()], QUERY_TIMEOUT).await?);
    let current = usage.device_bytes.or_else(|| virtual_size(&conf.vhdx).ok()).ok_or_else(|| EngineError::Io("Couldn't read the data disk's limit.".into()))?;
    let drive = conf.vhdx.parent().and_then(crate::storage::drive_space).map(|d| d.total_bytes);
    if let Some(reason) = check_limit(current, new, drive) {
        return Err(EngineError::InvalidInput(reason));
    }

    log(format!("Stopping {}…", target.owner.label()));
    let was_running = engine.stop().await?;
    let start_again = was_running || target.owner == Owner::Docker;
    let restart = {
        let (wsl, vhdx, engine) = (wsl.clone(), conf.vhdx.clone(), engine.clone());
        Undo::new(async move {
            let _ = attach(&wsl, &vhdx).await;
            if start_again {
                let _ = engine.start().await;
            }
        })
    };
    release(&wsl, distro, &conf).await?;
    log(format!("Raising the limit to {}…", gib(new)));
    vhd::resize(&conf.vhdx, new).map_err(|e| {
        let hint = if e.raw_os_error() == Some(32) { " Something else has the file open." } else { "" };
        EngineError::Io(format!("Couldn't raise the data disk's limit: {e}.{hint}"))
    })?;
    attach(&wsl, &conf.vhdx).await?;
    log("Growing its file system…".into());
    system(&wsl, distro, GROW, &[&conf.uuid], ACTION_TIMEOUT).await?;
    restart.disarm();
    if start_again {
        log(format!("Starting {}…", target.owner.label()));
        engine.start().await?;
    }
    Ok(())
}

// ───────────── Moving the distro ─────────────

/// Lets go of the data disk before its distro moves or is removed, if it has one: stops the
/// engine with `stop`, unmounts and detaches. Returns the conf to finish with.
pub async fn let_go(wsl: &Path, distro: &str, stop: &str) -> EngineResult<Option<Conf>> {
    let Some(conf) = read_conf(wsl, distro).await? else { return Ok(None) };
    let _ = guest(wsl, distro, stop, &[], ACTION_TIMEOUT).await;
    release(wsl, distro, &conf).await?;
    Ok(Some(conf))
}

/// Moves the data disk next to the distro's moved disk and points the distro at it.
pub async fn after_move(wsl: &Path, distro: &str, conf: Conf, to: &Path, log: Log<'_>) -> EngineResult<()> {
    let target = to.join(FILE_NAME);
    if conf.vhdx != target {
        log("Moving the data disk…".into());
        if std::fs::rename(&conf.vhdx, &target).is_err() {
            super::location::copy_one(conf.vhdx.clone(), target.clone(), log).await?;
            let _ = std::fs::remove_file(&conf.vhdx);
        }
    }
    let conf = Conf { vhdx: target, ..conf };
    guest(wsl, distro, &format!("printf '%s' \"$1\" > {CONF}"), &[&conf.render()], ACTION_TIMEOUT).await?;
    Ok(())
}

/// The stop script for Docker Engine, for moves.
pub fn docker_stop() -> &'static str {
    DOCKER_STOP
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf() -> Conf {
        Conf {
            uuid: "8eb81743-ec5f-439c-a45f-c1031edd0e01".into(),
            vhdx: PathBuf::from(r"C:\Users\me\AppData\Local\wsl\{ba83c1}\quayside-data.vhdx"),
            dirs: strings(DOCKER_DIRS),
        }
    }

    #[test]
    fn the_conf_file_reads_back_and_ignores_anything_else() {
        let shipped = std::fs::read_to_string(crate::persist::fixtures::path("v0.9.0/data-disk")).unwrap();
        assert_eq!(Conf::parse(&shipped), Some(conf()), "the shape distros have from the first release with data disks");
        let c = conf();
        assert_eq!(Conf::parse(&c.render()), Some(c.clone()));
        assert_eq!(Conf::parse(&c.render().replace('\n', "\r\n")), Some(c), "Windows line endings");
        assert_eq!(Conf::parse(""), None);
        assert_eq!(Conf::parse("uuid=$(reboot)\nvhdx=C:\\x.vhdx\ndirs=/var/lib/docker\n"), None, "only a real UUID");
        assert_eq!(Conf::parse("uuid=8eb81743\nvhdx=\ndirs=/var/lib/docker\n"), None, "a disk file is required");
    }

    #[test]
    fn reads_how_full_the_folders_are() {
        let out = format!("{}df /dev/sde 33554432 3407872 30146560 11% /var/lib/docker\nsectors 67108864\n", conf().render());
        let u = parse_usage(&out);
        assert_eq!(u.conf, Some(conf()));
        assert_eq!((u.size_bytes, u.used_bytes, u.free_bytes, u.device_bytes), (Some(32 << 30), Some(3407872 * 1024), Some(30146560 * 1024), Some(32 << 30)));
        // On the system disk: no conf, no data disk.
        let sys = parse_usage("df /dev/sdd 1055762868 3407872 998641888 1% /\n");
        assert_eq!((sys.conf, sys.device_bytes, sys.size_bytes), (None, None, Some(1055762868 * 1024)));
        assert_eq!(parse_usage(""), GuestUsage::default());
    }

    #[test]
    fn finds_the_disk_attaching_added() {
        let before = disks("loop0 ram0 sda sdb\nsdc sdd");
        assert_eq!(before, ["sda", "sdb", "sdc", "sdd"]);
        assert_eq!(added_disk(&before, &disks("sda sdb sdc sdd sde")).as_deref(), Some("sde"));
        assert_eq!(added_disk(&before, &before), None);
        assert_eq!(added_disk(&before, &disks("sda sdb sdc sdd sde sdf")), None, "two new disks: can't tell which");
        assert!(disks("sd sde1 sdE ../sda").is_empty(), "partitions and anything odd aren't disks");
    }

    #[test]
    fn a_new_disk_has_room_for_twice_its_data() {
        assert_eq!(first_limit(0), INITIAL_LIMIT);
        assert_eq!(first_limit(10 << 30), INITIAL_LIMIT);
        assert_eq!(first_limit(20 << 30), 40 << 30);
        assert_eq!(first_limit((20 << 30) + 1), 41 << 30, "rounded up to a whole GiB");
        assert_eq!(first_limit(u64::MAX), MAX_LIMIT);
    }

    #[test]
    fn the_limit_only_goes_up() {
        assert!(check_limit(32 << 30, 32 << 30, None).is_some_and(|r| r.contains("32 GiB already")));
        assert!(check_limit(64 << 30, 40 << 30, None).is_some());
        assert!(check_limit(32 << 30, MAX_LIMIT + 1, None).is_some_and(|r| r.contains("64.0 TiB")));
        assert!(check_limit(32 << 30, 600 << 30, Some(500 << 30)).is_some_and(|r| r.contains("whole drive")));
        assert_eq!(check_limit(32 << 30, 64 << 30, Some(500 << 30)), None);
    }

    #[test]
    fn wsl_errors_are_short_and_say_what_to_do() {
        let text = "Failed to attach disk 'x' to WSL2: Error: 0x80070005\r\nError code: Wsl/Service/AttachDisk/E_ACCESSDENIED\r\nIf this error was unexpected, please consider searching for existing issues";
        assert_eq!(wsl_message(text), "Failed to attach disk 'x' to WSL2: Error: 0x80070005 Error code: Wsl/Service/AttachDisk/E_ACCESSDENIED");
        assert!(wsl_message("Invalid command line option: --mount").contains("wsl --update"));
    }

    #[test]
    fn values_reach_scripts_as_arguments_not_text() {
        let args = sh(true, "Ubuntu", FORMAT, &["sde", "34359738368"]);
        assert_eq!(args[..7], ["--system", "-d", "Ubuntu", "-u", "root", "--exec", "sh"]);
        assert_eq!(args[8], FORMAT);
        assert_eq!(args[9..], ["quayside", "sde", "34359738368"]);
        assert!(!install_script(Owner::Docker).contains("vhdx"), "the conf file's text arrives as $1");
    }

    #[test]
    fn docker_gets_a_systemd_unit_and_k3s_doesnt() {
        let docker = install_script(Owner::Docker);
        assert!(docker.contains("Requires=quayside-data.service") && docker.contains("containerd.service.d") && docker.contains("daemon-reload"));
        assert!(docker.contains(MOUNT_SH));
        assert!(!install_script(Owner::Kubernetes).contains("systemd"));
    }

    #[test]
    fn folders_unmount_in_reverse_and_only_empty_ones_are_swapped_back() {
        let dirs = strings(DOCKER_DIRS);
        let un = unmount_script(&dirs);
        assert!(un.starts_with("for d in /etc/docker /var/lib/containerd /var/lib/docker;"), "{un}");
        assert!(un.contains("/sys/fs/ext4/"), "detach waits for the kernel to let go");
        let undo = undo_script(&dirs);
        assert!(undo.contains("rmdir \"$d\"") && undo.contains("mv \"$d.quayside-old\" \"$d\""));
        assert!(undo.contains("isn't empty"), "a folder with something in it is never replaced");
        assert_eq!(cleanup_script(&dirs), "rm -rf \"/var/lib/docker.quayside-old\" \"/var/lib/containerd.quayside-old\" \"/etc/docker.quayside-old\"");
    }

    #[test]
    fn k3s_leaves_its_image_store_behind() {
        assert!(copy_script(Owner::Kubernetes).contains("--exclude ./k3s/agent/containerd"));
        assert!(copy_script(Owner::Docker).contains("cp -a"));
    }

    /// Moves Docker Engine's data in the WSL distro `QUAYSIDE_LIVE_DATA_DISK` names onto a data
    /// disk, raises the disk's limit, then detaches it the way a Windows restart does and starts
    /// Docker Engine again, checking the same images, containers and volumes each time. The data
    /// stays on the data disk after, so use a copy of your Docker distro:
    ///
    /// ```text
    /// wsl --export Ubuntu-24.04 D:\copy.tar; wsl --import quayside-live-dd D:\quayside-live-dd D:\copy.tar
    /// $env:QUAYSIDE_LIVE_DATA_DISK = "quayside-live-dd"
    /// cargo test --lib -- --ignored datadisk::tests::docker_data --nocapture
    /// ```
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs a WSL distro with Docker Engine"]
    async fn docker_data_moves_onto_its_own_disk_and_grows() {
        let Ok(distro) = std::env::var("QUAYSIDE_LIVE_DATA_DISK") else {
            eprintln!("skipped: set QUAYSIDE_LIVE_DATA_DISK to a WSL distro with Docker Engine");
            return;
        };
        let base = crate::engine::location::wsl_distros().await.unwrap().remove(&distro).expect("the distro's folder");
        let target = Target { owner: Owner::Docker, distro: distro.clone(), base };
        let engine = Docker::new(&distro).unwrap();
        let mut log = |line: String| eprintln!("{line}");
        engine.start().await.unwrap();
        let before = engine.inventory().await.unwrap();
        eprintln!("{before}");
        assert!(!status(&target).await.separate, "start from data on the system disk");

        separate(&target, engine.clone(), &mut log).await.unwrap();
        let moved = status(&target).await;
        eprintln!("{moved:?}");
        assert!(moved.separate && moved.running);
        assert_eq!(moved.limit_bytes, Some(first_limit(0)));
        assert_eq!(engine.inventory().await.unwrap(), before);
        let wsl = wsl_exe().unwrap();
        guest(&wsl, &distro, "docker run --rm alpine:3.21 sh -c 'echo layers work'", &[], ACTION_TIMEOUT).await.unwrap();
        assert!(
            guest(&wsl, &distro, "ls -d /var/lib/docker.quayside-old 2>/dev/null; true", &[], QUERY_TIMEOUT).await.unwrap().trim().is_empty(),
            "the old copy is gone"
        );

        let raised = moved.limit_bytes.unwrap() + (8 << 30);
        raise(&target, engine.clone(), raised, &mut log).await.unwrap();
        let grown = status(&target).await;
        assert_eq!(grown.limit_bytes, Some(raised));
        assert!(grown.free_bytes.unwrap() > moved.free_bytes.unwrap() + (7 << 30), "the file system grew: {grown:?}");
        assert!(raise(&target, engine.clone(), raised - (1 << 30), &mut log).await.is_err(), "never lower");
        assert_eq!(engine.inventory().await.unwrap(), before);

        // As after a Windows restart: the distro starts without its data disk, and dockerd waits.
        let conf = read_conf(&wsl, &distro).await.unwrap().unwrap();
        guest(&wsl, &distro, DOCKER_STOP, &[], ACTION_TIMEOUT).await.unwrap();
        release(&wsl, &distro, &conf).await.unwrap();
        cli::run(&wsl, &strings(&["--terminate", &distro]), ACTION_TIMEOUT).await.unwrap();
        let down = guest(&wsl, &distro, "sleep 3; docker info >/dev/null 2>&1 && echo up || echo down; ls -A /var/lib/docker | wc -l", &[], ACTION_TIMEOUT)
            .await
            .unwrap();
        assert_eq!(down.split_whitespace().collect::<Vec<_>>(), ["down", "0"], "dockerd didn't start on the empty folder");
        attach_for(&distro).await.unwrap();
        engine.start().await.unwrap();
        assert_eq!(engine.inventory().await.unwrap(), before);
    }

    /// Sets up Quayside's k3s cluster in a temporary folder, checks it got a data disk and runs
    /// from it, raises the limit, resets and removes it. Needs no `quayside-k3s` distro already and
    /// downloads Alpine and k3s, so it runs only with `QUAYSIDE_LIVE_K3S=1`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: sets up and removes Quayside's k3s cluster"]
    async fn a_new_cluster_lives_on_its_data_disk() {
        use crate::kube::cluster;
        if std::env::var_os("QUAYSIDE_LIVE_K3S").is_none() {
            eprintln!("skipped: set QUAYSIDE_LIVE_K3S=1");
            return;
        }
        let data_dir = crate::live::temp_dir("k3s-data");
        let location = data_dir.join("k3s");
        let token = tokio_util::sync::CancellationToken::new();
        let mut log = |line: String| eprintln!("{line}");
        cluster::install(&data_dir, &location, false, &token, &mut log).await.unwrap();
        let target = cluster::data_disk_target(&data_dir).unwrap();
        let disk = status(&target).await;
        eprintln!("{disk:?}");
        assert!(disk.separate && disk.running, "{disk:?}");
        let wsl = wsl_exe().unwrap();
        let mounted = guest(&wsl, cluster::DISTRO, "mountpoint -q /var/lib/rancher && ls /var/lib/rancher/k3s/server/db", &[], QUERY_TIMEOUT).await;
        assert!(mounted.is_ok(), "k3s keeps its state on the data disk: {mounted:?}");

        let engine = cluster::Cluster { data_dir: data_dir.clone() };
        let raised = disk.limit_bytes.unwrap() + (4 << 30);
        raise(&target, engine, raised, &mut log).await.unwrap();
        let grown = status(&target).await;
        assert_eq!((grown.limit_bytes, grown.running), (Some(raised), true), "{grown:?}");

        cluster::reset(&data_dir, crate::engine::reset::ResetLevel::Everything, &token, &mut log).await.unwrap();
        assert_eq!(cluster::status(&data_dir).await.state, cluster::ClusterState::Running);
        cluster::remove(&data_dir).await.unwrap();
        assert!(!target.vhdx().exists(), "removing the cluster deletes its data disk");
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    /// Moves the distro `QUAYSIDE_LIVE_DATA_DISK` names, whose data is on a data disk already (run
    /// the test above first), into `QUAYSIDE_LIVE_MOVE_TO` the way Storage's Move… does, and checks
    /// the data disk went with it and Docker Engine shows the same data.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: needs a WSL distro with Docker Engine on a data disk"]
    async fn the_data_disk_moves_with_its_distro() {
        let (Ok(distro), Some(to)) = (std::env::var("QUAYSIDE_LIVE_DATA_DISK"), std::env::var_os("QUAYSIDE_LIVE_MOVE_TO").map(PathBuf::from)) else {
            eprintln!("skipped: set QUAYSIDE_LIVE_DATA_DISK and QUAYSIDE_LIVE_MOVE_TO");
            return;
        };
        let wsl = wsl_exe().unwrap();
        let engine = Docker::new(&distro).unwrap();
        let before = engine.inventory().await.unwrap();
        let mut log = |line: String| eprintln!("{line}");
        let conf = let_go(&wsl, &distro, DOCKER_STOP).await.unwrap().expect("a data disk");
        let to = to.join(&distro);
        crate::engine::location::move_distro(&distro, &to, &mut log).await.unwrap();
        after_move(&wsl, &distro, conf, &to, &mut log).await.unwrap();
        attach_for(&distro).await.unwrap();
        engine.start().await.unwrap();
        assert_eq!(read_conf(&wsl, &distro).await.unwrap().unwrap().vhdx, to.join(FILE_NAME));
        assert_eq!(engine.inventory().await.unwrap(), before);
    }
}
