//! One layer's files, read from its tar stream in a single pass. The uncompressed tar is kept
//! beside the index, so reading any file later is a seek, never a rescan.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use xxhash_rust::xxh3::Xxh3;

const MAGIC: &[u8; 4] = b"QSLI";
const VERSION: u8 = 1;
/// Bytes enough to recognize a compressed stream or a tar header.
pub const SNIFF_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    None,
    Gzip,
    Zstd,
}

/// What a blob holds: a compressed stream, a plain tar, or (`None`) something that isn't a layer.
pub fn sniff(prefix: &[u8]) -> Option<Compression> {
    if prefix.starts_with(&[0x1f, 0x8b]) {
        Some(Compression::Gzip)
    } else if prefix.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Some(Compression::Zstd)
    } else if prefix.len() >= 262 && &prefix[257..262] == b"ustar" {
        Some(Compression::None)
    } else if prefix.len() >= SNIFF_BYTES && prefix[..SNIFF_BYTES].iter().all(|b| *b == 0) {
        // An empty layer is just the end-of-archive blocks.
        Some(Compression::None)
    } else {
        None
    }
}

/// Reads up to `n` bytes, fewer only at the end of the stream.
pub fn peek(reader: &mut impl Read, n: usize) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(n);
    reader.by_ref().take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File = 0,
    Dir = 1,
    Symlink = 2,
    Hardlink = 3,
    Other = 4,
}

impl Kind {
    fn from_u8(v: u8) -> Kind {
        match v {
            0 => Kind::File,
            1 => Kind::Dir,
            2 => Kind::Symlink,
            3 => Kind::Hardlink,
            _ => Kind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Relative to the image root, without a leading slash: `usr/bin/node`.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    /// Permission bits (`0o7777`).
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: i64,
    /// Target of a symbolic or hard link; empty otherwise.
    pub link: String,
    /// Where the file's bytes start in the uncompressed layer tar.
    pub offset: u64,
    /// XXH3 of the file's contents, so rewrites with identical bytes aren't counted as changes.
    pub hash: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerIndex {
    /// Sorted by path, one entry per path (the last one in the tar wins, as when extracting).
    pub entries: Vec<Entry>,
    /// Paths this layer deletes (`.wh.<name>`).
    pub whiteouts: Vec<String>,
    /// Folders this layer empties before adding its own entries (`.wh..wh..opq`).
    pub opaque: Vec<String>,
    /// Size of the uncompressed tar.
    pub tar_size: u64,
}

impl LayerIndex {
    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.entries.binary_search_by(|e| e.path.as_str().cmp(path)).ok().map(|i| &self.entries[i])
    }
}

/// `/a/./b/../c/` becomes `a/c`. Leading slashes and `..` can't climb above the root; the root
/// itself is `None`.
pub fn normalize(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn split_last(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", path),
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

/// Bounds on reading one layer, for blobs that come from somewhere else (a registry).
pub struct Limits<'a> {
    /// The most uncompressed bytes the tar may hold.
    pub max_bytes: u64,
    /// The most entries (files, folders, links, whiteouts) it may hold.
    pub max_entries: usize,
    /// Checked as the layer is read; reading stops once it says so.
    pub cancelled: &'a dyn Fn() -> bool,
}

fn never() -> bool {
    false
}

impl Limits<'static> {
    pub const NONE: Limits<'static> = Limits { max_bytes: u64::MAX, max_entries: usize::MAX, cancelled: &never };
}

pub fn cancelled_error() -> io::Error {
    io::Error::other("Cancelled.")
}

/// Passes bytes through while copying them to `out`, hashing them and counting them.
struct Tee<'a, R, W, F> {
    inner: R,
    out: &'a mut W,
    hasher: Sha256,
    count: u64,
    on_bytes: F,
    max_bytes: u64,
    cancelled: &'a dyn Fn() -> bool,
}

impl<R: Read, W: Write, F: FnMut(u64)> Read for Tee<'_, R, W, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if (self.cancelled)() {
            return Err(cancelled_error());
        }
        let n = self.inner.read(buf)?;
        if self.count.saturating_add(n as u64) > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("The layer unpacks to more than {} MiB, more than Quayside will read.", self.max_bytes >> 20),
            ));
        }
        if n > 0 {
            self.out.write_all(&buf[..n])?;
            self.hasher.update(&buf[..n]);
            self.count += n as u64;
            (self.on_bytes)(self.count);
        }
        Ok(n)
    }
}

pub struct Indexed {
    pub index: LayerIndex,
    /// `sha256:<hex>` of the uncompressed tar: the layer's identity in the image config.
    pub diff_id: String,
}

fn decoder<'a>(raw: impl Read + 'a, compression: Compression) -> io::Result<Box<dyn Read + 'a>> {
    Ok(match compression {
        Compression::None => Box::new(raw),
        Compression::Gzip => Box::new(flate2::read::MultiGzDecoder::new(BufReader::with_capacity(256 << 10, raw))),
        Compression::Zstd => Box::new(zstd::stream::read::Decoder::new(raw)?),
    })
}

/// Reads a layer blob once: decompresses it, writes the plain tar to `out`, and indexes every
/// entry. `on_bytes` receives the uncompressed bytes read so far.
pub fn index_layer(raw: impl Read, compression: Compression, out: &mut impl Write, on_bytes: impl FnMut(u64)) -> io::Result<Indexed> {
    index_layer_limited(raw, compression, out, on_bytes, &Limits::NONE)
}

/// `index_layer`, failing once the layer outgrows `limits` or is cancelled.
pub fn index_layer_limited(raw: impl Read, compression: Compression, out: &mut impl Write, on_bytes: impl FnMut(u64), limits: &Limits<'_>) -> io::Result<Indexed> {
    let tee = Tee { inner: decoder(raw, compression)?, out, hasher: Sha256::new(), count: 0, on_bytes, max_bytes: limits.max_bytes, cancelled: limits.cancelled };
    let mut archive = tar::Archive::new(tee);
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut whiteouts = Vec::new();
    let mut opaque = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    let mut records = 0usize;
    for item in archive.entries()? {
        let mut item = item?;
        let header = item.header();
        let kind = match header.entry_type() {
            tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::GNUSparse => Kind::File,
            tar::EntryType::Directory => Kind::Dir,
            tar::EntryType::Symlink => Kind::Symlink,
            tar::EntryType::Link => Kind::Hardlink,
            tar::EntryType::Char | tar::EntryType::Block | tar::EntryType::Fifo => Kind::Other,
            // Metadata records (PAX, GNU long names) are folded into the entries they describe.
            _ => continue,
        };
        records += 1;
        if records > limits.max_entries {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("The layer holds more than {} entries, more than Quayside will read.", limits.max_entries)));
        }
        if (limits.cancelled)() {
            return Err(cancelled_error());
        }
        let mode = header.mode().unwrap_or(0) & 0o7777;
        let uid = u32::try_from(header.uid().unwrap_or(0)).unwrap_or(u32::MAX);
        let gid = u32::try_from(header.gid().unwrap_or(0)).unwrap_or(u32::MAX);
        let mtime = i64::try_from(header.mtime().unwrap_or(0)).unwrap_or(0);
        let Some(path) = normalize(&String::from_utf8_lossy(&item.path_bytes())) else { continue };
        let (dir, name) = split_last(&path);
        if name == ".wh..wh..opq" {
            opaque.push(dir.to_string());
            continue;
        }
        if let Some(target) = name.strip_prefix(".wh.") {
            // `.wh..wh.*` names are overlay bookkeeping, not deletions.
            if !target.starts_with(".wh.") && !target.is_empty() {
                whiteouts.push(join(dir, target));
            }
            continue;
        }
        let link = item.link_name_bytes().map(|l| String::from_utf8_lossy(&l).into_owned()).unwrap_or_default();
        let link = if kind == Kind::Hardlink { normalize(&link).unwrap_or_default() } else { link };
        let size = if kind == Kind::File { item.size() } else { 0 };
        let offset = item.raw_file_position();
        let mut hash = 0;
        if kind == Kind::File {
            let mut hasher = Xxh3::new();
            loop {
                let n = item.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            hash = hasher.digest();
        }
        let entry = Entry { path, kind, size, mode, uid, gid, mtime, link, offset, hash };
        match seen.get(&entry.path) {
            Some(&i) => entries[i] = entry,
            None => {
                seen.insert(entry.path.clone(), entries.len());
                entries.push(entry);
            }
        }
    }
    // The tar ends with padding after its last entry; it's part of the layer's digest.
    let mut tee = archive.into_inner();
    io::copy(&mut tee, &mut io::sink())?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    whiteouts.sort();
    whiteouts.dedup();
    opaque.sort();
    opaque.dedup();
    let diff_id = format!("sha256:{}", hex(tee.hasher.finalize().as_slice()));
    Ok(Indexed { index: LayerIndex { entries, whiteouts, opaque, tar_size: tee.count }, diff_id })
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

// ───────────── Reading files ─────────────

/// The entry whose bytes hold a path's contents: itself, or a hard link's target.
pub fn content_entry<'a>(index: &'a LayerIndex, entry: &'a Entry) -> io::Result<&'a Entry> {
    if entry.kind != Kind::Hardlink {
        return Ok(entry);
    }
    index
        .find(&entry.link)
        .filter(|t| t.kind == Kind::File)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("/{} links to /{}, which isn't in the same layer.", entry.path, entry.link)))
}

/// Opens a file's bytes in a layer tar, limited to the file's own size.
pub fn open_contents(tar: &Path, entry: &Entry) -> io::Result<io::Take<File>> {
    let mut file = File::open(tar)?;
    file.seek(SeekFrom::Start(entry.offset))?;
    Ok(file.take(entry.size))
}

// ───────────── On-disk format ─────────────

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// A compact binary form: about 60 bytes plus the path per entry, read back in milliseconds.
pub fn encode(index: &LayerIndex) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + index.entries.iter().map(|e| 64 + e.path.len() + e.link.len()).sum::<usize>());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    put_u64(&mut out, index.tar_size);
    put_u32(&mut out, index.entries.len() as u32);
    for e in &index.entries {
        put_str(&mut out, &e.path);
        out.push(e.kind as u8);
        put_u64(&mut out, e.size);
        put_u32(&mut out, e.mode);
        put_u32(&mut out, e.uid);
        put_u32(&mut out, e.gid);
        put_u64(&mut out, e.mtime as u64);
        put_str(&mut out, &e.link);
        put_u64(&mut out, e.offset);
        put_u64(&mut out, e.hash);
    }
    for list in [&index.whiteouts, &index.opaque] {
        put_u32(&mut out, list.len() as u32);
        for s in list {
            put_str(&mut out, s);
        }
    }
    out
}

struct Cursor<'a>(&'a [u8]);

fn truncated() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "The layer index is truncated.")
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        if self.0.len() < n {
            return Err(truncated());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        self.take(4)?.try_into().map(u32::from_le_bytes).map_err(|_| truncated())
    }
    fn u64(&mut self) -> io::Result<u64> {
        self.take(8)?.try_into().map(u64::from_le_bytes).map_err(|_| truncated())
    }
    fn str(&mut self) -> io::Result<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "The layer index has an unreadable path."))
    }
    fn strings(&mut self) -> io::Result<Vec<String>> {
        let n = self.u32()? as usize;
        (0..n).map(|_| self.str()).collect()
    }
}

pub fn decode(bytes: &[u8]) -> io::Result<LayerIndex> {
    let mut c = Cursor(bytes);
    if c.take(4)? != MAGIC || c.u8()? != VERSION {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "The layer index is from another version."));
    }
    let tar_size = c.u64()?;
    let count = c.u32()? as usize;
    let mut entries = Vec::with_capacity(count.min(bytes.len() / 60));
    for _ in 0..count {
        entries.push(Entry {
            path: c.str()?,
            kind: Kind::from_u8(c.u8()?),
            size: c.u64()?,
            mode: c.u32()?,
            uid: c.u32()?,
            gid: c.u32()?,
            mtime: c.u64()? as i64,
            link: c.str()?,
            offset: c.u64()?,
            hash: c.u64()?,
        });
    }
    let whiteouts = c.strings()?;
    let opaque = c.strings()?;
    Ok(LayerIndex { entries, whiteouts, opaque, tar_size })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A layer tar built in memory, with names written exactly as given (even `..`): `(path,
    /// contents)` for files, a trailing `/` for folders, and contents `-> target` for symlinks.
    pub fn layer(items: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, body) in items {
            let mut header = tar::Header::new_gnu();
            header.set_mtime(1_700_000_000);
            header.set_uid(0);
            header.set_gid(0);
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            let data: &[u8] = if path.ends_with('/') {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                &[]
            } else if let Some(target) = body.strip_prefix("-> ") {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_mode(0o777);
                header.set_link_name(target).unwrap();
                &[]
            } else {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o644);
                body.as_bytes()
            };
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder.append(&header, data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    pub fn index_of(tar: &[u8]) -> Indexed {
        let compression = sniff(tar).expect("a tar");
        index_layer(tar, compression, &mut io::sink(), |_| {}).unwrap()
    }

    #[test]
    fn whiteouts_and_opaque_folders_are_recorded_not_listed() {
        let tar = layer(&[("etc/", ""), ("etc/.wh.motd", ""), ("var/cache/.wh..wh..opq", ""), ("var/cache/new", "x"), ("tmp/.wh..wh.plnk", "")]);
        let indexed = index_of(&tar);
        let paths: Vec<_> = indexed.index.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["etc", "var/cache/new"]);
        assert_eq!(indexed.index.whiteouts, ["etc/motd"]);
        assert_eq!(indexed.index.opaque, ["var/cache"]);
    }

    #[test]
    fn files_record_where_their_bytes_are() {
        let tar = layer(&[("./app/", ""), ("./app/hello.txt", "hello"), ("app/link", "-> hello.txt")]);
        let indexed = index_of(&tar);
        let file = indexed.index.find("app/hello.txt").unwrap();
        assert_eq!(file.size, 5);
        assert_eq!(&tar[file.offset as usize..file.offset as usize + 5], b"hello");
        let link = indexed.index.find("app/link").unwrap();
        assert_eq!((link.kind, link.link.as_str()), (Kind::Symlink, "hello.txt"));
        assert_eq!(indexed.index.tar_size, tar.len() as u64);
        assert_eq!(indexed.diff_id, format!("sha256:{}", hex(Sha256::digest(&tar).as_slice())));
    }

    #[test]
    fn compressed_layers_are_recognized_and_decoded() {
        let tar = layer(&[("a.txt", "a")]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let gz = gz.finish().unwrap();
        let zst = zstd::stream::encode_all(&tar[..], 1).unwrap();
        assert_eq!(sniff(&gz), Some(Compression::Gzip));
        assert_eq!(sniff(&zst), Some(Compression::Zstd));
        assert_eq!(sniff(&tar), Some(Compression::None));
        assert_eq!(sniff(&[0u8; 1024]), Some(Compression::None));
        assert_eq!(sniff(b"{\"schemaVersion\":2}"), None);
        let plain = index_of(&tar);
        for blob in [gz, zst] {
            let mut out = Vec::new();
            let indexed = index_layer(&blob[..], sniff(&blob).unwrap(), &mut out, |_| {}).unwrap();
            assert_eq!(out, tar, "the cached tar is the uncompressed layer");
            assert_eq!(indexed.diff_id, plain.diff_id);
            assert_eq!(indexed.index, plain.index);
        }
    }

    #[test]
    fn paths_cannot_climb_out_of_the_root() {
        assert_eq!(normalize("../../etc/passwd").as_deref(), Some("etc/passwd"));
        assert_eq!(normalize("/a/./b/../c/").as_deref(), Some("a/c"));
        assert_eq!(normalize("./"), None);
        let tar = layer(&[("x/../../escape.txt", "no")]);
        assert_eq!(index_of(&tar).index.entries[0].path, "escape.txt");
    }

    #[test]
    fn the_last_copy_of_a_path_wins() {
        let tar = layer(&[("a", "one"), ("a", "three")]);
        let index = index_of(&tar).index;
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].size, 5);
    }

    #[test]
    fn untrusted_layers_are_bounded() {
        let tar = layer(&[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let gz = gz.finish().unwrap();
        let run = |limits: &Limits<'_>| index_layer_limited(&gz[..], Compression::Gzip, &mut io::sink(), |_| {}, limits);
        assert!(run(&Limits { max_bytes: tar.len() as u64, max_entries: 3, cancelled: &never }).is_ok());
        let big = run(&Limits { max_bytes: 1024, max_entries: 3, cancelled: &never }).err().unwrap();
        assert!(big.to_string().contains("more than"), "{big}");
        let many = run(&Limits { max_bytes: u64::MAX, max_entries: 2, cancelled: &never }).err().unwrap();
        assert!(many.to_string().contains("entries"), "{many}");
        let stop = || true;
        assert_eq!(run(&Limits { max_bytes: u64::MAX, max_entries: 3, cancelled: &stop }).err().unwrap().to_string(), "Cancelled.");
    }

    #[test]
    fn the_binary_form_round_trips() {
        let tar = layer(&[("bin/", ""), ("bin/sh", "#!"), ("bin/ash", "-> sh"), (".wh.gone", "")]);
        let index = index_of(&tar).index;
        assert_eq!(decode(&encode(&index)).unwrap(), index);
        assert!(decode(b"QSLI\x09").is_err());
        assert!(decode(&encode(&index)[..20]).is_err());
    }
}
