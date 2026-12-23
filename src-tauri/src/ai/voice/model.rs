//! Dictation's on-device speech model: NVIDIA's Nemotron 3.5 ASR (the model VS Code's dictation
//! uses), run by sherpa-onnx's command-line recognizer. Both are downloaded on first use, verified
//! against pinned SHA-256s, and unpacked into Quayside's own folder. Audio is transcribed on this
//! computer and never leaves it.

use crate::telemetry::TimedSend;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::engine::error::{EngineError, EngineResult};

/// The sherpa-onnx release the runner comes from.
const SHERPA_VERSION: &str = "2.0.4";
/// The model archive in sherpa-onnx's `asr-models` release: multilingual, streaming, int8.
const MODEL: (&str, &str, u64) =
    ("sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11", "c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a", 475_271_763);
/// The name the AI page shows.
pub const MODEL_NAME: &str = "Nemotron 3.5 ASR";

/// Each platform's runner archive (`sherpa-onnx-v<version>-<name>.tar.bz2`), its SHA-256 and size.
const RUNNERS: &[(&str, &str, &str, u64)] = &[
    ("windows-x86_64", "win-x64-shared-MT-Release-no-tts", "156c0bc9d11c2e487988af145b1884e52b407930e4fbe5f0ff16fb65c7a639a8", 32_427_158),
    ("windows-aarch64", "win-arm64-shared-MT-Release-no-tts", "ccf41308d53f7ffea7b17a8c41d8e0022b81be7500f80ed53b5bc01659414912", 30_531_720),
    ("macos-aarch64", "osx-arm64-shared-no-tts", "3cc8adbcccd438e6246c830ad27dff1bae7606fe83353a0af513b4c920dda824", 30_081_908),
    ("macos-x86_64", "osx-universal2-shared-no-tts", "45b7e718e7cc33421b1f19351578b8fbe74badc7672e58eb1f61314254c93a0d", 63_946_322),
    ("linux-x86_64", "linux-x64-shared-no-tts", "cfcec5d93bf52bd3d4653fe766a6cf6018ca2986563a4245617b9353c1eb1327", 41_877_951),
    ("linux-aarch64", "linux-aarch64-shared-cpu", "e17a7c8a8871863f7d6ea5521d33b1ac9700dbf5ee131772834fbe17a1eced4e", 43_867_763),
];

const RUNNER: &str = if cfg!(windows) { "sherpa-onnx.exe" } else { "sherpa-onnx" };
const MODEL_FILES: &[&str] = &["tokens.txt", "encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx"];
/// Written last, so a folder without it is an interrupted install.
const MARKER: &str = ".quayside-voice";
const MAX_UNPACKED: u64 = 2 << 30;
/// Sizes in progress lines are decimal megabytes, as the AI page shows them (`formatBytes`).
const MB: u64 = 1_000_000;
/// The longest a transcription may take; the model reads several times faster than real time.
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(90);

fn runner_package() -> Option<(&'static str, &'static str, u64)> {
    if cfg!(target_env = "musl") {
        return None;
    }
    let key = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    RUNNERS.iter().find(|r| r.0 == key).map(|r| (r.1, r.2, r.3))
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub installed: bool,
    pub supported: bool,
    pub name: &'static str,
    /// What runs it, for the AI page.
    pub runtime: String,
    /// The runner and model together, in bytes.
    pub download_bytes: Option<u64>,
    /// What the installed copy takes on disk, in bytes.
    pub disk_bytes: Option<u64>,
    /// Where the installed copy is.
    pub folder: Option<String>,
}

fn own_dir(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "ai").join("voice").join(format!("{}-{SHERPA_VERSION}", MODEL.0))
}

fn installed(dir: &Path) -> bool {
    dir.join(MARKER).is_file() && dir.join("bin").join(RUNNER).is_file() && MODEL_FILES.iter().all(|f| dir.join("model").join(f).is_file())
}

/// The bytes the files under `dir` take, without following links.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

pub fn status(data_dir: &Path) -> ModelStatus {
    let runner = runner_package();
    let dir = own_dir(data_dir);
    let installed = installed(&dir);
    ModelStatus {
        installed,
        supported: runner.is_some(),
        name: MODEL_NAME,
        runtime: format!("sherpa-onnx {SHERPA_VERSION}"),
        download_bytes: runner.map(|r| r.2 + MODEL.2),
        disk_bytes: installed.then(|| dir_size(&dir)),
        folder: installed.then(|| dir.to_string_lossy().into_owned()),
    }
}

/// Where a file from the runner archive goes: the recognizer and the libraries it loads, nothing else.
fn runner_path(entry: &str) -> Option<PathBuf> {
    let (_, relative) = entry.split_once('/')?;
    let parts: Vec<&str> = relative.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|p| p.is_empty() || *p == ".." || *p == "." || p.contains(':') || p.contains('\\')) {
        return None;
    }
    let (dir, file) = (parts[0], parts[1]);
    let library = file.ends_with(".dll") || file.ends_with(".dylib") || file.contains(".so");
    let keep = (dir == "bin" && (file == RUNNER || library)) || (dir == "lib" && library);
    keep.then(|| [dir, file].iter().collect())
}

/// Where a file from the model archive goes: only the four files the recognizer reads.
fn model_path(entry: &str) -> Option<PathBuf> {
    let (top, file) = entry.split_once('/')?;
    (top == MODEL.0 && MODEL_FILES.contains(&file)).then(|| Path::new("model").join(file))
}

fn io_err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

fn net(e: &dyn std::fmt::Display) -> EngineError {
    EngineError::Command { message: "Couldn't download the speech model.".into(), detail: Some(e.to_string()) }
}

/// "Downloaded 120 of 485 MB": a line people read in Activity and the AI page reads for its bar (`voiceProgress` in `lib/dictation.ts`).
fn progress_line(done: u64, of: u64) -> String {
    format!("Downloaded {} of {} MB", done / MB, of / MB)
}

/// Downloads `url` to `dest`, checking its size and SHA-256 as it goes. Progress counts from `done`
/// toward `of`, the bytes of every download in this install, so the AI page can show one bar.
#[allow(clippy::too_many_arguments)]
async fn download(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected: &str,
    size: u64,
    (done, of): (u64, u64),
    token: &CancellationToken,
    log: &mut (dyn FnMut(String) + Send),
) -> EngineResult<()> {
    let limit = size + (size >> 4);
    let fetch = async {
        let mut response = client.get(url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
        let total = response.content_length().unwrap_or(size);
        if total > limit {
            return Err(net(&"The download is far larger than expected."));
        }
        let mut file = fs::File::create(dest).map_err(io_err)?;
        let mut hasher = Sha256::new();
        let (mut received, mut last_step) = (0u64, 0u64);
        while let Some(chunk) = response.chunk().await.map_err(|e| net(&e))? {
            received += chunk.len() as u64;
            if received > limit {
                return Err(net(&"The download is far larger than expected."));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).map_err(io_err)?;
            // Every 2% of the whole install: enough for a smooth bar, few enough lines for Activity.
            let so_far = (done + received.min(total)).min(of);
            let step = so_far * 50 / of.max(1);
            if step > last_step && so_far < of {
                last_step = step;
                log(progress_line(so_far, of));
            }
        }
        file.sync_all().map_err(io_err)?;
        Ok::<_, EngineError>(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>())
    };
    let actual = tokio::select! {
        result = fetch => result,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    match actual {
        Ok(hash) if hash == expected => Ok(()),
        Ok(hash) => {
            let _ = fs::remove_file(dest);
            Err(EngineError::Command {
                message: "The download didn't match its published checksum, so Quayside discarded it.".into(),
                detail: Some(format!("expected {expected}, got {hash}")),
            })
        }
        Err(e) => {
            let _ = fs::remove_file(dest);
            Err(e)
        }
    }
}

/// Unpacks the files `place` keeps from a .tar.bz2 into `dest`. Returns how many it wrote.
fn unpack(archive: &Path, dest: &Path, place: fn(&str) -> Option<PathBuf>, cancel: &CancellationToken) -> EngineResult<usize> {
    let file = fs::File::open(archive).map_err(io_err)?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(std::io::BufReader::new(file)));
    let (mut written, mut count) = (0u64, 0usize);
    for entry in tar.entries().map_err(io_err)? {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        let mut entry = entry.map_err(io_err)?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(io_err)?.to_string_lossy().replace('\\', "/");
        let Some(relative) = place(path.trim_start_matches("./")) else { continue };
        written += entry.size();
        if written > MAX_UNPACKED {
            return Err(EngineError::Command { message: "The speech model unpacks to more than Quayside allows.".into(), detail: None });
        }
        let target = dest.join(&relative);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(io_err)?;
        }
        let mut out = fs::File::create(&target).map_err(io_err)?;
        std::io::copy(&mut (&mut entry).take(MAX_UNPACKED), &mut out).map_err(io_err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if relative.starts_with("bin") {
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).map_err(io_err)?;
            }
        }
        count += 1;
    }
    Ok(count)
}

/// Downloads, verifies and unpacks the runner and the model. Progress goes to `log`.
pub async fn install(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let Some((runner, runner_hash, runner_size)) = runner_package() else {
        return Err(EngineError::Unsupported("The on-device speech model isn't available for this system.".into()));
    };
    let dest = own_dir(data_dir);
    if installed(&dest) {
        log("The speech model is already installed".into());
        return Ok(());
    }
    let parent = dest.parent().map(Path::to_path_buf).unwrap_or_else(|| data_dir.to_path_buf());
    fs::create_dir_all(&parent).map_err(io_err)?;
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent(concat!("Quayside/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(io_err)?;

    let runner_file = parent.join(format!("sherpa-onnx-v{SHERPA_VERSION}-{runner}.tar.bz2.download"));
    let model_file = parent.join(format!("{}.tar.bz2.download", MODEL.0));
    let whole = (0, runner_size + MODEL.2);
    log(format!("Downloading the speech recognizer ({} MB)…", runner_size / MB));
    let url = format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/v{SHERPA_VERSION}/sherpa-onnx-v{SHERPA_VERSION}-{runner}.tar.bz2");
    download(&client, &url, &runner_file, runner_hash, runner_size, whole, token, log).await?;
    log(format!("Downloading {MODEL_NAME} ({} MB)…", MODEL.2 / MB));
    let url = format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{}.tar.bz2", MODEL.0);
    if let Err(e) = download(&client, &url, &model_file, MODEL.1, MODEL.2, (runner_size, whole.1), token, log).await {
        let _ = fs::remove_file(&runner_file);
        return Err(e);
    }
    log("Checksums verified. Unpacking…".into());

    let staging = parent.join(format!("{}.partial", MODEL.0));
    let (files, staged, cancel) = ((runner_file.clone(), model_file.clone()), staging.clone(), token.clone());
    let unpacked = tokio::task::spawn_blocking(move || {
        let _ = fs::remove_dir_all(&staged);
        fs::create_dir_all(&staged).map_err(io_err)?;
        let runners = unpack(&files.0, &staged, runner_path, &cancel)?;
        let models = unpack(&files.1, &staged, model_path, &cancel)?;
        if runners == 0 || models != MODEL_FILES.len() {
            return Err(EngineError::Command { message: "The speech model download was missing files.".into(), detail: None });
        }
        Ok(())
    })
    .await
    .map_err(io_err)
    .and_then(|r| r);
    let _ = fs::remove_file(&runner_file);
    let _ = fs::remove_file(&model_file);
    if let Err(e) = unpacked {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&staging, &dest).map_err(io_err)?;
    fs::write(dest.join(MARKER), format!("{}\n{SHERPA_VERSION}\n", MODEL.0)).map_err(io_err)?;
    log(format!("{MODEL_NAME} is ready"));
    Ok(())
}

/// Removes the speech model and its runner.
pub fn remove(data_dir: &Path) -> EngineResult<()> {
    let dir = crate::places::under(data_dir, "ai").join("voice");
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|e| EngineError::Io(format!("Quayside couldn't remove the speech model: {e}. Close anything using it and try again.")))?;
    }
    Ok(())
}

/// A 16 kHz mono WAV holding `pcm` (16-bit little-endian samples).
pub fn wav(pcm: &[u8]) -> Vec<u8> {
    const RATE: u32 = 16_000;
    let len = pcm.len() & !1;
    let size = len as u32;
    let mut out = Vec::with_capacity(44 + len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&pcm[..len]);
    out
}

/// The recognizer prints one JSON line per file; its `text` is the transcript.
fn transcript(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?.get("text")?.as_str().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")))
}

/// Transcribes 16 kHz mono 16-bit PCM on this computer.
pub async fn transcribe(data_dir: &Path, pcm: &[u8], token: &CancellationToken) -> EngineResult<String> {
    let dir = own_dir(data_dir);
    if !installed(&dir) {
        return Err(EngineError::InvalidInput("Download the speech model on the AI page first.".into()));
    }
    let scratch = dir.join(format!("dictation-{}.wav", std::process::id()));
    fs::write(&scratch, wav(pcm)).map_err(io_err)?;
    let model = dir.join("model");
    let arg = |name: &str, file: &str| format!("--{name}={}", model.join(file).display());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
    let args = vec![
        arg("tokens", "tokens.txt"),
        arg("encoder", "encoder.int8.onnx"),
        arg("decoder", "decoder.int8.onnx"),
        arg("joiner", "joiner.int8.onnx"),
        format!("--num-threads={threads}"),
        scratch.display().to_string(),
    ];
    let mut cmd = crate::engine::cli::command(&dir.join("bin").join(RUNNER), &args);
    cmd.env(if cfg!(target_os = "macos") { "DYLD_LIBRARY_PATH" } else { "LD_LIBRARY_PATH" }, dir.join("lib"));
    let run = async {
        let child =
            cmd.spawn().map_err(|e| EngineError::Command { message: "Quayside couldn't start the speech recognizer.".into(), detail: Some(e.to_string()) })?;
        child.wait_with_output().await.map_err(io_err)
    };
    let result = tokio::select! {
        r = tokio::time::timeout(TRANSCRIBE_TIMEOUT, run) => r.map_err(|_| EngineError::Command { message: "The speech recognizer took too long.".into(), detail: None }).and_then(|r| r),
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    let _ = fs::remove_file(&scratch);
    let output = result?;
    let (stdout, stderr) = (String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    recognized(output.status.success(), output.status.code(), &stdout, &stderr)
}

/// The transcript from a finished recognizer. One that failed isn't trusted, even if it printed
/// some text first.
fn recognized(success: bool, code: Option<i32>, stdout: &str, stderr: &str) -> EngineResult<String> {
    let tail = || stderr.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    if !success {
        let code = code.map_or_else(|| "it was stopped".to_string(), |c| format!("exit code {c}"));
        return Err(EngineError::Command { message: format!("The speech recognizer failed ({code})."), detail: Some(tail()).filter(|t| !t.is_empty()) });
    }
    transcript(stdout)
        .or_else(|| transcript(stderr))
        .ok_or_else(|| EngineError::Command { message: "The speech recognizer didn't return any text.".into(), detail: Some(tail()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_installed_copy_with_its_size_and_folder() {
        let data = std::env::temp_dir().join(format!("quayside-voice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let missing = status(&data);
        assert!(!missing.installed);
        assert_eq!((missing.disk_bytes, missing.folder), (None, None));

        let dir = own_dir(&data);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("model")).unwrap();
        fs::write(dir.join("bin").join(RUNNER), vec![0u8; 1000]).unwrap();
        for f in MODEL_FILES {
            fs::write(dir.join("model").join(f), vec![0u8; 250]).unwrap();
        }
        // Without the marker it's an interrupted install, not a model.
        assert!(!status(&data).installed);
        fs::write(dir.join(MARKER), "").unwrap();
        let found = status(&data);
        assert!(found.installed);
        assert_eq!(found.disk_bytes, Some(2000));
        assert_eq!(found.folder.as_deref(), Some(dir.to_string_lossy().as_ref()));

        remove(&data).unwrap();
        assert!(!status(&data).installed);
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn keeps_only_the_recognizer_and_its_libraries() {
        let top = "sherpa-onnx-v2.0.4-x";
        assert_eq!(runner_path(&format!("{top}/bin/{RUNNER}")), Some(Path::new("bin").join(RUNNER)));
        assert_eq!(runner_path(&format!("{top}/bin/onnxruntime.dll")), Some(Path::new("bin").join("onnxruntime.dll")));
        assert_eq!(runner_path(&format!("{top}/lib/libonnxruntime.so.1.24.4")), Some(Path::new("lib").join("libonnxruntime.so.1.24.4")));
        assert_eq!(runner_path(&format!("{top}/lib/libsherpa-onnx-c-api.dylib")), Some(Path::new("lib").join("libsherpa-onnx-c-api.dylib")));
        for skipped in ["bin/sherpa-onnx-offline", "lib/onnxruntime.lib", "include/sherpa-onnx/c-api.h", "lib/pkgconfig/x.pc"] {
            assert_eq!(runner_path(&format!("{top}/{skipped}")), None, "{skipped}");
        }
    }

    #[test]
    fn archive_paths_cant_escape_the_voice_folder() {
        for hostile in ["x/../bin/a.dll", "x/bin/../../a.dll", "x/bin/C:a.dll", "x//a.dll", "x/bin\\..\\a.dll"] {
            assert_eq!(runner_path(hostile), None, "{hostile}");
        }
        assert_eq!(model_path(&format!("{}/tokens.txt", MODEL.0)), Some(Path::new("model").join("tokens.txt")));
        assert_eq!(model_path(&format!("{}/test_wavs/fr.wav", MODEL.0)), None);
        assert_eq!(model_path("other/tokens.txt"), None);
    }

    #[test]
    fn writes_a_wav_the_recognizer_reads() {
        let out = wav(&[1, 0, 2, 0, 3]);
        assert_eq!(&out[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(out[40..44].try_into().unwrap()), 4, "an odd trailing byte is dropped");
        assert_eq!(out.len(), 48);
    }

    #[test]
    fn reads_the_transcript_line() {
        let output = "path/fr.wav\nNumber of threads: 4\nNe vous demandez pas\n{ \"text\": \"Ne vous  demandez pas\", \"tokens\": [] }\n";
        assert_eq!(transcript(output).as_deref(), Some("Ne vous demandez pas"));
        assert_eq!(transcript("Recognizer created\n"), None);
    }

    #[test]
    fn a_recognizer_that_failed_isnt_trusted_for_its_text() {
        let partial = "{ \"text\": \"start the\", \"tokens\": [] }\n";
        assert_eq!(recognized(true, Some(0), partial, "").unwrap(), "start the");
        let e = recognized(false, Some(-1073741819), partial, "Loading model\nonnxruntime: access violation").unwrap_err();
        assert_eq!(e.to_string(), "The speech recognizer failed (exit code -1073741819).");
        assert!(matches!(&e, EngineError::Command { detail: Some(d), .. } if d.contains("access violation")));
        assert!(recognized(false, None, "", "").unwrap_err().to_string().contains("it was stopped"));
    }
}
