//! Engine versions: what's installed (the CLI and, where there is one, the server it talks to),
//! what's been released, and what Quayside recommends. Releases come from each engine's GitHub
//! releases and are cached for a day, so checking costs one request per engine per day.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Detection, cli,
    error::{EngineError, EngineResult},
    model::{EngineKind, EngineState},
    parse::{parse_version, version_at_least},
    strings,
};

const CACHE_FILE: &str = "engine-releases.json";
const CACHE_SECONDS: i64 = 24 * 60 * 60;
const MAX_RELEASES_JSON: u64 = 8 << 20;

/// Where each engine publishes releases, and how its tags spell a version.
pub struct Source {
    pub repo: &'static str,
    pub tag_prefix: &'static str,
    pub notes_url: &'static str,
}

pub fn source(kind: EngineKind) -> Source {
    match kind {
        EngineKind::Wslc => Source { repo: "microsoft/WSL", tag_prefix: "", notes_url: "https://github.com/microsoft/WSL/releases" },
        // Docker Engine (docker-ce) versions follow moby's `docker-v*` release tags.
        EngineKind::Docker => Source { repo: "moby/moby", tag_prefix: "docker-v", notes_url: "https://docs.docker.com/engine/release-notes/" },
        EngineKind::Podman => Source { repo: "podman-container-tools/podman", tag_prefix: "v", notes_url: "https://github.com/podman-container-tools/podman/releases" },
        EngineKind::Apple => Source { repo: "apple/container", tag_prefix: "", notes_url: "https://github.com/apple/container/releases" },
        // Docker's Windows engine is the same moby release; Quayside pins which one it installs.
        EngineKind::WindowsContainers => Source { repo: "moby/moby", tag_prefix: "docker-v", notes_url: "https://docs.docker.com/engine/release-notes/" },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub version: String,
    pub url: String,
    pub published_at: Option<String>,
    /// Installer downloads attached to the release, by file name.
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AdviceKind {
    /// A newer release in the installed major version.
    UpdateAvailable,
    /// A newer major version, which can change behavior; offered, not pushed.
    MajorAvailable,
    /// Older than Quayside supports.
    BelowMinimum,
    /// The CLI and the engine it talks to are different versions.
    ClientServerSkew,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Advice {
    pub kind: AdviceKind,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum InstallAction {
    Install,
    Update,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineVersions {
    pub kind: EngineKind,
    /// The CLI Quayside runs.
    pub client: Option<String>,
    /// The engine the CLI talks to, when that's separate (Docker's daemon, Podman's machine).
    pub server: Option<String>,
    pub minimum: &'static str,
    /// The newest stable release.
    pub latest: Option<Release>,
    /// The newest stable release in the installed major version.
    pub latest_in_major: Option<Release>,
    pub advice: Vec<Advice>,
    /// What Quayside can do here, if anything: install a missing engine or update this one.
    pub actions: Vec<InstallAction>,
    pub notes_url: &'static str,
    /// When releases were last fetched (Unix seconds), or why they couldn't be.
    pub checked_at: Option<i64>,
    pub check_error: Option<String>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn major(version: &str) -> Option<u64> {
    version.split('.').next()?.parse().ok()
}

fn newer(a: &str, b: &str) -> bool {
    version_at_least(a, b) && !version_at_least(b, a)
}

/// Stable releases from GitHub's release list, newest first.
pub fn parse_releases(json: &str, tag_prefix: &str) -> Vec<Release> {
    let items: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let mut releases: Vec<Release> = items
        .iter()
        .filter(|r| !r["prerelease"].as_bool().unwrap_or(false) && !r["draft"].as_bool().unwrap_or(false))
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = parse_version(tag.strip_prefix(tag_prefix)?)?;
            Some(Release {
                version,
                url: r["html_url"].as_str().unwrap_or_default().to_string(),
                published_at: r["published_at"].as_str().map(str::to_string),
                assets: r["assets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| Some(Asset { name: a["name"].as_str()?.to_string(), url: a["browser_download_url"].as_str()?.to_string() }))
                    .collect(),
            })
        })
        .collect();
    releases.sort_by(|a, b| if newer(&a.version, &b.version) { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater });
    releases.dedup_by(|a, b| a.version == b.version);
    releases
}

/// What to tell someone with `client` (and `server`) installed, given the releases.
pub fn advise(client: Option<&str>, server: Option<&str>, minimum: &str, releases: &[Release]) -> (Option<Release>, Option<Release>, Vec<Advice>) {
    let latest = releases.first().cloned();
    // The older of the CLI and the engine is the one to update.
    let installed = match (client, server) {
        (Some(c), Some(s)) => Some(if version_at_least(c, s) { s } else { c }),
        (c, s) => s.or(c),
    };
    let in_major = installed.and_then(major).and_then(|m| releases.iter().find(|r| major(&r.version) == Some(m)).cloned());
    let mut advice = Vec::new();
    if let Some(v) = installed {
        if !version_at_least(v, minimum) {
            advice.push(Advice { kind: AdviceKind::BelowMinimum, from: v.into(), to: minimum.into() });
        }
        if let Some(r) = in_major.as_ref().filter(|r| newer(&r.version, v)) {
            advice.push(Advice { kind: AdviceKind::UpdateAvailable, from: v.into(), to: r.version.clone() });
        }
        if let Some(r) = latest.as_ref().filter(|r| major(&r.version) > major(v)) {
            advice.push(Advice { kind: AdviceKind::MajorAvailable, from: v.into(), to: r.version.clone() });
        }
    }
    if let (Some(c), Some(s)) = (client, server)
        && c != s
    {
        advice.push(Advice { kind: AdviceKind::ClientServerSkew, from: c.into(), to: s.into() });
    }
    (latest, in_major, advice)
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    entries: Vec<CacheEntry>,
}

#[derive(Serialize, Deserialize)]
struct CacheEntry {
    repo: String,
    fetched_at: i64,
    releases: Vec<Release>,
}

fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CACHE_FILE)
}

/// Releases for `kind`, from the cache when it's fresh, otherwise from GitHub.
pub async fn releases(data_dir: &Path, kind: EngineKind, refresh: bool) -> EngineResult<(Vec<Release>, i64)> {
    let src = source(kind);
    let cache: Cache = crate::persist::load_json(&cache_path(data_dir)).unwrap_or_default();
    if !refresh && let Some(e) = cache.entries.iter().find(|e| e.repo == src.repo && now() - e.fetched_at < CACHE_SECONDS) {
        return Ok((e.releases.clone(), e.fetched_at));
    }
    let client = http()?;
    let response = client
        .get(format!("https://api.github.com/repos/{}/releases?per_page=50", src.repo))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| EngineError::Command { message: "Couldn't check for engine updates.".into(), detail: Some(e.to_string()) })?;
    let text = crate::http::text_capped(response, MAX_RELEASES_JSON)
        .await
        .map_err(|e| EngineError::Command { message: "Couldn't check for engine updates.".into(), detail: Some(e.to_string()) })?;
    let releases = parse_releases(&text, src.tag_prefix);
    let fetched_at = now();
    // Engines are checked at once; re-reading under the lock keeps the others' fresh entries.
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut cache: Cache = crate::persist::load_json(&cache_path(data_dir)).unwrap_or_default();
    cache.entries.retain(|e| e.repo != src.repo);
    cache.entries.push(CacheEntry { repo: src.repo.into(), fetched_at, releases: releases.clone() });
    let _ = crate::persist::write_json(&cache_path(data_dir), &cache);
    Ok((releases, fetched_at))
}

pub fn http() -> EngineResult<reqwest::Client> {
    crate::http::client(crate::http::Purpose::Download(Some(Duration::from_secs(600)))).map_err(|e| EngineError::Io(e.to_string()))
}

/// The installed CLI and server versions, read from each engine's structured version output.
pub async fn installed(detection: &Detection) -> (Option<String>, Option<String>) {
    let state_version = match &detection.state {
        EngineState::Ready { version } | EngineState::Stopped { version, .. } | EngineState::SetupRequired { version, .. } | EngineState::Outdated { version, .. } => {
            parse_version(version)
        }
        EngineState::Unreachable { version, .. } => version.as_deref().and_then(parse_version),
        EngineState::Missing { .. } => None,
    };
    let Some(backend) = detection.backend() else { return (None, None) };
    // Any command in a stopped WSL distro starts it, and dockerd with it.
    if matches!(detection.state, EngineState::Stopped { .. }) && backend.in_wsl() {
        return (state_version, None);
    }
    let format = match backend.kind {
        // Quayside's docker CLI would report its own version; Apple's comes from detection.
        EngineKind::Wslc | EngineKind::Apple => return (state_version, None),
        EngineKind::Docker | EngineKind::WindowsContainers => "{{json .}}",
        EngineKind::Podman => "json",
    };
    match cli::capture(&backend.exe, &backend.argv(strings(&["version", "--format", format])), Duration::from_secs(20)).await {
        Ok(out) => read_installed(backend.kind, &out.stdout, state_version),
        Err(_) => (state_version, None),
    }
}

/// The CLI and server versions in `version --format json` output.
fn read_installed(kind: EngineKind, stdout: &str, state_version: Option<String>) -> (Option<String>, Option<String>) {
    let json = stdout.lines().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).unwrap_or_default();
    let read = |p: &str| json.pointer(p).and_then(Value::as_str).and_then(parse_version);
    let client = read("/Client/Version").or(state_version);
    // Podman without a machine (Linux) runs containers itself, so it reports no server.
    let local = kind == EngineKind::Podman && json.get("Server").is_none() && json.get("Client").is_some();
    let server = read("/Server/Version").or_else(|| if local { client.clone() } else { None });
    (client, server)
}

/// What Quayside can do for this engine on this PC.
pub async fn actions(detection: &Detection) -> Vec<InstallAction> {
    if cfg!(windows) { windows_actions(detection) } else { super::packages::available(detection).await }
}

/// What Quayside can do for an engine on Windows.
pub fn windows_actions(detection: &Detection) -> Vec<InstallAction> {
    let missing = matches!(detection.state, EngineState::Missing { .. });
    match detection.kind {
        EngineKind::Wslc | EngineKind::Podman => vec![if missing { InstallAction::Install } else { InstallAction::Update }],
        // Quayside installs and updates Docker Engine inside WSL; a Docker CLI on Windows belongs to
        // whatever installed it.
        EngineKind::Docker if missing => vec![InstallAction::Install],
        EngineKind::Docker if !detection.prefix.is_empty() => vec![InstallAction::Update],
        EngineKind::Docker => Vec::new(),
        // Apple's installer is a signed macOS package; Quayside links to it.
        EngineKind::Apple => Vec::new(),
        // Setup installs the Windows engine Quayside pins, and a newer Quayside pins newer ones.
        EngineKind::WindowsContainers => Vec::new(),
    }
}

pub async fn versions(data_dir: &Path, detection: &Detection, refresh: bool) -> EngineVersions {
    let kind = detection.kind;
    let minimum = super::minimum_version(kind);
    let (client, server) = installed(detection).await;
    // Quayside pins the Windows engine, so releases it can't install aren't offered.
    let checked = if kind == EngineKind::WindowsContainers { Ok((Vec::new(), now())) } else { releases(data_dir, kind, refresh).await };
    let (releases, checked_at, check_error) = match checked {
        Ok((r, at)) => (r, Some(at), None),
        Err(e) => (Vec::new(), None, Some(e.to_string())),
    };
    let (latest, latest_in_major, advice) = advise(client.as_deref(), server.as_deref(), minimum, &releases);
    let actions = actions(detection).await;
    EngineVersions { kind, client, server, minimum, latest, latest_in_major, advice, actions, notes_url: source(kind).notes_url, checked_at, check_error }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(v: &str) -> Release {
        Release { version: v.into(), url: String::new(), published_at: None, assets: Vec::new() }
    }

    #[test]
    fn a_podman_without_a_machine_is_its_own_server() {
        let machine = r#"{"Client":{"Version":"5.8.11"},"Server":{"Version":"5.8.10"}}"#;
        assert_eq!(read_installed(EngineKind::Podman, machine, None), (Some("5.8.11".into()), Some("5.8.10".into())));
        let local = r#"{"Client":{"APIVersion":"6.2.1","Version":"6.2.1","OsArch":"linux/amd64"}}"#;
        assert_eq!(read_installed(EngineKind::Podman, local, None), (Some("6.2.1".into()), Some("6.2.1".into())));
        let docker_down = r#"{"Client":{"Version":"29.1.0"},"Server":null}"#;
        assert_eq!(read_installed(EngineKind::Docker, docker_down, None), (Some("29.1.0".into()), None), "a Docker daemon that didn't answer has no version");
    }

    #[test]
    fn releases_cached_by_0_2_0_still_load() {
        let cache: Cache = crate::persist::fixtures::load("v0.2.0/engine-releases.json");
        assert_eq!(cache.entries.iter().map(|e| (e.repo.as_str(), e.fetched_at)).collect::<Vec<_>>(), [("moby/moby", 1_797_629_796), ("podman-container-tools/podman", 1_797_629_801)]);
        assert_eq!(cache.entries[0].releases[0].published_at.as_deref(), Some("2026-11-20T16:02:11Z"));
        assert_eq!(cache.entries[1].releases[0].assets[0].name, "podman-5.7.1-setup.exe");
    }

    #[test]
    fn reads_stable_releases_newest_first() {
        let json = r#"[
            {"tag_name":"v6.0.0-rc1","prerelease":true,"html_url":"x","assets":[]},
            {"tag_name":"v5.8.11","prerelease":false,"html_url":"https://g/5.8.11","assets":[{"name":"podman-installer-windows-amd64.exe","browser_download_url":"https://d/i.exe"}]},
            {"tag_name":"v6.2.1","prerelease":false,"html_url":"https://g/6.2.1","published_at":"2026-12-01T00:00:00Z","assets":[]},
            {"tag_name":"v5.8.9","draft":true,"html_url":"x","assets":[]}
        ]"#;
        let r = parse_releases(json, "v");
        assert_eq!(r.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["6.2.1", "5.8.11"]);
        assert_eq!(r[1].assets[0].name, "podman-installer-windows-amd64.exe");
        let moby = parse_releases(r#"[{"tag_name":"docker-v29.10.2","html_url":"u"},{"tag_name":"api/v1.52","html_url":"u"}]"#, "docker-v");
        assert_eq!(moby.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(), ["29.10.2"]);
    }

    #[test]
    fn recommends_updates_within_the_major_and_offers_the_next() {
        let releases = [release("6.2.1"), release("5.8.11"), release("5.8.10")];
        let (latest, in_major, advice) = advise(Some("5.8.10"), Some("5.8.11"), "5.0.0", &releases);
        assert_eq!(latest.unwrap().version, "6.2.1");
        assert_eq!(in_major.unwrap().version, "5.8.11");
        let kinds: Vec<_> = advice.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [AdviceKind::UpdateAvailable, AdviceKind::MajorAvailable, AdviceKind::ClientServerSkew], "the older CLI is what to update");
        assert_eq!(advice[0].to, "5.8.11");

        let (_, _, advice) = advise(Some("5.8.11"), Some("5.8.11"), "5.0.0", &releases);
        assert_eq!(advice.iter().map(|a| a.kind).collect::<Vec<_>>(), [AdviceKind::MajorAvailable]);

        let (_, _, advice) = advise(Some("5.8.10"), None, "5.0.0", &releases);
        assert_eq!(advice[0], Advice { kind: AdviceKind::UpdateAvailable, from: "5.8.10".into(), to: "5.8.11".into() });
    }

    #[test]
    fn newer_than_the_latest_stable_is_up_to_date() {
        let (_, _, advice) = advise(Some("3.1.0.0"), None, "3.0.0", &[release("3.0.5")]);
        assert!(advice.is_empty(), "{advice:?}");
        let (_, _, advice) = advise(Some("2.9.0"), None, "3.0.0", &[release("3.0.5")]);
        assert_eq!(advice.iter().map(|a| a.kind).collect::<Vec<_>>(), [AdviceKind::BelowMinimum, AdviceKind::MajorAvailable]);
    }
}
