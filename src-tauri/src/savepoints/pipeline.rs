//! The bytes a backup is made of: a volume's tar stream, compressed with zstd, then encrypted with
//! age when there's a passphrase. Both directions run on a blocking thread, fed and drained over
//! bounded channels, so a backup streams from the engine to its destination (and back) without the
//! volume ever sitting in memory or in a temporary file.

use std::io::{self, BufReader, Read, Write};

use age::secrecy::SecretString;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

/// What crosses a channel at a time.
pub const CHUNK: usize = 1 << 20;
/// Chunks in flight on a channel; a slow side holds the other back rather than filling memory.
pub const DEPTH: usize = 8;
/// zstd's level 3: keeps up with a disk and comes out about as small as gzip -9.
const LEVEL: i32 = 3;
/// scrypt's work factor for a new backup, 2^18: about a second and 256 MB, as age suggests, and the
/// same on every PC so a backup made on a fast one opens on a slow one.
const WORK: u8 = 18;
/// The most work Quayside spends opening a backup: 2^20, about 1 GB of memory.
const MAX_WORK: u8 = 20;

/// Reads the chunks sent over a channel, on a blocking thread. A sender that sends an error ends
/// the stream with it; one that drops ends it cleanly.
pub struct ChannelReader {
    rx: mpsc::Receiver<io::Result<Vec<u8>>>,
    buf: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    pub fn new(rx: mpsc::Receiver<io::Result<Vec<u8>>>) -> Self {
        Self { rx, buf: Vec::new(), pos: 0 }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.blocking_recv() {
                Some(Ok(chunk)) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Some(Err(e)) => return Err(e),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Sends what's written over a channel in chunks, from a blocking thread. `flush` sends what's
/// buffered; a receiver that's gone is a broken pipe.
pub struct ChannelWriter {
    tx: mpsc::Sender<Vec<u8>>,
    buf: Vec<u8>,
}

impl ChannelWriter {
    pub fn new(tx: mpsc::Sender<Vec<u8>>) -> Self {
        Self { tx, buf: Vec::with_capacity(CHUNK) }
    }

    fn send(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        self.tx.blocking_send(chunk).map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the other end stopped reading"))
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.send()
    }
}

/// Counts and hashes what passes through to `inner`.
pub struct Tally<W> {
    pub inner: W,
    pub bytes: u64,
    hash: Sha256,
}

impl<W> Tally<W> {
    pub fn new(inner: W) -> Self {
        Self { inner, bytes: 0, hash: Sha256::new() }
    }

    /// `sha256:<hex>` of everything written.
    pub fn digest(&self) -> String {
        format!("sha256:{}", hex(&self.hash.clone().finalize()))
    }
}

impl<W: Write> Write for Tally<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(data)?;
        self.hash.update(&data[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Counts and hashes what's read through it.
pub struct Counted<R> {
    inner: R,
    pub bytes: u64,
    hash: Sha256,
}

impl<R> Counted<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, bytes: 0, hash: Sha256::new() }
    }

    pub fn digest(&self) -> String {
        format!("sha256:{}", hex(&self.hash.clone().finalize()))
    }
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(out)?;
        self.hash.update(&out[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What encoding wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encoded {
    /// The tar stream's bytes.
    pub tar_bytes: u64,
    /// What was written, compressed and maybe encrypted.
    pub bytes: u64,
    pub sha256: String,
}

/// Copies `input` into `out` a chunk at a time, reporting the bytes copied so far.
fn pump(input: &mut impl Read, out: &mut impl Write, progress: &mut impl FnMut(u64)) -> io::Result<u64> {
    let mut buf = vec![0u8; 256 << 10];
    let mut total = 0u64;
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        out.write_all(&buf[..n])?;
        total += n as u64;
        progress(total);
    }
}

fn recipient(passphrase: SecretString, work: u8) -> age::scrypt::Recipient {
    let mut recipient = age::scrypt::Recipient::new(passphrase);
    recipient.set_work_factor(work);
    recipient
}

/// tar → zstd → age (with a passphrase) → `out`. Returns what it wrote, and `out`.
pub fn encode<W: Write>(input: impl Read, out: W, passphrase: Option<SecretString>, progress: impl FnMut(u64)) -> io::Result<(Encoded, W)> {
    encode_with(input, out, passphrase, WORK, progress)
}

pub fn encode_with<W: Write>(
    mut input: impl Read,
    out: W,
    passphrase: Option<SecretString>,
    work: u8,
    mut progress: impl FnMut(u64),
) -> io::Result<(Encoded, W)> {
    let tally = Tally::new(out);
    let (tar_bytes, mut tally) = match passphrase {
        None => {
            let mut zstd = zstd::stream::write::Encoder::new(tally, LEVEL)?;
            let n = pump(&mut input, &mut zstd, &mut progress)?;
            (n, zstd.finish()?)
        }
        Some(passphrase) => {
            let recipient = recipient(passphrase, work);
            let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient)).map_err(io::Error::other)?;
            let mut zstd = zstd::stream::write::Encoder::new(encryptor.wrap_output(tally)?, LEVEL)?;
            let n = pump(&mut input, &mut zstd, &mut progress)?;
            (n, zstd.finish()?.finish()?)
        }
    };
    tally.flush()?;
    let encoded = Encoded { tar_bytes, bytes: tally.bytes, sha256: tally.digest() };
    Ok((encoded, tally.inner))
}

/// Why a backup wouldn't open, in words.
pub fn decrypt_error(e: age::DecryptError) -> io::Error {
    use age::DecryptError::*;
    let message = match e {
        NoMatchingKeys | DecryptionFailed | KeyDecryptionFailed | InvalidMac => "The passphrase doesn't open this backup.".to_string(),
        ExcessiveWork { required, .. } => format!("This backup was encrypted with more work (2^{required}) than Quayside spends opening one (2^{MAX_WORK})."),
        InvalidHeader | UnknownFormat => "This backup's encryption isn't age's, or the file is damaged.".to_string(),
        Io(e) => return e,
        other => other.to_string(),
    };
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Whether bytes start like an age file.
pub fn is_age(start: &[u8]) -> bool {
    start.starts_with(b"age-encryption.org/v1")
}

/// Whether bytes start like a zstd frame.
pub fn is_zstd(start: &[u8]) -> bool {
    start.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
}

/// What decoding read and wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// What was read, compressed and maybe encrypted.
    pub bytes: u64,
    pub sha256: String,
    /// The tar stream written out.
    pub tar_bytes: u64,
}

/// `input` (age when it starts like age, then zstd, or a plain tar) → the tar stream into `out`.
pub fn decode(input: impl Read, mut out: impl Write, passphrase: Option<SecretString>, mut progress: impl FnMut(u64)) -> io::Result<Decoded> {
    let mut counted = BufReader::with_capacity(CHUNK, Counted::new(input));
    let start = io::BufRead::fill_buf(&mut counted)?.to_vec();
    let tar_bytes = if is_age(&start) {
        let passphrase = passphrase.ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "This backup is encrypted. Enter its passphrase."))?;
        let decryptor = age::Decryptor::new_buffered(&mut counted).map_err(decrypt_error)?;
        if !decryptor.is_scrypt() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "This backup is encrypted to a key, not a passphrase, so Quayside can't open it."));
        }
        let mut identity = age::scrypt::Identity::new(passphrase);
        identity.set_max_work_factor(MAX_WORK);
        let plain = decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).map_err(decrypt_error)?;
        let mut zstd = zstd::stream::read::Decoder::new(plain)?;
        pump(&mut zstd, &mut out, &mut progress)?
    } else if is_zstd(&start) {
        let mut zstd = zstd::stream::read::Decoder::with_buffer(&mut counted)?;
        pump(&mut zstd, &mut out, &mut progress)?
    } else {
        pump(&mut counted, &mut out, &mut progress)?
    };
    out.flush()?;
    // Whatever trails the last frame still counts toward the file's digest.
    io::copy(&mut counted, &mut io::sink())?;
    let counted = counted.into_inner();
    Ok(Decoded { bytes: counted.bytes, sha256: counted.digest(), tar_bytes })
}
