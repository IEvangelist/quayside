//! The VM runtime a microVM sandbox runs on: OpenVMM, NVX's Linux kernel and Alpine initramfs, and
//! NVX's Ubuntu userland as a read-only EROFS image, from one pinned NVX release. VMs boot a copy of
//! the initramfs with only what a sandbox's boot runs, which Quayside makes from NVX's and pins.
//!
//! The release's Windows package is a 152 MB zip that also carries other userlands Quayside doesn't
//! use, so the download reads the zip's central directory with an HTTP range request and then only
//! the entries it needs, about 68 MB. Each file is checked against the SHA-256 pinned here as it's
//! written, and a file that doesn't match stops the install, naming both hashes. A server that
//! ignores ranges gets the whole zip instead, checked against the zip's own pinned SHA-256 before
//! anything is taken out of it. Every request goes through Quayside's network settings.
//!
//! NVX's `openvmm.exe` isn't signed. A release of Quayside whose installers are signed carries a
//! signed copy (`.github/workflows/release.yml`), which the download takes instead when it's there.
//! OpenVMM is checked by its PE digest, which signing doesn't change, so one pin covers both.

use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    engine::error::{EngineError, EngineResult},
    telemetry::TimedSend,
};

/// The NVX release, by tag and the commit it was built from.
pub const TAG: &str = "v0.1.0-dev.e5d6ef54c000";
pub const COMMIT: &str = "e5d6ef54c000fa886be9e696bc1ded9e38bea1f7";
/// The OpenVMM revision the release's `openvmm.exe` was built from (its provenance file says so).
pub const OPENVMM_REVISION: &str = "0cbac6f7537a10516501fd2743a2a2c6aa46b85f";
pub const KERNEL: &str = "Linux 7.3.7";
pub const INITRAMFS: &str = "Alpine 3.24.1";
pub const USERLAND: &str = "Ubuntu 26.04.1";
/// The release's Windows package, its size and SHA-256.
pub const ASSET: &str = "nvx-0.1.0-windows-whp.zip";
pub const ASSET_SIZE: u64 = 152_099_095;
pub const ASSET_SHA256: &str = "0366404743612e6b3e03282302e1cfdc6894c44fddde1e7fa6836a9a3ea2c0d8";
/// The folder every entry of the zip sits in.
const ZIP_ROOT: &str = "nvx-0.1.0-windows-whp/";
/// The Ubuntu image's EROFS filesystem UUID, which the guest checks before it mounts it.
pub const DISTRO_UUID: &str = "c2cc6021-316b-a921-f8ef-106d1915857f";
/// Written last, so a folder without it is an install that didn't finish.
const MARKER: &str = "quayside-runtime.json";
/// Sizes in progress lines are decimal megabytes, as the page shows them.
const MB: u64 = 1_000_000;
/// How much of the zip's end is read first, to find its central directory.
const TAIL: u64 = 64 << 10;
/// Room past an entry's name and central-directory extra field for its local header's own extra.
const LOCAL_SLACK: u64 = 1024;

pub fn url() -> String {
    format!("https://github.com/microsoft/nvx/releases/download/{TAG}/{ASSET}")
}

/// OpenVMM's PE digest: the SHA-256 of `openvmm.exe` without its checksum, its certificate table's
/// directory entry and the table, which are what Authenticode signing changes. NVX's unsigned copy
/// and Quayside's signed one both have it.
pub const OPENVMM_PE_SHA256: &str = "cede26d84cde014771e90d413012133b008d4422363e6898960c248cd89be29d";
/// The most a signature may add to OpenVMM.
const SIGNATURE_ROOM: u64 = 1 << 20;
const QUAYSIDE_RELEASES: &str = "https://github.com/IEvangelist/quayside/releases";

/// The release asset that carries OpenVMM signed by Quayside, gzipped.
pub fn signed_vmm_asset() -> String {
    format!("openvmm-{TAG}.exe.gz")
}

/// Where this build's own release keeps it, when that release was signed.
pub fn signed_vmm_url() -> String {
    format!("{QUAYSIDE_RELEASES}/download/v{}/{}", env!("CARGO_PKG_VERSION"), signed_vmm_asset())
}

/// Where a PE program keeps its checksum and its certificate table's directory entry, and where
/// that table is and how big: the parts Authenticode signing changes.
fn pe_layout(bytes: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let pe = u32_at(bytes, 0x3c)? as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let optional = pe + 24;
    let (count, directories) = match u16_at(bytes, optional)? {
        0x20b => (optional + 108, optional + 112),
        0x10b => (optional + 92, optional + 96),
        _ => return None,
    };
    if u32_at(bytes, count)? < 5 {
        return None;
    }
    let security = directories + 4 * 8;
    Some((optional + 64, security, u32_at(bytes, security)? as usize, u32_at(bytes, security + 4)? as usize))
}

/// A program's PE digest (see `OPENVMM_PE_SHA256`). None for a file that isn't a PE program, or
/// whose certificate table isn't at its end, where signing puts it.
pub fn pe_digest(bytes: &[u8]) -> Option<String> {
    let (checksum, security, table, size) = pe_layout(bytes)?;
    let end = match size {
        0 => bytes.len(),
        _ if table.checked_add(size)? == bytes.len() && table >= security + 8 => table,
        _ => return None,
    };
    let mut hasher = Sha256::new();
    hasher.update(bytes.get(..checksum)?);
    hasher.update(bytes.get(checksum + 4..security)?);
    hasher.update(bytes.get(security + 8..end)?);
    Some(hex(&hasher.finalize()))
}

/// What the marker records for a file: OpenVMM's PE digest, and every other file's SHA-256.
fn recorded(pin: &Pinned) -> &'static str {
    if pin.role == Role::Vmm { OPENVMM_PE_SHA256 } else { pin.sha256 }
}

/// Whether an installed file's size is its pin's: OpenVMM's may hold a signature too.
fn size_fits(pin: &Pinned, len: u64) -> bool {
    if pin.role == Role::Vmm { (pin.size..=pin.size + SIGNATURE_ROOM).contains(&len) } else { len == pin.size }
}

/// What each file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Vmm,
    Kernel,
    Initramfs,
    Distro,
    /// A license, notice or the list of what's in a guest image.
    Notice,
}

/// One file Quayside takes from the release, as pinned.
#[derive(Clone, Copy, Debug)]
pub struct Pinned {
    /// Its path in the release, which is also its path in the installed folder.
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub role: Role,
}

pub const FILES: &[Pinned] = &[
    Pinned { path: "bin/openvmm.exe", size: 26_627_072, sha256: "76ded77c7f34ef71443a4b60ec7919a2ed25906d88e5cd8a0c7fc26fba0f4af6", role: Role::Vmm },
    Pinned { path: "guest/vmlinux", size: 21_808_120, sha256: "5d55fb5a494015d80bafe3981d2502c10c05b4ab5338d25d29bbdc9ee513d287", role: Role::Kernel },
    Pinned {
        path: "guest/initramfs.cpio.gz",
        size: 8_876_876,
        sha256: "2f2f127c7938c198a7cb75b439acc0977f79f74941fc72b8ec4b3cd6532b1fa5",
        role: Role::Initramfs,
    },
    Pinned {
        path: "guest/ubuntu-distro.erofs",
        size: 60_809_216,
        sha256: "2d1f0b70b594ed1132d010c4af19cecc0aaff31c5ad2c169ba2f65154b9b10e2",
        role: Role::Distro,
    },
    Pinned { path: "LICENSE", size: 1_095, sha256: "02f1fa1f007abde79c6ca74520d3605929c19c35f25338310487e5e4c1de3bb6", role: Role::Notice },
    Pinned { path: "licenses/COPYING-LINUX", size: 514, sha256: "0c2f05d6a98920563d5ddc332107b212ae530f422c0a4b598a4e53f259f526c8", role: Role::Notice },
    Pinned { path: "licenses/LICENSE-OPENVMM", size: 1_141, sha256: "c2cfccb812fe482101a8f04597dfc5a9991a6b2748266c47ac91b6a5aae15383", role: Role::Notice },
    Pinned { path: "THIRD_PARTY_NOTICES.md", size: 15_929, sha256: "375051b06aa0f360bdf5ef00300b797413a3a941d19c8ca5063a0594a87ee4aa", role: Role::Notice },
    Pinned { path: "SOURCE-MANIFEST.json", size: 5_172, sha256: "95caeba329c3a9f7b3f339bf29f1d6edd274bdbcfa728957fd098c2857dd155a", role: Role::Notice },
    Pinned {
        path: "guest/initramfs.cpio.gz.packages.json",
        size: 26_691,
        sha256: "9d89c8dd5432fdb1b9e2e3c03741d6228b9449587173c43eb9c1f4483276b372",
        role: Role::Notice,
    },
    Pinned {
        path: "guest/ubuntu-distro.erofs.manifest.json",
        size: 34_946,
        sha256: "5d0c6b47abed00ac6fa3fc6f03f6df793219e3d2d22f9c64333cde533ebe92b8",
        role: Role::Notice,
    },
];

pub fn file(role: Role) -> &'static Pinned {
    FILES.iter().find(|f| f.role == role).unwrap_or(&FILES[0])
}

/// The bytes the installed runtime takes on disk.
pub fn installed_bytes() -> u64 {
    FILES.iter().map(|f| f.size).sum::<u64>() + SANDBOX_INITRAMFS.size
}

/// Where the runtimes live: beside the sandboxes' disks, in a folder that moves with Quayside's data.
pub fn root(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "microvm")
}

pub fn dir(data_dir: &Path) -> PathBuf {
    root(data_dir).join("runtime").join(TAG)
}

/// What the marker records about an install.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub tag: String,
    pub installed_ms: u64,
    /// Each file's path and SHA-256, as checked when it was written.
    pub files: Vec<(String, String)>,
}

/// The installed runtime, if this release's is complete.
pub fn installed(data_dir: &Path) -> Option<Installed> {
    let dir = dir(data_dir);
    let marker: Installed = crate::persist::load_json(&dir.join(MARKER))?;
    let complete = marker.tag == TAG
        && FILES.iter().all(|f| {
            marker.files.iter().any(|(p, h)| p == f.path && h == recorded(f))
                && fs::metadata(dir.join(f.path)).is_ok_and(|m| m.is_file() && size_fits(f, m.len()))
        });
    complete.then_some(marker)
}

pub fn path_of(data_dir: &Path, role: Role) -> PathBuf {
    dir(data_dir).join(file(role).path)
}

// ───────────── The initramfs a sandbox boots ─────────────

/// The initramfs microVMs boot: NVX's, with only the entries a sandbox's boot uses. Quayside makes
/// it from NVX's on this computer (`sandbox_initramfs`) and pins it as it pins what it downloads.
/// NVX's unpacks 8.9 MB of gzip into 20 MB that stays in the guest's memory, most of it for NVX's
/// other modes. This one isn't compressed, so the kernel doesn't spend 100 ms inflating it, and
/// leaves the guest 14 MB more (docs/performance.md, "microVM sandboxes").
pub const SANDBOX_INITRAMFS: Pinned = Pinned {
    path: "guest/initramfs-sandbox.cpio",
    size: 4_783_684,
    sha256: "35e9314fd4cfb1382bbec81cab6dc176fde4bbdbd9e7be6111193e78c239045b",
    role: Role::Initramfs,
};

/// The files of NVX's initramfs a sandbox's boot runs. `/init`, a shell script, runs BusyBox's
/// commands, util-linux's `mount`, NVX's time daemon and its exit helper, then hands PID 1 to
/// `nvx-init`, which assembles the root and starts `nvx-ingress` for a network that publishes the
/// guest's ports. The rest (OpenSSL, apk, e2fsprogs, terminfo, and the helpers of NVX's snapshots,
/// restores, benchmarks and console shell) serves NVX's other modes.
const SANDBOX_FILES: &[&str] =
    &["init", "dev/null", "bin/busybox", "bin/mount", "bin/umount", "sbin/nvx-init", "sbin/nvx-time", "sbin/nvx-exit", "sbin/nvx-ingress"];
/// The libraries BusyBox, `mount` and `umount` load, by the start of their names.
const SANDBOX_LIBRARIES: &[&str] = &["lib/ld-musl-", "usr/lib/libmount.so.", "usr/lib/libblkid.so.", "usr/lib/libeconf.so."];

/// The kind of a `newc` entry that holds data, from the top four bits of its mode.
const REGULAR: u32 = 0x8;

/// Whether a sandbox's initramfs keeps an entry of NVX's: every one that holds no data, such as a
/// folder or a link, the configuration in `etc` but for its certificates, and the files above.
fn kept(name: &str, kind: u32) -> bool {
    kind != REGULAR
        || SANDBOX_FILES.contains(&name)
        || SANDBOX_LIBRARIES.iter().any(|l| name.starts_with(l))
        || (name.starts_with("etc/") && !name.starts_with("etc/ssl/"))
}

/// A sandbox's initramfs from NVX's gzipped one: the `newc` archive's entries that `kept` takes,
/// each byte for byte and in order, then NVX's trailer and what follows it.
pub fn sandbox_initramfs(gz: &[u8]) -> EngineResult<Vec<u8>> {
    let bad = |what: String| EngineError::Command { message: "Quayside couldn't make a sandbox's initramfs from NVX's.".into(), detail: Some(what) };
    let mut archive = Vec::new();
    flate2::read::GzDecoder::new(gz).read_to_end(&mut archive).map_err(|e| bad(format!("It isn't gzip: {e}")))?;
    let mut out = Vec::with_capacity(SANDBOX_INITRAMFS.size as usize);
    let mut at = 0;
    loop {
        let header = archive.get(at..at + 110).ok_or_else(|| bad("The archive ends before its trailer.".into()))?;
        if !matches!(&header[..6], b"070701" | b"070702") {
            return Err(bad(format!("The entry at byte {at} isn't a newc header.")));
        }
        let field = |i: usize| {
            std::str::from_utf8(&header[6 + 8 * i..14 + 8 * i])
                .ok()
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .ok_or_else(|| bad(format!("The header at byte {at} has a field that isn't hexadecimal.")))
        };
        let (mode, links, size, name_len) = (field(1)?, field(4)?, field(6)? as usize, field(11)? as usize);
        let name = archive.get(at + 110..at + 109 + name_len).filter(|_| name_len > 0).ok_or_else(|| bad(format!("The entry at byte {at} has no name.")))?;
        if name == b"TRAILER!!!" {
            out.extend_from_slice(&archive[at..]);
            return Ok(out);
        }
        let name = std::str::from_utf8(name).map_err(|_| bad(format!("The name of the entry at byte {at} isn't UTF-8.")))?;
        let end = ((at + 110 + name_len).next_multiple_of(4) + size).next_multiple_of(4);
        if end > archive.len() {
            return Err(bad(format!("{name} runs past the end of the archive.")));
        }
        let kind = (mode >> 12) & 0xF;
        if kept(name, kind) {
            if kind == REGULAR && links > 1 {
                return Err(bad(format!("{name} is a hard link, which a sandbox's initramfs can't keep apart from its others.")));
            }
            out.extend_from_slice(&archive[at..end]);
        }
        at = end;
    }
}

pub fn sandbox_initramfs_path(data_dir: &Path) -> PathBuf {
    dir(data_dir).join(SANDBOX_INITRAMFS.path)
}

/// Makes a sandbox's initramfs from NVX's in a runtime's folder, unless it's there and matches
/// `pin` already, as it does but for a runtime installed before Quayside made one. NVX's has been
/// checked against its own pin first.
fn make_sandbox_initramfs(dir: &Path, pin: &Pinned) -> EngineResult<()> {
    let path = dir.join(pin.path);
    if sha256_of(&path).is_ok_and(|h| h == pin.sha256) {
        return Ok(());
    }
    let gz = fs::read(dir.join(file(Role::Initramfs).path)).map_err(io_err)?;
    let bytes = sandbox_initramfs(&gz)?;
    let actual = hex(&Sha256::digest(&bytes));
    if actual != pin.sha256 {
        return Err(EngineError::Command {
            message: format!("The initramfs Quayside makes for sandboxes from NVX {TAG}'s didn't match its pinned SHA-256, so no microVM starts."),
            detail: Some(format!("expected {}\ngot      {actual}", pin.sha256)),
        });
    }
    let part = path.with_extension("cpio.part");
    fs::write(&part, &bytes).map_err(io_err)?;
    fs::rename(&part, &path).map_err(io_err)
}

/// A file's SHA-256, read a megabyte at a time.
fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buf[..n]);
    }
}

fn io_err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

fn net(e: &dyn std::fmt::Display) -> EngineError {
    EngineError::Command { message: "Couldn't download the microVM runtime.".into(), detail: Some(e.to_string()) }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file that didn't match its pin, naming both hashes.
pub fn mismatch(what: &str, expected: &str, actual: &str) -> EngineError {
    EngineError::Command {
        message: format!("{what} from NVX {TAG} didn't match its pinned SHA-256, so Quayside stopped and kept none of it."),
        detail: Some(format!("expected {expected}\ngot      {actual}")),
    }
}

/// "Downloaded 12 of 68 MB": the line Activity shows and the page reads for its bar.
pub fn progress_line(done: u64, of: u64) -> String {
    format!("Downloaded {} of {} MB", done / MB, of.div_ceil(MB))
}

// ───────────── The zip's central directory ─────────────

/// One entry of the central directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// 0 for stored, 8 for deflated.
    pub method: u16,
    pub compressed: u64,
    pub size: u64,
    /// Where its local header starts.
    pub offset: u64,
    /// The length of its name and of its central directory extra field.
    pub name_len: u64,
    pub extra_len: u64,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn bad_zip(what: &str) -> EngineError {
    EngineError::Command { message: "The microVM runtime's package isn't a zip Quayside can read.".into(), detail: Some(what.into()) }
}

/// Finds the end of central directory record in the zip's last bytes: the central directory's size,
/// its offset from the start of the zip, and how many entries it holds.
pub fn end_record(tail: &[u8]) -> EngineResult<(u64, u64, u64)> {
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(tail, i) == Some(0x0605_4b50))
        .ok_or_else(|| bad_zip("It has no end of central directory record."))?;
    let short = || bad_zip("Its end record is cut short.");
    let entries = u16_at(tail, at + 10).ok_or_else(short)?;
    let size = u32_at(tail, at + 12).ok_or_else(short)?;
    let offset = u32_at(tail, at + 16).ok_or_else(short)?;
    if entries == u16::MAX || size == u32::MAX || offset == u32::MAX {
        return Err(bad_zip("It's a ZIP64 archive."));
    }
    Ok((u64::from(size), u64::from(offset), u64::from(entries)))
}

/// Reads every entry of a central directory.
pub fn central_directory(cd: &[u8], count: u64) -> EngineResult<Vec<Entry>> {
    let mut entries = Vec::with_capacity(count.min(4096) as usize);
    let mut at = 0usize;
    for _ in 0..count {
        if u32_at(cd, at) != Some(0x0201_4b50) {
            return Err(bad_zip("An entry of its central directory has the wrong signature."));
        }
        let short = || bad_zip("Its central directory is cut short.");
        let field = |offset: usize| u16_at(cd, at + offset).map(u64::from).ok_or_else(short);
        let word = |offset: usize| u32_at(cd, at + offset).map(u64::from).ok_or_else(short);
        let (method, compressed, size) = (field(10)? as u16, word(20)?, word(24)?);
        let (name_len, extra_len, comment_len, offset) = (field(28)?, field(30)?, field(32)?, word(42)?);
        let name_bytes = cd.get(at + 46..at + 46 + name_len as usize).ok_or_else(|| bad_zip("An entry's name is cut short."))?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        entries.push(Entry { name, method, compressed, size, offset, name_len, extra_len });
        at += 46 + (name_len + extra_len + comment_len) as usize;
    }
    Ok(entries)
}

/// Where an entry's data starts within its local header's bytes, once enough of them have arrived.
pub fn data_start(local: &[u8]) -> EngineResult<Option<usize>> {
    if local.len() < 30 {
        return Ok(None);
    }
    if u32_at(local, 0) != Some(0x0403_4b50) {
        return Err(bad_zip("An entry's local header has the wrong signature."));
    }
    let start = 30 + usize::from(u16_at(local, 26).unwrap_or(0)) + usize::from(u16_at(local, 28).unwrap_or(0));
    Ok((local.len() >= start).then_some(start))
}

/// The entries Quayside takes, in the order of `FILES`, each checked against its pin's size.
pub fn wanted(entries: &[Entry]) -> EngineResult<Vec<(&'static Pinned, Entry)>> {
    FILES
        .iter()
        .map(|pin| {
            let name = format!("{ZIP_ROOT}{}", pin.path);
            let entry = entries.iter().find(|e| e.name == name).ok_or_else(|| bad_zip(&format!("It has no {}.", pin.path)))?;
            if !matches!(entry.method, 0 | 8) {
                return Err(bad_zip(&format!("{} is compressed in a way Quayside can't read.", pin.path)));
            }
            if entry.size != pin.size {
                return Err(mismatch(pin.path, &format!("{} bytes", pin.size), &format!("{} bytes", entry.size)));
            }
            Ok((pin, entry.clone()))
        })
        .collect()
}

// ───────────── Writing a file as it arrives ─────────────

/// Hashes and counts what passes through to a file, refusing more than its pinned size.
struct Hashing<W: Write> {
    inner: W,
    hasher: Sha256,
    written: u64,
    limit: u64,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written + buf.len() as u64 > self.limit {
            return Err(io::Error::other("more than its pinned size"));
        }
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

type FileOut = Hashing<io::BufWriter<fs::File>>;

/// Takes an entry's compressed bytes and writes the file, inflating it when it's deflated.
pub struct Unpacker {
    sink: Sink,
    pin: &'static Pinned,
}

enum Sink {
    Stored(FileOut),
    Deflated(Box<flate2::write::DeflateDecoder<FileOut>>),
}

impl Unpacker {
    pub fn new(pin: &'static Pinned, method: u16, dest: &Path) -> EngineResult<Unpacker> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        let out = Hashing { inner: io::BufWriter::new(fs::File::create(dest).map_err(io_err)?), hasher: Sha256::new(), written: 0, limit: pin.size };
        let sink = if method == 8 { Sink::Deflated(Box::new(flate2::write::DeflateDecoder::new(out))) } else { Sink::Stored(out) };
        Ok(Unpacker { sink, pin })
    }

    pub fn write(&mut self, bytes: &[u8]) -> EngineResult<()> {
        let result = match &mut self.sink {
            Sink::Stored(out) => out.write_all(bytes),
            Sink::Deflated(out) => out.write_all(bytes),
        };
        result.map_err(|e| mismatch(self.pin.path, &format!("{} bytes", self.pin.size), &e.to_string()))
    }

    /// Finishes the file and checks it against its pin.
    pub fn finish(self) -> EngineResult<()> {
        let mut out = match self.sink {
            Sink::Stored(out) => out,
            Sink::Deflated(out) => out.finish().map_err(|e| mismatch(self.pin.path, self.pin.sha256, &format!("a deflate stream that ended badly ({e})")))?,
        };
        out.flush().map_err(io_err)?;
        out.inner.get_ref().sync_all().map_err(io_err)?;
        let actual = hex(&out.hasher.finalize());
        if out.written != self.pin.size {
            return Err(mismatch(self.pin.path, &format!("{} bytes", self.pin.size), &format!("{} bytes", out.written)));
        }
        if actual != self.pin.sha256 {
            return Err(mismatch(self.pin.path, self.pin.sha256, &actual));
        }
        Ok(())
    }
}

// ───────────── Downloading ─────────────

/// Counts the bytes of the whole install and reports them every 2%.
struct Progress<'a> {
    done: u64,
    of: u64,
    step: u64,
    log: &'a mut (dyn FnMut(String) + Send),
}

impl Progress<'_> {
    fn add(&mut self, n: u64) {
        self.done += n;
        let step = self.done.min(self.of) * 50 / self.of.max(1);
        if step > self.step && self.done < self.of {
            self.step = step;
            (self.log)(progress_line(self.done, self.of));
        }
    }
}

async fn range(client: &reqwest::Client, from: u64, to: u64) -> EngineResult<reqwest::Response> {
    client
        .get(url())
        .header(reqwest::header::RANGE, format!("bytes={from}-{to}"))
        .send_timed()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| net(&e))
}

async fn body(response: reqwest::Response, limit: u64) -> EngineResult<Vec<u8>> {
    crate::http::read_capped(response, limit).await.map_err(|e| net(&e))
}

/// Downloads one entry's bytes with a range request and writes its file.
async fn entry_by_range(
    client: &reqwest::Client,
    pin: &'static Pinned,
    entry: &Entry,
    dest: &Path,
    token: &CancellationToken,
    progress: &mut Progress<'_>,
) -> EngineResult<()> {
    let end = (entry.offset + 30 + entry.name_len + entry.extra_len + LOCAL_SLACK + entry.compressed).min(ASSET_SIZE) - 1;
    let mut response = range(client, entry.offset, end).await?;
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(net(&"The server stopped answering range requests partway through."));
    }
    let mut unpacker = Unpacker::new(pin, entry.method, &dest.join(pin.path))?;
    let mut header: Vec<u8> = Vec::new();
    let mut in_data = false;
    let mut left = entry.compressed;
    while left > 0 {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk.map_err(|e| net(&e))?,
            () = token.cancelled() => return Err(EngineError::Cancelled),
        };
        let Some(chunk) = chunk else { break };
        let rest: Vec<u8>;
        let mut data: &[u8] = &chunk;
        if !in_data {
            header.extend_from_slice(data);
            let Some(start) = data_start(&header)? else { continue };
            rest = header.split_off(start);
            data = &rest;
            in_data = true;
        }
        let take = (data.len() as u64).min(left) as usize;
        unpacker.write(&data[..take])?;
        progress.add(take as u64);
        left -= take as u64;
    }
    if left > 0 {
        return Err(net(&format!("The download of {} ended early.", pin.path)));
    }
    unpacker.finish()
}

/// Downloads the pinned files into `dest` with range requests, all but OpenVMM when Quayside's
/// signed copy is already there. Returns false, having written nothing, when the server sends the
/// whole zip instead of a range.
async fn by_ranges(client: &reqwest::Client, dest: &Path, signed: bool, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<bool> {
    let tail_start = ASSET_SIZE.saturating_sub(TAIL);
    let response = range(client, tail_start, ASSET_SIZE - 1).await?;
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Ok(false);
    }
    let tail = body(response, TAIL + 1).await?;
    let (cd_size, cd_offset, count) = end_record(&tail)?;
    let cd = if cd_offset >= tail_start {
        tail.get((cd_offset - tail_start) as usize..).ok_or_else(|| bad_zip("Its central directory is past its end."))?.to_vec()
    } else {
        body(range(client, cd_offset, cd_offset + cd_size - 1).await?, cd_size + 1).await?
    };
    let files: Vec<_> = wanted(&central_directory(&cd, count)?)?.into_iter().filter(|(pin, _)| !(signed && pin.role == Role::Vmm)).collect();
    let total: u64 = files.iter().map(|(_, e)| e.compressed).sum();
    let what = if signed { "its Linux kernel" } else { "OpenVMM, its Linux kernel" };
    log(format!("Downloading NVX {TAG}: {what} and {USERLAND} ({} MB)…", total.div_ceil(MB)));
    let mut progress = Progress { done: 0, of: total, step: 0, log };
    for (pin, entry) in files {
        if token.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        entry_by_range(client, pin, &entry, dest, token, &mut progress).await?;
    }
    Ok(true)
}

/// Downloads the whole zip, checks it against its pinned SHA-256, then takes the pinned files out
/// of it, checking each again: all but OpenVMM when Quayside's signed copy is already there.
async fn whole(client: &reqwest::Client, dest: &Path, signed: bool, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let zip_path = dest.join(ASSET);
    log(format!("This network doesn't allow partial downloads, so Quayside downloads all of NVX {TAG} ({} MB)…", ASSET_SIZE.div_ceil(MB)));
    let mut response = client.get(url()).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let mut file = io::BufWriter::new(fs::File::create(&zip_path).map_err(io_err)?);
    let mut hasher = Sha256::new();
    let mut progress = Progress { done: 0, of: ASSET_SIZE, step: 0, log };
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk.map_err(|e| net(&e))?,
            () = token.cancelled() => return Err(EngineError::Cancelled),
        };
        let Some(chunk) = chunk else { break };
        if progress.done + chunk.len() as u64 > ASSET_SIZE {
            return Err(mismatch(ASSET, &format!("{ASSET_SIZE} bytes"), "more"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(io_err)?;
        progress.add(chunk.len() as u64);
    }
    file.flush().map_err(io_err)?;
    drop(file);
    let actual = hex(&hasher.finalize());
    if actual != ASSET_SHA256 {
        return Err(mismatch(ASSET, ASSET_SHA256, &actual));
    }
    let (zip, out) = (zip_path.clone(), dest.to_path_buf());
    let result = tokio::task::spawn_blocking(move || extract(&zip, &out, signed)).await.map_err(io_err)?;
    let _ = fs::remove_file(&zip_path);
    result
}

/// Takes the pinned files out of a zip that matched its pin, all but OpenVMM when it's `signed`.
fn extract(zip_path: &Path, dest: &Path, signed: bool) -> EngineResult<()> {
    let mut archive = zip::ZipArchive::new(io::BufReader::new(fs::File::open(zip_path).map_err(io_err)?)).map_err(|e| bad_zip(&e.to_string()))?;
    for pin in FILES.iter().filter(|pin| !(signed && pin.role == Role::Vmm)) {
        let mut entry = archive.by_name(&format!("{ZIP_ROOT}{}", pin.path)).map_err(|e| bad_zip(&format!("{}: {e}", pin.path)))?;
        let out = dest.join(pin.path);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        let mut writer = Hashing { inner: io::BufWriter::new(fs::File::create(&out).map_err(io_err)?), hasher: Sha256::new(), written: 0, limit: pin.size };
        io::copy(&mut (&mut entry).take(pin.size + 1), &mut writer).map_err(|e| mismatch(pin.path, &format!("{} bytes", pin.size), &e.to_string()))?;
        writer.flush().map_err(io_err)?;
        let actual = hex(&writer.hasher.finalize());
        if writer.written != pin.size || actual != pin.sha256 {
            return Err(mismatch(pin.path, pin.sha256, &actual));
        }
    }
    Ok(())
}

/// Puts the OpenVMM that this build's release signed into `dest` and checks its PE digest, when
/// the release has one. Returns whether it did; otherwise NVX's unsigned copy is taken, as for a
/// release that wasn't signed and every build of Quayside that isn't a release.
async fn signed_vmm(client: &reqwest::Client, dest: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<bool> {
    let pin = file(Role::Vmm);
    let response = tokio::select! {
        response = client.get(signed_vmm_url()).send_timed() => response,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let response = match response {
        Ok(r) if r.status().is_success() => r,
        Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => return Ok(false),
        Ok(r) => {
            log(format!("Quayside's signed OpenVMM didn't download ({}), so NVX's own copy is used.", r.status()));
            return Ok(false);
        }
        Err(e) => {
            log(format!("Quayside's signed OpenVMM didn't download ({e}), so NVX's own copy is used."));
            return Ok(false);
        }
    };
    log("Downloading OpenVMM, signed by Quayside…".into());
    let limit = pin.size + SIGNATURE_ROOM;
    let gz = tokio::select! {
        gz = crate::http::read_capped(response, limit) => gz.map_err(|e| net(&e))?,
        () = token.cancelled() => return Err(EngineError::Cancelled),
    };
    let mut exe = Vec::with_capacity(pin.size as usize);
    let inflated = flate2::read::GzDecoder::new(gz.as_slice()).take(limit + 1).read_to_end(&mut exe);
    let digest = match inflated {
        Ok(_) if exe.len() as u64 <= limit => pe_digest(&exe).unwrap_or_else(|| "a file that isn't a Windows program".into()),
        Ok(_) => format!("more than {} bytes", limit),
        Err(e) => format!("a gzip stream that ended badly ({e})"),
    };
    if digest != OPENVMM_PE_SHA256 {
        return Err(EngineError::Command {
            message: format!(
                "The OpenVMM that Quayside {} signed didn't match NVX {TAG}'s, so Quayside stopped and kept none of it.",
                env!("CARGO_PKG_VERSION")
            ),
            detail: Some(format!("expected PE digest {OPENVMM_PE_SHA256}\ngot             {digest}")),
        });
    }
    let out = dest.join(pin.path);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    fs::write(&out, &exe).map_err(io_err)?;
    log("OpenVMM, signed by Quayside, is NVX's program.".into());
    Ok(true)
}

/// Downloads, checks and installs the runtime. Progress goes to `log`. Another release's runtime,
/// and anything a cancelled install left, is removed once this one is in place.
pub async fn install(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    if installed(data_dir).is_some() {
        log(format!("NVX {TAG} is already installed"));
        return Ok(());
    }
    let parent = root(data_dir).join("runtime");
    fs::create_dir_all(&parent).map_err(io_err)?;
    let part = parent.join(format!("{TAG}.part"));
    let _ = fs::remove_dir_all(&part);
    fs::create_dir_all(&part).map_err(io_err)?;
    let client = crate::http::client(crate::http::Purpose::Download(None)).map_err(io_err)?;
    let result = async {
        let signed = signed_vmm(&client, &part, token, log).await?;
        if !by_ranges(&client, &part, signed, token, log).await? {
            whole(&client, &part, signed, token, log).await?;
        }
        log("Every file matched its pin. Installing…".into());
        let made = part.clone();
        tokio::task::spawn_blocking(move || make_sandbox_initramfs(&made, &SANDBOX_INITRAMFS)).await.map_err(io_err)??;
        let marker = Installed {
            tag: TAG.into(),
            installed_ms: super::super::now_ms(),
            files: FILES.iter().map(|f| (f.path.to_string(), recorded(f).to_string())).collect(),
        };
        crate::persist::write_json(&part.join(MARKER), &marker).map_err(io_err)?;
        let target = dir(data_dir);
        let _ = fs::remove_dir_all(&target);
        fs::rename(&part, &target).map_err(io_err)?;
        Ok::<_, EngineError>(())
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&part);
        return result;
    }
    if let Ok(others) = fs::read_dir(&parent) {
        for other in others.flatten().filter(|e| e.file_name() != TAG) {
            let _ = fs::remove_dir_all(other.path());
        }
    }
    Ok(())
}

/// Removes every installed runtime. Sandboxes' disks stay.
pub fn remove(data_dir: &Path) -> EngineResult<()> {
    let parent = root(data_dir).join("runtime");
    match fs::remove_dir_all(&parent) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(EngineError::Io(format!("Couldn't remove the microVM runtime: {e}. Stop every microVM sandbox and try again."))),
    }
}

/// Checks the installed files a VM runs against their pins again, as the first start of each
/// session does: OpenVMM by its PE digest, the rest by their SHA-256. Then makes a sandbox's
/// initramfs from NVX's if it's missing or doesn't match its pin.
pub fn verify(data_dir: &Path) -> EngineResult<()> {
    let dir = dir(data_dir);
    for pin in FILES.iter().filter(|f| f.role != Role::Notice) {
        let missing = |e: io::Error| EngineError::Io(format!("The microVM runtime is missing {}: {e}. Download it again.", pin.path));
        let actual = if pin.role == Role::Vmm {
            let bytes = fs::read(dir.join(pin.path)).map_err(missing)?;
            pe_digest(&bytes).unwrap_or_else(|| "a file that isn't a Windows program".into())
        } else {
            sha256_of(&dir.join(pin.path)).map_err(missing)?
        };
        if actual != recorded(pin) {
            return Err(EngineError::Command {
                message: format!("{} changed since Quayside installed it, so no microVM starts until you download the runtime again.", pin.path),
                detail: Some(format!("expected {}\ngot      {actual}", recorded(pin))),
            });
        }
    }
    make_sandbox_initramfs(&dir, &SANDBOX_INITRAMFS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip laid out like the release's: a folder, then stored and deflated entries.
    fn zip_of(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            for (name, data, deflate) in files {
                let method = if *deflate { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
                zip.start_file(format!("{ZIP_ROOT}{name}"), zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    #[test]
    fn the_central_directory_names_each_entry_and_where_it_starts() {
        let bytes = zip_of(&[("bin/openvmm.exe", b"MZ fake vmm", false), ("guest/vmlinux", &[7u8; 5000], true)]);
        let tail = &bytes[bytes.len().saturating_sub(TAIL as usize)..];
        let (size, offset, count) = end_record(tail).unwrap();
        assert_eq!(count, 2);
        let cd = &bytes[offset as usize..(offset + size) as usize];
        let entries = central_directory(cd, count).unwrap();
        assert_eq!(entries[0].name, format!("{ZIP_ROOT}bin/openvmm.exe"));
        assert_eq!((entries[0].method, entries[0].size), (0, 11));
        assert_eq!((entries[1].method, entries[1].size), (8, 5000));
        assert!(entries[1].compressed < 5000, "deflated");

        let local = &bytes[entries[1].offset as usize..];
        assert_eq!(data_start(&local[..10]).unwrap(), None, "not enough of the header yet");
        let start = data_start(local).unwrap().unwrap();
        assert!(start as u64 >= 30 + entries[1].name_len, "{entries:?}");
        assert!(data_start(b"PK\x05\x06 not a local header at all, but long enough").is_err());
        assert!(end_record(b"no end record here").is_err());
    }

    fn pin(data: &'static [u8]) -> &'static Pinned {
        let sha = hex(&Sha256::digest(data));
        Box::leak(Box::new(Pinned { path: "guest/test.bin", size: data.len() as u64, sha256: Box::leak(sha.into_boxed_str()), role: Role::Notice }))
    }

    #[test]
    fn a_file_is_written_as_it_arrives_and_checked_against_its_pin() {
        let dir = crate::live::temp_dir("microvm-unpack");
        let data: &'static [u8] = b"the kernel, or something standing in for it, repeated a few times over";
        let bytes = zip_of(&[("guest/test.bin", data, true)]);
        let (size, offset, count) = end_record(&bytes).unwrap();
        let entry = central_directory(&bytes[offset as usize..(offset + size) as usize], count).unwrap().remove(0);
        let local = &bytes[entry.offset as usize..];
        let start = data_start(local).unwrap().unwrap();
        let compressed = &local[start..start + entry.compressed as usize];

        let good = pin(data);
        let mut unpacker = Unpacker::new(good, entry.method, &dir.join("ok.bin")).unwrap();
        for piece in compressed.chunks(7) {
            unpacker.write(piece).unwrap();
        }
        unpacker.finish().unwrap();
        assert_eq!(fs::read(dir.join("ok.bin")).unwrap(), data);

        let other: &'static Pinned = Box::leak(Box::new(Pinned { sha256: "0".repeat(64).leak(), ..*good }));
        let mut unpacker = Unpacker::new(other, entry.method, &dir.join("bad.bin")).unwrap();
        unpacker.write(compressed).unwrap();
        let error = unpacker.finish().unwrap_err();
        let EngineError::Command { message, detail } = &error else { panic!("{error:?}") };
        assert!(message.contains("didn't match its pinned SHA-256") && message.contains(TAG), "{message}");
        let detail = detail.as_deref().unwrap();
        assert!(detail.contains(&"0".repeat(64)) && detail.contains(good.sha256), "both hashes: {detail}");

        let small: &'static Pinned = Box::leak(Box::new(Pinned { size: 10, ..*good }));
        let mut unpacker = Unpacker::new(small, entry.method, &dir.join("big.bin")).unwrap();
        let refused = unpacker.write(compressed).is_err() || unpacker.finish().is_err();
        assert!(refused, "more than its pinned size is refused");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_pinned_files_are_taken_and_their_sizes_must_match() {
        let entry =
            |name: &str, size: u64| Entry { name: format!("{ZIP_ROOT}{name}"), method: 8, compressed: size / 2, size, offset: 0, name_len: 0, extra_len: 0 };
        let mut entries: Vec<Entry> = FILES.iter().map(|f| entry(f.path, f.size)).collect();
        entries.push(entry("guest/initramfs-ubuntu.cpio.gz", 39_450_494));
        let taken = wanted(&entries).unwrap();
        assert_eq!(taken.len(), FILES.len(), "the other userlands stay behind");
        assert_eq!(taken[0].0.role, Role::Vmm);
        let changed: Vec<Entry> = entries.iter().map(|e| if e.name.ends_with("vmlinux") { Entry { size: 1, ..e.clone() } } else { e.clone() }).collect();
        let error = wanted(&changed).unwrap_err();
        let EngineError::Command { message, detail } = &error else { panic!("{error:?}") };
        assert!(message.contains("guest/vmlinux") && detail.as_deref().is_some_and(|d| d.contains("21808120 bytes") && d.contains("1 bytes")), "{error:?}");
        assert!(wanted(&entries[1..]).unwrap_err().to_string().contains("isn't a zip"), "a missing file");
    }

    #[test]
    fn the_pins_cover_what_a_sandbox_boots_and_its_licenses() {
        for role in [Role::Vmm, Role::Kernel, Role::Initramfs, Role::Distro] {
            assert_eq!(FILES.iter().filter(|f| f.role == role).count(), 1, "{role:?}");
        }
        assert!(FILES.iter().all(|f| f.sha256.len() == 64 && f.sha256.chars().all(|c| c.is_ascii_hexdigit())));
        assert!(["LICENSE", "licenses/COPYING-LINUX", "licenses/LICENSE-OPENVMM", "THIRD_PARTY_NOTICES.md"].iter().all(|p| FILES.iter().any(|f| f.path == *p)));
        assert!(url().ends_with(&format!("/{TAG}/{ASSET}")) && url().starts_with("https://github.com/microsoft/nvx/releases/download/"));
        assert_eq!(progress_line(12_400_000, 68_000_001), "Downloaded 12 of 69 MB");
    }

    #[test]
    fn an_install_without_its_marker_or_with_a_changed_file_isnt_installed() {
        let data = crate::live::temp_dir("microvm-installed");
        assert!(installed(&data).is_none());
        let dir = dir(&data);
        for f in FILES {
            fs::create_dir_all(dir.join(f.path).parent().unwrap()).unwrap();
            fs::File::create(dir.join(f.path)).unwrap().set_len(f.size).unwrap();
        }
        assert!(installed(&data).is_none(), "no marker: the install didn't finish");
        let marker = Installed { tag: TAG.into(), installed_ms: 1, files: FILES.iter().map(|f| (f.path.into(), recorded(f).into())).collect() };
        crate::persist::write_json(&dir.join(MARKER), &marker).unwrap();
        assert!(installed(&data).is_some());
        assert!(verify(&data).unwrap_err().to_string().contains("changed since Quayside installed it"), "the files are zeros, not the pinned ones");
        let vmm = file(Role::Vmm);
        fs::File::create(dir.join(vmm.path)).unwrap().set_len(vmm.size + 9_000).unwrap();
        assert!(installed(&data).is_some(), "a signed OpenVMM is a little bigger");
        fs::File::create(dir.join("guest/vmlinux")).unwrap().set_len(3).unwrap();
        assert!(installed(&data).is_none(), "a file of the wrong size");
        remove(&data).unwrap();
        assert!(!root(&data).join("runtime").exists());
        let _ = fs::remove_dir_all(&data);
    }

    /// A PE32+ program as a linker lays one out, unsigned.
    fn program(code: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let optional = 0x80 + 24;
        b[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        b[optional + 108..optional + 112].copy_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(code);
        b
    }

    /// What Authenticode signing does to a program: a new checksum, the certificate table's
    /// directory entry, and the table at the end.
    fn signed(mut b: Vec<u8>, table: &[u8]) -> Vec<u8> {
        let optional = 0x80 + 24;
        b[optional + 64..optional + 68].copy_from_slice(&0x0123_4567u32.to_le_bytes());
        let security = optional + 112 + 4 * 8;
        let at = b.len() as u32;
        b[security..security + 4].copy_from_slice(&at.to_le_bytes());
        b[security + 4..security + 8].copy_from_slice(&(table.len() as u32).to_le_bytes());
        b.extend_from_slice(table);
        b
    }

    #[test]
    fn signing_a_program_leaves_its_pe_digest_and_changing_it_doesnt() {
        let unsigned = program(b"the program's own code and data");
        let digest = pe_digest(&unsigned).expect("a PE program");
        assert_eq!(pe_digest(&signed(unsigned.clone(), &[7; 2048])).as_deref(), Some(digest.as_str()));
        let mut changed = unsigned.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert_ne!(pe_digest(&signed(changed, &[7; 2048])).as_deref(), Some(digest.as_str()));
        let mut trailing = signed(unsigned.clone(), &[7; 64]);
        trailing.push(0);
        assert_eq!(pe_digest(&trailing), None, "a certificate table that isn't at the end");
        assert_eq!(pe_digest(b"not a program"), None);
        assert_eq!(pe_digest(&unsigned[..0x90]), None, "cut short");
        assert!(signed_vmm_url().ends_with(&format!("/download/v{}/openvmm-{TAG}.exe.gz", env!("CARGO_PKG_VERSION"))));
    }

    /// The release workflow reads the pins from nvx-release.json; they're the ones the app checks.
    #[test]
    fn the_release_workflow_takes_the_same_nvx_release() {
        let pins: serde_json::Value = serde_json::from_str(include_str!("nvx-release.json")).unwrap();
        let text = |key: &str| pins[key].as_str().unwrap_or_default().to_string();
        assert_eq!(text("tag"), TAG);
        assert_eq!(text("commit"), COMMIT);
        assert_eq!(text("url"), url());
        assert_eq!(text("sha256"), ASSET_SHA256);
        assert_eq!(pins["size"].as_u64(), Some(ASSET_SIZE));
        assert_eq!(format!("{}/", text("root")), ZIP_ROOT);
        assert_eq!(text("openvmm"), file(Role::Vmm).path);
        assert_eq!(text("openvmmSha256"), file(Role::Vmm).sha256);
        assert_eq!(text("openvmmPeSha256"), OPENVMM_PE_SHA256);
        assert_eq!(text("signedAsset"), signed_vmm_asset());
        assert_eq!(format!("Linux {}", text("kernel")), KERNEL);
        assert_eq!(text("initramfs"), INITRAMFS);
        assert_eq!(text("userland"), USERLAND);
        for key in ["initramfsPackages", "userlandPackages"] {
            assert!(FILES.iter().any(|f| f.path == text(key)), "{key} is one of the pinned files");
        }
    }

    #[test]
    fn reads_the_runtime_marker_written_by_0_12_0() {
        let marker: Installed = crate::persist::fixtures::load("v0.12.0/microvm-runtime.json");
        assert_eq!((marker.tag.as_str(), marker.installed_ms, marker.files.len()), ("v0.1.0-dev.e5d6ef54c000", 1798499000000, 11));
        assert!(marker.files.iter().any(|(path, sha)| path == "guest/ubuntu-distro.erofs" && sha.len() == 64));
        assert!(marker.files.iter().any(|(path, digest)| path == "bin/openvmm.exe" && digest == OPENVMM_PE_SHA256), "OpenVMM by its PE digest");
    }

    /// One `newc` entry: its header, then its name and its data, each padded to four bytes.
    fn newc(name: &str, mode: u32, links: u32, data: &[u8]) -> Vec<u8> {
        let fields = [1, mode, 0, 0, links, 0, data.len() as u32, 0, 0, 0, 0, name.len() as u32 + 1, 0];
        let mut out = b"070701".to_vec();
        for field in fields {
            out.extend(format!("{field:08X}").bytes());
        }
        out.extend(name.bytes().chain([0]));
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(data).unwrap();
        gz.finish().unwrap()
    }

    /// An initramfs laid out like NVX's: its boot's files among those of its other modes, and a
    /// trailer padded to a block.
    fn initramfs() -> (Vec<(&'static str, Vec<u8>)>, Vec<u8>) {
        let (dir, file, link, device) = (0o040755, 0o100755, 0o120777, 0o020600);
        let entries = vec![
            ("bin", newc("bin", dir, 2, b"")),
            ("init", newc("init", file, 1, b"#!/bin/sh\nexec /sbin/nvx-init \"$@\"\n")),
            ("bin/busybox", newc("bin/busybox", file, 1, b"\x7fELF busybox")),
            ("bin/sh", newc("bin/sh", link, 1, b"/bin/busybox")),
            ("bin/mount", newc("bin/mount", file, 1, b"\x7fELF util-linux mount")),
            ("usr/bin/lsblk", newc("usr/bin/lsblk", file, 1, b"\x7fELF lsblk")),
            ("usr/lib/libmount.so.1.1.0", newc("usr/lib/libmount.so.1.1.0", file, 1, b"\x7fELF libmount")),
            ("usr/lib/libmount.so.1", newc("usr/lib/libmount.so.1", link, 1, b"libmount.so.1.1.0")),
            ("usr/lib/libcrypto.so.3", newc("usr/lib/libcrypto.so.3", file, 1, &[3u8; 999])),
            ("sbin/nvx-init", newc("sbin/nvx-init", file, 1, b"\x7fELF nvx-init")),
            ("sbin/nvx-snapshot", newc("sbin/nvx-snapshot", file, 1, b"#!/bin/sh\n")),
            ("etc/passwd", newc("etc/passwd", 0o100644, 1, b"root:x:0:0:root:/root:/bin/sh\n")),
            ("etc/ssl/certs/ca-certificates.crt", newc("etc/ssl/certs/ca-certificates.crt", 0o100644, 1, b"-----BEGIN CERTIFICATE-----")),
            ("dev/console", newc("dev/console", device, 1, b"")),
        ];
        let trailer = [newc("TRAILER!!!", 0, 1, b""), vec![0; 300]].concat();
        (entries, trailer)
    }

    #[test]
    fn a_sandbox_initramfs_keeps_what_its_boot_runs_byte_for_byte() {
        let (entries, trailer) = initramfs();
        let archive = [entries.iter().flat_map(|(_, bytes)| bytes.clone()).collect(), trailer.clone()].concat();
        let made = sandbox_initramfs(&gzip(&archive)).unwrap();
        let kept = [
            "bin",
            "init",
            "bin/busybox",
            "bin/sh",
            "bin/mount",
            "usr/lib/libmount.so.1.1.0",
            "usr/lib/libmount.so.1",
            "sbin/nvx-init",
            "etc/passwd",
            "dev/console",
        ];
        let expected: Vec<u8> = entries.iter().filter(|(name, _)| kept.contains(name)).flat_map(|(_, bytes)| bytes.clone()).chain(trailer).collect();
        assert_eq!(made, expected, "the boot's entries in order, then the trailer; NVX's other programs, libraries and certificates stay behind");
    }

    #[test]
    fn an_initramfs_quayside_cant_take_apart_is_refused() {
        let refused = |archive: &[u8], says: &str| {
            let error = sandbox_initramfs(&gzip(archive)).unwrap_err();
            let EngineError::Command { message, detail } = &error else { panic!("{error:?}") };
            assert!(message.contains("couldn't make a sandbox's initramfs") && detail.as_deref().is_some_and(|d| d.contains(says)), "{error:?}");
        };
        let (entries, _) = initramfs();
        let body: Vec<u8> = entries.iter().flat_map(|(_, bytes)| bytes.clone()).collect();
        refused(&body, "ends before its trailer");
        refused(&[b'x'; 200], "isn't a newc header");
        let busybox = newc("bin/busybox", 0o100755, 1, &[7u8; 64]);
        refused(&busybox[..busybox.len() - 32], "runs past the end");
        refused(&[newc("bin/busybox", 0o100755, 2, b"one of two names"), newc("TRAILER!!!", 0, 1, b"")].concat(), "hard link");
        assert!(sandbox_initramfs(b"not gzip").is_err());
    }

    #[test]
    fn a_sandbox_initramfs_is_made_once_and_made_again_when_it_changes() {
        let dir = crate::live::temp_dir("microvm-initramfs");
        let nvx = dir.join(file(Role::Initramfs).path);
        fs::create_dir_all(nvx.parent().unwrap()).unwrap();
        let (entries, trailer) = initramfs();
        let gz = gzip(&[entries.iter().flat_map(|(_, bytes)| bytes.clone()).collect(), trailer].concat());
        fs::write(&nvx, &gz).unwrap();
        let made = sandbox_initramfs(&gz).unwrap();
        let pin = Pinned { size: made.len() as u64, sha256: hex(&Sha256::digest(&made)).leak(), ..SANDBOX_INITRAMFS };
        let path = dir.join(pin.path);

        make_sandbox_initramfs(&dir, &pin).unwrap();
        assert_eq!(fs::read(&path).unwrap(), made);
        // One that matches its pin is kept: NVX's isn't read again.
        fs::remove_file(&nvx).unwrap();
        make_sandbox_initramfs(&dir, &pin).unwrap();
        // One that changed is made again.
        fs::write(&nvx, &gz).unwrap();
        fs::write(&path, b"changed").unwrap();
        make_sandbox_initramfs(&dir, &pin).unwrap();
        assert_eq!(fs::read(&path).unwrap(), made);
        // One that doesn't come out as pinned is refused, and nothing is left of it.
        fs::remove_file(&path).unwrap();
        let other = Pinned { sha256: "0".repeat(64).leak(), ..pin };
        let error = make_sandbox_initramfs(&dir, &other).unwrap_err();
        let EngineError::Command { detail, .. } = &error else { panic!("{error:?}") };
        assert!(detail.as_deref().is_some_and(|d| d.contains(&"0".repeat(64)) && d.contains(pin.sha256)), "both hashes: {error:?}");
        assert!(!path.exists() && !path.with_extension("cpio.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
