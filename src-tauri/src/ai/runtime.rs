//! The Copilot runtime that every AI request goes through, downloaded on first use rather than
//! bundled: the SDK's bundled build adds about 170 MB to Quayside, while most people never turn AI
//! on. The download is the exact package the SDK was built against, from GitHub's Copilot CLI
//! release, verified against the SHA-256 the SDK pins, then unpacked into Quayside's own folder the
//! same way the SDK's build script unpacks it.

use crate::telemetry::TimedSend;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::engine::error::{EngineError, EngineResult};

/// The `copilot-sdk` crate version these pins belong to (checked against Cargo.lock in tests).
pub const SDK_VERSION: &str = "2.0.15";
/// The runtime that SDK speaks to: its `cli-version-in-process.txt`.
pub const RUNTIME_VERSION: &str = "1.0.128";

/// Each platform's package, `github-copilot-<version>-<platform>.tgz`: its npm platform name,
/// SHA-256 (from the SDK crate's `cli-version-in-process.txt`) and size, for the Settings note.
const PACKAGES: &[(&str, &str, u64)] = &[
    ("win32-x64", "945145e30e011ffb5d1432485bae7cf49ad72d6d91b5b944653d11bf46bfdda0", 117_697_389),
    ("win32-arm64", "7aae64f6a29fcfedadee7cfc610e8b843ec8203bb8d4736f074c8efc27f7650a", 124_783_057),
    ("darwin-arm64", "d6f5e1a1ea1ffc37f6096a04180317b961f8fcfd9c2692d6f4d5dd7b0ce490ca", 129_394_804),
    ("darwin-x64", "b814471377992249ce1a4db7374943d3603f343ef4a02dabffc3bf335ac61faa", 134_690_462),
    ("linuxmusl-x64", "60dc9b2eccbfdfc0bf8dc533c1e6191511e04746f715a82b7bdd8b6ca6cba607", 139_752_754),
    ("linuxmusl-arm64", "004f208f04897ee7e193b6e85580537900560608b00f6d89d486ab4826ade8f0", 125_411_398),
    ("linux-x64", "8d7d5fbdf31a980934db9565c66f781eb057ab4b8aabfad62f828f5d3caa0d5b", 139_659_811),
    ("linux-arm64", "7995a7eeb1ec15796c6612be2dd46ec74b992021456a8b37b8a7527a0c185196", 134_050_184),
];

/// This build's npm platform name.
fn platform() -> Option<&'static str> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    Some(match (os, arch) {
        ("windows", "x86_64") => "win32-x64",
        ("windows", "aarch64") => "win32-arm64",
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "x86_64") if cfg!(target_env = "musl") => "linuxmusl-x64",
        ("linux", "aarch64") if cfg!(target_env = "musl") => "linuxmusl-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => return None,
    })
}

/// The npm platform name, SHA-256 and size of this build's package.
fn package() -> Option<(&'static str, &'static str, u64)> {
    let platform = platform()?;
    PACKAGES.iter().find(|p| p.0 == platform).copied()
}

const WRAPPER: &str = if cfg!(windows) { "copilot-runtime.exe" } else { "copilot-runtime" };
/// Written last, so a folder without it is an interrupted install.
const MARKER: &str = ".quayside-runtime";
/// The package is about 120 MB; anything far past that isn't it.
const MAX_DOWNLOAD: u64 = 400 << 20;
const MAX_UNPACKED: u64 = 1 << 30;

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub installed: bool,
    pub version: &'static str,
    pub sdk_version: &'static str,
    /// Where the runtime was found: Quayside's own copy, or the SDK's build cache on a dev machine.
    pub source: Option<&'static str>,
    /// Download size in bytes, when this platform has a package.
    pub download_bytes: Option<u64>,
    pub supported: bool,
}

fn own_dir(data_dir: &Path) -> PathBuf {
    crate::places::under(data_dir, "ai").join("runtime").join(RUNTIME_VERSION)
}

/// The SDK's own build-machine cache, which a development build of Quayside already populated.
fn sdk_cache_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    }?;
    Some(base.join("copilot-sdk").join("runtime").join(RUNTIME_VERSION))
}

/// The runtime wrapper to start, when one is installed.
pub fn locate(data_dir: &Path) -> Option<(PathBuf, &'static str)> {
    let own = own_dir(data_dir);
    if own.join(MARKER).is_file() && own.join(WRAPPER).is_file() {
        return Some((own.join(WRAPPER), "quayside"));
    }
    sdk_cache_dir().map(|d| d.join(WRAPPER)).filter(|p| p.is_file()).map(|p| (p, "sdk"))
}

pub fn status(data_dir: &Path) -> RuntimeStatus {
    let found = locate(data_dir);
    let package = package();
    RuntimeStatus { installed: found.is_some(), version: RUNTIME_VERSION, sdk_version: SDK_VERSION, source: found.map(|(_, s)| s), download_bytes: package.map(|p| p.2), supported: package.is_some() }
}

/// Where a file in the npm package lands in the runtime folder, or `None` when the runtime doesn't
/// need it. Mirrors the SDK build script's `hostless_runtime_path`: the CLI's own app, voice and
/// web pieces stay out, and this platform's prebuilt binaries move to the top.
pub fn runtime_path(entry: &str, platform: &str) -> Option<PathBuf> {
    let relative = entry.strip_prefix("package/")?;
    let parts: Vec<&str> = relative.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == ".." || *p == "." || p.contains(':') || p.contains('\\')) {
        return None;
    }
    let top = *parts.first()?;
    let file = *parts.last()?;
    const EXCLUDED: &[&str] = &[
        "app.js",
        "assets",
        "changelog.json",
        "cli-main.js",
        "foundry-local-sdk",
        "index.js",
        "LICENSE.md",
        "napi-oop-runtime",
        "npm-loader.js",
        "package.json",
        "pvrecorder",
        "queries",
        "README.md",
        "sea-loader.js",
        "webview",
    ];
    let voice = |p: &str| p == "copilot-voice" || p.starts_with("copilot-voice.") || p.starts_with("copilot-voice-assets.");
    if EXCLUDED.contains(&top)
        || (top.starts_with("tree-sitter") && top.ends_with(".wasm"))
        || (top.starts_with("voice-") && top.ends_with(".js"))
        || file == "cli-native.node"
        || parts.contains(&"mediaremote-adapter")
        || parts.iter().any(|p| voice(p))
        || file.starts_with("copilot-runtime-bin")
    {
        return None;
    }
    let kept = if top == "prebuilds" {
        if parts.get(1) != Some(&platform) || parts.len() < 3 {
            return None;
        }
        &parts[2..]
    } else {
        &parts[..]
    };
    // The full CLI binary isn't part of the runtime.
    if matches!(kept, ["copilot" | "copilot.exe"]) {
        return None;
    }
    Some(kept.iter().collect())
}

fn io_err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

/// Downloads, verifies and unpacks the runtime. Progress goes to `log` as short sentences.
pub async fn install(data_dir: &Path, token: &CancellationToken, log: &mut (dyn FnMut(String) + Send)) -> EngineResult<()> {
    let Some((platform, expected, size)) = package() else {
        return Err(EngineError::Unsupported("The Copilot runtime isn't available for this system.".into()));
    };
    let dest = own_dir(data_dir);
    if locate(data_dir).is_some_and(|(_, source)| source == "quayside") {
        log("The runtime is already installed".into());
        return Ok(());
    }
    let parent = dest.parent().map(Path::to_path_buf).unwrap_or_else(|| data_dir.to_path_buf());
    fs::create_dir_all(&parent).map_err(io_err)?;
    let download = parent.join(format!("github-copilot-{RUNTIME_VERSION}-{platform}.tgz.download"));
    let url = format!("https://github.com/github/copilot-cli/releases/download/v{RUNTIME_VERSION}/github-copilot-{RUNTIME_VERSION}-{platform}.tgz");
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't download the Copilot runtime.".into(), detail: Some(e.to_string()) };

    log(format!("Downloading the Copilot runtime {RUNTIME_VERSION} ({} MB)…", size >> 20));
    let client = crate::http::client(crate::http::Purpose::Download(None)).map_err(io_err)?;
    let fetch = async {
        let mut response = client.get(&url).send_timed().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
        let total = response.content_length().unwrap_or(size);
        if total > MAX_DOWNLOAD {
            return Err(net(&"The download is far larger than expected."));
        }
        let mut file = fs::File::create(&download).map_err(io_err)?;
        let mut hasher = Sha256::new();
        let (mut received, mut last_tenth) = (0u64, 0u64);
        while let Some(chunk) = response.chunk().await.map_err(|e| net(&e))? {
            received += chunk.len() as u64;
            if received > MAX_DOWNLOAD {
                return Err(net(&"The download is far larger than expected."));
            }
            hasher.update(&chunk);
            file.write_all(&chunk).map_err(io_err)?;
            let tenth = received * 10 / total.max(1);
            if tenth > last_tenth && tenth < 10 {
                last_tenth = tenth;
                log(format!("Downloaded {} of {} MB", received >> 20, total >> 20));
            }
        }
        file.sync_all().map_err(io_err)?;
        Ok::<_, EngineError>(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>())
    };
    let actual = tokio::select! {
        result = fetch => result,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    let actual = match actual {
        Ok(hash) => hash,
        Err(e) => {
            let _ = fs::remove_file(&download);
            return Err(e);
        }
    };
    if actual != expected {
        let _ = fs::remove_file(&download);
        return Err(EngineError::Command {
            message: "The runtime download didn't match its published checksum, so Quayside discarded it.".into(),
            detail: Some(format!("expected {expected}, got {actual}")),
        });
    }
    log("Checksum verified. Unpacking…".into());

    let staging = parent.join(format!("{RUNTIME_VERSION}.partial"));
    let (archive, staged, platform) = (download.clone(), staging.clone(), platform.to_string());
    let cancel = token.clone();
    let unpacked = tokio::task::spawn_blocking(move || unpack(&archive, &staged, &platform, &cancel)).await.map_err(io_err).and_then(|r| r);
    let _ = fs::remove_file(&download);
    if let Err(e) = unpacked {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    let _ = fs::remove_dir_all(&dest);
    fs::rename(&staging, &dest).map_err(io_err)?;
    fs::write(dest.join(MARKER), format!("{RUNTIME_VERSION}\n{expected}\n")).map_err(io_err)?;
    // What `programs` checks each file in it against when another account could have changed them.
    let recorded = dest.clone();
    if let Err(e) = tokio::task::spawn_blocking(move || crate::programs::record_dir(&recorded)).await.map_err(io_err).and_then(|r| r.map_err(io_err)) {
        crate::telemetry::warn("ai.runtime", dest.display(), &format!("Couldn't record the runtime's files: {e}"));
    }
    log(format!("The Copilot runtime {RUNTIME_VERSION} is ready"));
    Ok(())
}

fn unpack(archive: &Path, dest: &Path, platform: &str, cancel: &CancellationToken) -> EngineResult<()> {
    let _ = fs::remove_dir_all(dest);
    fs::create_dir_all(dest).map_err(io_err)?;
    let file = fs::File::open(archive).map_err(io_err)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(file)));
    let (mut written, mut wrapper) = (0u64, false);
    for entry in tar.entries().map_err(io_err)? {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled);
        }
        let mut entry = entry.map_err(io_err)?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(io_err)?.to_string_lossy().replace('\\', "/");
        let Some(relative) = runtime_path(&path, platform) else { continue };
        written += entry.size();
        if written > MAX_UNPACKED {
            return Err(EngineError::Command { message: "The runtime package unpacks to more than Quayside allows.".into(), detail: None });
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
            if entry.header().mode().unwrap_or(0o644) & 0o111 != 0 {
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).map_err(io_err)?;
            }
        }
        wrapper |= relative == Path::new(WRAPPER);
    }
    if !wrapper {
        return Err(EngineError::Command { message: format!("The runtime package didn't contain {WRAPPER}."), detail: None });
    }
    Ok(())
}

/// Removes Quayside's copy of the runtime (never the SDK's build cache).
pub fn remove(data_dir: &Path) -> EngineResult<()> {
    let dir = crate::places::under(data_dir, "ai").join("runtime");
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| EngineError::Io(format!("Quayside couldn't remove the runtime: {e}. Close anything using it and try again.")))?;
    }
    Ok(())
}

/// Suffix of an old runtime folder on its way out.
const REMOVING: &str = ".removing";

/// Whether `name` in the runtime folder belongs to this build: its runtime, an install of it in
/// progress, or its download.
fn is_current(name: &str) -> bool {
    name == RUNTIME_VERSION || name == format!("{RUNTIME_VERSION}.partial") || name.starts_with(&format!("github-copilot-{RUNTIME_VERSION}-"))
}

/// Whether `name` is a runtime (or an interrupted install or download of one) an earlier Quayside
/// left behind. Anything else in the folder isn't Quayside's to remove.
fn is_old(name: &str) -> bool {
    if is_current(name) {
        return false;
    }
    if name.starts_with("github-copilot-") && name.ends_with(".tgz.download") {
        return true;
    }
    let version = name.strip_suffix(".partial").or_else(|| name.strip_suffix(REMOVING)).unwrap_or(name);
    version.starts_with(|c: char| c.is_ascii_digit()) && version.contains('.') && version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// Once this build's runtime is installed and verified, removes the runtimes earlier versions of
/// Quayside downloaded, with their leftover downloads. Each folder is renamed before it's deleted,
/// so one still in use (Windows won't rename a folder whose program is running) is left whole for
/// next time rather than half removed. Returns what was removed.
pub fn prune_old(data_dir: &Path) -> Vec<String> {
    let own = own_dir(data_dir);
    if !(own.join(MARKER).is_file() && own.join(WRAPPER).is_file()) {
        return Vec::new();
    }
    let Some(root) = own.parent() else { return Vec::new() };
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !is_old(&name) {
            continue;
        }
        let path = entry.path();
        let gone = if path.is_dir() {
            let doomed = if name.ends_with(REMOVING) { path.clone() } else { root.join(format!("{name}{REMOVING}")) };
            (doomed == path || fs::rename(&path, &doomed).is_ok()) && fs::remove_dir_all(&doomed).is_ok()
        } else {
            fs::remove_file(&path).is_ok()
        };
        if gone {
            removed.push(name);
        }
    }
    removed.sort();
    removed
}

#[cfg(test)]
pub(super) fn fake_install(data_dir: &Path, version: &str) -> PathBuf {
    let dir = crate::places::under(data_dir, "ai").join("runtime").join(version);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(WRAPPER), b"x").unwrap();
    fs::write(dir.join(MARKER), format!("{version}\n")).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_the_runtime_but_not_the_cli_around_it() {
        let p = "win32-x64";
        assert_eq!(runtime_path("package/prebuilds/win32-x64/runtime.node", p), Some(PathBuf::from("runtime.node")));
        assert_eq!(runtime_path("package/prebuilds/win32-x64/copilot-runtime.exe", p), Some(PathBuf::from("copilot-runtime.exe")));
        assert_eq!(runtime_path("package/builtin/skills/a.md", p), Some(["builtin", "skills", "a.md"].iter().collect()));
        assert_eq!(runtime_path("package/prebuilds/linux-x64/runtime.node", p), None, "other platforms' binaries stay out");
        assert_eq!(runtime_path("package/prebuilds/win32-x64/copilot.exe", p), None);
        for skipped in ["package/app.js", "package/webview/index.html", "package/tree-sitter-bash.wasm", "package/voice-x.js", "package/x/copilot-voice.exe", "package/README.md"] {
            assert_eq!(runtime_path(skipped, p), None, "{skipped}");
        }
    }

    #[test]
    fn archive_paths_cant_escape_the_runtime_folder() {
        for hostile in ["package/../evil.dll", "package//x", "package/a/./b", "package/C:/x", "other/runtime.node", "package/a\\..\\b"] {
            assert_eq!(runtime_path(hostile, "win32-x64"), None, "{hostile}");
        }
    }

    #[test]
    fn pins_follow_the_sdk_crate_in_cargo_lock() {
        let lock = include_str!("../../Cargo.lock");
        let at = lock.find("name = \"copilot-sdk\"").expect("copilot-sdk in Cargo.lock");
        let version = lock[at..].lines().nth(1).and_then(|l| l.strip_prefix("version = \"")).map(|v| v.trim_end_matches('"'));
        assert_eq!(version, Some(SDK_VERSION), "copilot-sdk changed: update RUNTIME_VERSION and the package hashes from its cli-version-in-process.txt");
        assert!(package().is_some(), "this platform has a pinned runtime package");
        let manifest = include_str!("../../Cargo.toml");
        assert!(manifest.contains(&format!("copilot-sdk = {{ version = \"={SDK_VERSION}\"")) || manifest.contains(&format!("copilot-sdk = \"={SDK_VERSION}\"")), "Cargo.toml pins copilot-sdk to exactly {SDK_VERSION}");
    }

    /// The SDK crate's own record of the runtime it speaks to, from Cargo's download of it.
    fn sdk_snapshot() -> Option<String> {
        let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".cargo")))?;
        let registries = fs::read_dir(home.join("registry").join("src")).ok()?;
        registries.flatten().find_map(|r| fs::read_to_string(r.path().join(format!("copilot-sdk-{SDK_VERSION}")).join("cli-version-in-process.txt")).ok())
    }

    #[test]
    fn pins_match_the_runtime_the_sdk_was_built_against() {
        let Some(snapshot) = sdk_snapshot() else {
            eprintln!("skipped: copilot-sdk {SDK_VERSION}'s source isn't in this machine's Cargo registry");
            return;
        };
        let pairs: Vec<(&str, &str)> = snapshot.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.trim().split_once('=')).collect();
        assert_eq!(pairs.iter().find(|(k, _)| *k == "version").map(|(_, v)| *v), Some(RUNTIME_VERSION), "RUNTIME_VERSION is the SDK's cli-version-in-process.txt version");
        let pinned: Vec<(&str, &str)> = pairs.iter().filter_map(|(k, v)| k.strip_prefix("copilot-").map(|p| (p, *v))).collect();
        assert_eq!(pinned.len(), PACKAGES.len(), "a package for every platform the SDK lists: {pinned:?}");
        for (platform, hash) in pinned {
            assert_eq!(PACKAGES.iter().find(|p| p.0 == platform).map(|p| p.1), Some(hash), "the {platform} hash");
        }
    }

    #[test]
    fn old_runtimes_go_once_the_new_one_is_verified() {
        let dir = std::env::temp_dir().join(format!("quayside-ai-runtime-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let own = own_dir(&dir);
        let root = own.parent().unwrap().to_path_buf();
        for old in ["1.0.100", "1.0.99.partial", "1.0.98.removing"] {
            fs::create_dir_all(root.join(old)).unwrap();
            fs::write(root.join(old).join(WRAPPER), b"x").unwrap();
        }
        fs::write(root.join("github-copilot-1.0.100-win32-x64.tgz.download"), b"x").unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(WRAPPER), b"x").unwrap();
        fs::create_dir_all(root.join(format!("{RUNTIME_VERSION}.partial"))).unwrap();
        fs::write(root.join(format!("github-copilot-{RUNTIME_VERSION}-win32-x64.tgz.download")), b"x").unwrap();

        assert!(prune_old(&dir).is_empty(), "nothing goes until the new runtime is verified");
        assert!(root.join("1.0.100").join(WRAPPER).is_file());

        fs::write(own.join(MARKER), b"v").unwrap();
        assert_eq!(prune_old(&dir), ["1.0.100", "1.0.98.removing", "1.0.99.partial", "github-copilot-1.0.100-win32-x64.tgz.download"]);
        let mut left: Vec<String> = fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        let mut kept = vec![RUNTIME_VERSION.to_string(), format!("{RUNTIME_VERSION}.partial"), format!("github-copilot-{RUNTIME_VERSION}-win32-x64.tgz.download"), "notes".to_string()];
        kept.sort();
        assert_eq!(left, kept, "this version's runtime, its install and download, and anything not Quayside's stay");
        assert_eq!(locate(&dir).map(|(_, s)| s), Some("quayside"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_runtime_leftovers_count_as_old() {
        for old in ["1.0.127", "1.0.127.partial", "1.0.127.removing", "1.1.0-beta.2", "github-copilot-1.0.1-linux-x64.tgz.download"] {
            assert!(is_old(old), "{old}");
        }
        for kept in [RUNTIME_VERSION, &format!("{RUNTIME_VERSION}.partial"), "notes", "latest", ".quayside-runtime", "1", "github-copilot-1.0.1-linux-x64.tgz"] {
            assert!(!is_old(kept), "{kept}");
        }
    }

    #[test]
    fn a_folder_without_the_marker_isnt_an_install() {
        let dir = std::env::temp_dir().join(format!("quayside-ai-runtime-{}", std::process::id()));
        let own = own_dir(&dir);
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(WRAPPER), b"x").unwrap();
        assert!(locate(&dir).is_none_or(|(_, s)| s == "sdk"), "an interrupted install isn't used");
        fs::write(own.join(MARKER), b"v").unwrap();
        assert_eq!(locate(&dir).map(|(_, s)| s), Some("quayside"));
        remove(&dir).unwrap();
        assert!(!own.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
