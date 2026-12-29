//! Root file systems for new WSL distros: downloaded into Quayside's downloads folder and checked
//! against their pinned SHA-256 (`catalog`), then fed to `wsl --import` through its input and
//! checked again as they go, so a file swapped after the first check never reaches WSL whole. A
//! download goes to `<file>.partial` and takes its name only once its hash matches, so a cancelled
//! or broken one leaves nothing behind. A copy already here is checked again before each use; one
//! that doesn't match is deleted, and the error names both hashes.

use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use super::catalog::Pinned;
use crate::{
    engine::error::{EngineError, EngineResult},
    telemetry::TimedSend,
};

/// How long a download may go without a byte before Quayside gives up on it.
const IDLE: Duration = Duration::from_secs(60);

pub fn path(dir: &Path, pinned: &Pinned) -> PathBuf {
    dir.join(pinned.file_name())
}

fn partial(dir: &Path, pinned: &Pinned) -> PathBuf {
    dir.join(format!("{}.partial", pinned.file_name()))
}

/// Downloaded already, as far as its size says; its hash is checked again before it's used.
pub fn cached(dir: &Path, pinned: &Pinned) -> bool {
    std::fs::metadata(path(dir, pinned)).is_ok_and(|m| m.len() == pinned.bytes)
}

/// A file's SHA-256, read in pieces. Blocking: run it on the blocking pool.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// What a download that doesn't match its pin says: both hashes, and where it came from.
pub fn mismatch(pinned: &Pinned, actual: &str) -> EngineError {
    EngineError::Command {
        message: format!("The download's SHA-256 is {actual}, not the pinned {}, so Quayside deleted it and stopped.", pinned.sha256),
        detail: Some(format!("Expected {}\nGot      {actual}\nFrom     {}", pinned.sha256, pinned.url)),
    }
}

/// What an import says when the file changed between its check and the import's end.
pub const CHANGED: &str =
    "The download changed while Quayside imported it, so Quayside stopped the import and deleted the file. Try again to download it afresh.";

/// The error for a root file system whose SHA-256 stopped matching its pin as it streamed into the
/// import.
pub fn changed_while_importing(expected: &str, actual: &str) -> EngineError {
    EngineError::Command { message: CHANGED.into(), detail: Some(format!("Expected {expected}\nGot      {actual}")) }
}

/// Downloads `pinned` into `dir` unless it's there already, reporting bytes as they arrive. Returns
/// the file to check, and whether it was there before.
pub async fn download(
    dir: &Path,
    pinned: &Pinned,
    token: &CancellationToken,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> EngineResult<(PathBuf, bool)> {
    if cached(dir, pinned) {
        return Ok((path(dir, pinned), true));
    }
    tokio::fs::create_dir_all(dir).await.map_err(|e| EngineError::Io(format!("Quayside couldn't make {}: {e}", dir.display())))?;
    let partial = partial(dir, pinned);
    let result = stream(pinned, &partial, token, progress).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result.map(|()| (partial, false))
}

async fn stream(pinned: &Pinned, to: &Path, token: &CancellationToken, progress: &mut (dyn FnMut(u64, Option<u64>) + Send)) -> EngineResult<()> {
    // The reason goes in the message, which the step shows; the detail keeps where it came from.
    let net = |e: &dyn std::fmt::Display| EngineError::Command {
        message: format!("Quayside couldn't download {}: {e}", pinned.file_name()),
        detail: Some(pinned.url.to_string()),
    };
    let client = crate::http::client(crate::http::Purpose::Download(None)).map_err(|e| net(&e))?;
    let response = tokio::select! {
        () = token.cancelled() => return Err(EngineError::Cancelled),
        r = tokio::time::timeout(IDLE, client.get(pinned.url).send_timed()) => r.map_err(|_| net(&"It didn't answer within a minute."))?,
    };
    let mut response = response.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let total = response.content_length().or(Some(pinned.bytes));
    let mut file = tokio::fs::File::create(to).await.map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", to.display())))?;
    let mut got = 0u64;
    progress(0, total);
    loop {
        let chunk = tokio::select! {
            () = token.cancelled() => return Err(EngineError::Cancelled),
            c = tokio::time::timeout(IDLE, response.chunk()) => c,
        };
        let bytes = match chunk {
            Err(_) => return Err(net(&"The download stalled for a minute.")),
            Ok(Err(e)) => return Err(net(&e)),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(bytes))) => bytes,
        };
        got += bytes.len() as u64;
        // The pin says how big it is; anything past that can't be the pinned file.
        if got > pinned.bytes {
            return Err(net(&format!("It's larger than the pinned {} bytes.", pinned.bytes)));
        }
        file.write_all(&bytes).await.map_err(|e| EngineError::Io(format!("Quayside couldn't write {}: {e}", to.display())))?;
        progress(got, total);
    }
    file.flush().await?;
    Ok(())
}

/// Checks a downloaded file against its pin, giving it its final name when it matches and deleting
/// it when it doesn't. Returns the file and its hash.
pub async fn verify(dir: &Path, file: PathBuf, pinned: &Pinned) -> EngineResult<(PathBuf, String)> {
    let checked = file.clone();
    let actual = tokio::task::spawn_blocking(move || sha256_file(&checked)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    let actual = actual.map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", file.display())))?;
    if !actual.eq_ignore_ascii_case(pinned.sha256) {
        let _ = tokio::fs::remove_file(&file).await;
        return Err(mismatch(pinned, &actual));
    }
    let done = path(dir, pinned);
    if file != done {
        tokio::fs::rename(&file, &done).await.map_err(|e| EngineError::Io(format!("Quayside couldn't keep {}: {e}", done.display())))?;
    }
    Ok((done, actual))
}
