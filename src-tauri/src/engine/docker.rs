use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Detection, EngineError, EngineResult, cli,
    model::*,
    parse::{parse_version, version_at_least},
    strings,
};

pub const MINIMUM_VERSION: &str = "24.0.0";
/// macOS has no native Docker Engine; Colima runs one in a small VM, without Docker Desktop.
const INSTALL_URL: &str = if cfg!(target_os = "macos") { "https://github.com/abiosoft/colima#installation" } else { "https://docs.docker.com/engine/install/" };
pub const START_HINT: &str = if cfg!(windows) {
    "Start the Docker service where it's installed (for example, `sudo service docker start` in its WSL distro), then check again."
} else if cfg!(target_os = "macos") {
    "Start the Docker engine you use (for example, `colima start`, or open OrbStack), then check again."
} else {
    "Start the Docker service (`sudo systemctl start docker`, or `systemctl --user start docker` for rootless Docker), then check again."
};
/// Starts dockerd in a distro, whether it runs systemd or SysV init, after mounting its data disk
/// when it has one (`engine::datadisk`). Until then systemd may have tried and given up on dockerd
/// (each `docker` call starts it through its socket), so that's forgotten first.
pub const START_SCRIPT: &str = "if [ -f /etc/quayside/data-disk ]; then /usr/local/sbin/quayside-data-mount || exit 1; systemctl reset-failed quayside-data.service containerd.service docker.service docker.socket >/dev/null 2>&1; fi; systemctl start docker 2>/dev/null || service docker start";

static STATE_DIR: OnceLock<PathBuf> = OnceLock::new();
const REMEMBERED_FILE: &str = "docker-wsl.json";

/// Where Quayside remembers the WSL distro Docker Engine was last found in.
pub fn set_state_dir(dir: PathBuf) {
    let _ = STATE_DIR.set(dir);
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Remembered {
    pub distro: String,
    pub version: String,
}

fn remembered() -> Option<Remembered> {
    crate::persist::load_json(&STATE_DIR.get()?.join(REMEMBERED_FILE))
}

/// The WSL distro Docker Engine was last found in, without looking again.
pub fn remembered_distro() -> Option<String> {
    remembered().map(|r| r.distro)
}

fn remember(distro: &str, version: &str) {
    if let Some(dir) = STATE_DIR.get() {
        let value = Remembered { distro: distro.into(), version: version.into() };
        if remembered().as_ref() != Some(&value) {
            let _ = crate::persist::write_json(&dir.join(REMEMBERED_FILE), &value);
        }
    }
}

/// Finds Docker Engine without Docker Desktop: first a `docker` CLI on Windows (talking to any
/// engine it's configured for), then the Docker CLI inside a running WSL distro. Stopped distros
/// are never started just to look: the distro Docker was last found in reads as stopped, with a
/// Start action, so its containers come back with one click.
pub async fn detect() -> Detection {
    if !cfg!(windows) {
        return detect_contexts().await;
    }
    let kind = EngineKind::Docker;
    let mut fallback: Option<Detection> = None;

    if let Some(exe) = cli::find_executable("docker", &[]) && let Some((state, _)) = probe(&exe, &[]).await {
        let detection = Detection { kind, exe: Some(exe), prefix: Vec::new(), state, notes: Vec::new() };
        if detection.state.is_ready() {
            return detection;
        }
        fallback = Some(detection);
    }

    if let Some(wsl) = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]) {
        let distros = list_distros(&wsl).await;
        let running: Vec<String> = distros.iter().filter(|(_, running)| *running).map(|(distro, _)| distro.clone()).collect();
        let mut ready = None;
        let ask = |distro: String| {
            let wsl = wsl.clone();
            async move {
                let prefix = strings(&["-d", &distro, "--exec", "docker"]);
                let answer = probe(&wsl, &prefix).await;
                (distro, prefix, answer)
            }
        };
        in_order(running, DISTRO_PROBES, ask, |(distro, prefix, answer)| {
            let Some((state, server)) = answer else { return false };
            if let (EngineState::Ready { .. }, Some(server)) = (&state, server) {
                remember(&distro, &server);
            }
            let state = with_location(daemon_stopped(state, &distro, remembered().as_ref()), &distro);
            let detection = Detection { kind, exe: Some(wsl.clone()), prefix, state, notes: Vec::new() };
            if detection.state.is_ready() {
                ready = Some(detection);
                return true;
            }
            fallback.get_or_insert(detection);
            false
        })
        .await;
        if let Some(detection) = ready {
            return detection;
        }
        if let Some(stopped) = stopped_remembered(&wsl, &distros, remembered()) {
            // A known distro beats a Windows CLI pointed at an engine that isn't running.
            if fallback.as_ref().is_none_or(|f| f.prefix.is_empty()) {
                return stopped;
            }
        }
    }

    fallback.unwrap_or(Detection { kind, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() })
}

fn missing() -> Detection {
    Detection { kind: EngineKind::Docker, exe: None, prefix: Vec::new(), state: EngineState::Missing { install_url: INSTALL_URL.into() }, notes: Vec::new() }
}

/// How many running WSL distros are asked about Docker Engine at once.
const DISTRO_PROBES: usize = 4;

/// Runs `ask` for each item, at most `limit` at a time, and hands the answers to `take` in the
/// items' order, so the first one `take` settles on is the first in the list however soon the ones
/// after it answered. Once `take` settles, the questions still running stop.
async fn in_order<T, A, F>(items: Vec<T>, limit: usize, ask: impl Fn(T) -> F, mut take: impl FnMut(A) -> bool)
where
    F: std::future::Future<Output = A> + Send + 'static,
    A: Send + 'static,
{
    let turns = std::sync::Arc::new(tokio::sync::Semaphore::new(limit));
    let mut asking = tokio::task::JoinSet::new();
    let mut answers: Vec<Option<A>> = items.iter().map(|_| None).collect();
    for (i, item) in items.into_iter().enumerate() {
        let (turns, question) = (turns.clone(), ask(item));
        asking.spawn(crate::telemetry::propagate(async move {
            let _turn = turns.acquire_owned().await;
            (i, question.await)
        }));
    }
    let mut next = 0;
    while let Some(joined) = asking.join_next().await {
        let Ok((i, answer)) = joined else { continue };
        answers[i] = Some(answer);
        while let Some(answer) = answers.get_mut(next).and_then(Option::take) {
            next += 1;
            if take(answer) {
                return;
            }
        }
    }
    // One that never answered (it panicked) is passed over.
    for answer in answers.into_iter().skip(next).flatten() {
        if take(answer) {
            return;
        }
    }
}

/// Finds Docker Engine on macOS and Linux through the Docker CLI and its contexts: Colima, OrbStack,
/// Lima, a remote host, or dockerd on this machine. The current context comes first; when it
/// doesn't answer, another context that does is used, and on Linux a rootless dockerd's socket.
async fn detect_contexts() -> Detection {
    let kind = EngineKind::Docker;
    let Some(exe) = cli::find_executable("docker", &[]) else { return missing() };
    let Some((json, stderr)) = version_output(&exe, &[]).await else { return missing() };
    // Podman's `docker` stand-in answers for Podman, which Quayside lists as itself.
    if podman_stand_in(&json) {
        return missing();
    }
    let contexts = list_contexts(&exe).await;
    let label = |name: &str| (name != "default").then(|| name.to_string());
    let current = contexts.iter().find(|c| c.current).map(|c| c.name.clone());
    let state = version_state(&json, &stderr).map(explain);
    let first = state.map(|s| Detection { kind, exe: Some(exe.clone()), prefix: Vec::new(), state: located(s, current.as_deref().and_then(label)), notes: Vec::new() });
    if first.as_ref().is_some_and(|d| d.state.is_ready()) {
        return first.unwrap_or_else(missing);
    }
    let mut others: Vec<(Vec<String>, String)> = contexts.iter().filter(|c| !c.current).map(|c| (strings(&["--context", &c.name]), c.name.clone())).collect();
    if let Some(socket) = rootless_socket(&contexts) {
        others.push((strings(&["--host", &socket]), "rootless".into()));
    }
    for (prefix, name) in others {
        if let Some((state, _)) = probe(&exe, &prefix).await
            && state.is_ready()
        {
            return Detection { kind, exe: Some(exe), prefix, state: located(state, label(&name)), notes: Vec::new() };
        }
    }
    // A Colima VM or a desktop app that isn't running: offer to start it rather than only saying so.
    if cfg!(target_os = "macos")
        && first.as_ref().is_some_and(|d| matches!(d.state, EngineState::Unreachable { .. }))
        && let Some(starter) = current.as_deref().and_then(Starter::of_context).filter(Starter::installed)
    {
        let version = version_json(&json).and_then(|v| v.pointer("/Client/Version").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
        return Detection { kind, exe: Some(exe), prefix: Vec::new(), state: EngineState::Stopped { version, machine: starter.label() }, notes: Vec::new() };
    }
    first.unwrap_or(Detection {
        kind,
        exe: Some(exe),
        prefix: Vec::new(),
        state: EngineState::Unreachable { version: None, reason: "The Docker CLI didn't report its version.".into() },
        notes: Vec::new(),
    })
}

/// A Docker context, from `docker context ls --format {{json .}}`.
#[derive(Debug, PartialEq)]
pub struct Context {
    pub name: String,
    pub current: bool,
    pub endpoint: String,
}

/// What starts a stopped Docker engine on macOS, known from the current context's name: Colima
/// names its contexts `colima` and `colima-<profile>`; Docker Desktop, OrbStack and Rancher Desktop
/// use `desktop-linux`, `orbstack` and `rancher-desktop`. Its label is the stopped state's
/// `machine`, which the Start action reads back.
#[derive(Debug, PartialEq, Clone)]
pub enum Starter {
    Colima { profile: String },
    App { app: &'static str, label: &'static str },
}

const APPS: &[(&str, &str, &str)] = &[("desktop-linux", "Docker", "Docker Desktop"), ("orbstack", "OrbStack", "OrbStack"), ("rancher-desktop", "Rancher Desktop", "Rancher Desktop")];

impl Starter {
    pub fn of_context(context: &str) -> Option<Starter> {
        if let Some(&(_, app, label)) = APPS.iter().find(|(name, ..)| *name == context) {
            return Some(Starter::App { app, label });
        }
        match context {
            "colima" => Some(Starter::Colima { profile: "default".into() }),
            _ => context.strip_prefix("colima-").filter(|p| !p.is_empty()).map(|p| Starter::Colima { profile: p.into() }),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Starter::Colima { profile } if profile == "default" => "Colima".into(),
            Starter::Colima { profile } => format!("Colima ({profile})"),
            Starter::App { label, .. } => label.to_string(),
        }
    }

    pub fn from_label(label: &str) -> Option<Starter> {
        if let Some(&(_, app, label)) = APPS.iter().find(|(.., l)| *l == label) {
            return Some(Starter::App { app, label });
        }
        match label {
            "Colima" => Some(Starter::Colima { profile: "default".into() }),
            _ => label.strip_prefix("Colima (").and_then(|p| p.strip_suffix(')')).filter(|p| !p.is_empty()).map(|p| Starter::Colima { profile: p.into() }),
        }
    }

    fn installed(&self) -> bool {
        match self {
            Starter::Colima { .. } => cli::find_executable("colima", &[]).is_some(),
            Starter::App { app, .. } => {
                let bundle = format!("{app}.app");
                let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
                [Some(PathBuf::from("/Applications")), home].into_iter().flatten().any(|dir| dir.join(&bundle).is_dir())
            }
        }
    }

    /// The program and arguments that start it.
    pub fn command(&self) -> EngineResult<(PathBuf, Vec<String>)> {
        match self {
            Starter::Colima { profile } => {
                let colima = cli::find_executable("colima", &[]).ok_or_else(|| EngineError::NotReady { engine: "Colima".into(), detail: "The colima command isn't on this Mac anymore.".into() })?;
                Ok((colima, strings(&["start", "--profile", profile])))
            }
            Starter::App { app, .. } => Ok((PathBuf::from("/usr/bin/open"), strings(&["-a", app]))),
        }
    }

    /// `colima start` returns once the engine answers; opening an app returns at once.
    pub fn returns_when_ready(&self) -> bool {
        matches!(self, Starter::Colima { .. })
    }
}

async fn list_contexts(exe: &Path) -> Vec<Context> {
    match cli::capture(exe, &strings(&["context", "ls", "--format", "{{json .}}"]), Duration::from_secs(15)).await {
        Ok(out) => parse_contexts(&out.stdout),
        Err(_) => Vec::new(),
    }
}

pub fn parse_contexts(stdout: &str) -> Vec<Context> {
    super::json_records(stdout)
        .into_iter()
        .filter_map(|r| {
            Some(Context {
                name: super::field(&r, "Name")?,
                current: super::field(&r, "Current").as_deref() == Some("true"),
                endpoint: super::field(&r, "DockerEndpoint").unwrap_or_default(),
            })
        })
        .collect()
}

/// A rootless dockerd's socket on Linux, when no context points at it already.
fn rootless_socket(contexts: &[Context]) -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let socket = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("docker.sock");
    let own = crate::dockerapi::address::Address::Unix(socket.display().to_string());
    let named = |c: &Context| crate::dockerapi::address::read(&c.endpoint).is_some_and(|a| a.same(&own));
    (socket.exists() && !contexts.iter().any(named)).then(|| own.url())
}

/// Podman's Docker stand-in (`podman-docker`) prints Podman's version, which has `OsArch` where
/// Docker's CLI has `Os` and `Arch`.
pub fn podman_stand_in(stdout: &str) -> bool {
    version_json(stdout).is_some_and(|v| v.pointer("/Client/OsArch").is_some())
}

/// Adds what to do about a Linux socket the user may not open.
pub fn explain(state: EngineState) -> EngineState {
    match state {
        EngineState::Unreachable { version, reason } if cfg!(target_os = "linux") && reason.contains("permission denied") => EngineState::Unreachable {
            version,
            reason: format!("{reason} Add yourself to the docker group (`sudo usermod -aG docker $USER`, then sign in again), or use rootless Docker."),
        },
        other => other,
    }
}

fn located(state: EngineState, place: Option<String>) -> EngineState {
    match place {
        Some(place) => with_location(state, &place),
        None => state,
    }
}

/// The remembered distro as a stopped Docker Engine, when it still exists and isn't running.
pub fn stopped_remembered(wsl: &Path, distros: &[(String, bool)], remembered: Option<Remembered>) -> Option<Detection> {
    let r = remembered?;
    distros.iter().any(|(name, running)| *name == r.distro && !running).then(|| Detection {
        kind: EngineKind::Docker,
        exe: Some(wsl.to_path_buf()),
        prefix: strings(&["-d", &r.distro, "--exec", "docker"]),
        state: EngineState::Stopped { version: r.version, machine: r.distro },
        notes: Vec::new(),
    })
}

/// Arguments that start a stopped distro and dockerd inside it, as root.
pub fn start_args(distro: &str) -> Vec<String> {
    strings(&["-d", distro, "-u", "root", "--exec", "sh", "-c", START_SCRIPT])
}

async fn list_distros(wsl: &Path) -> Vec<(String, bool)> {
    // Names only: `--verbose` has a STATE column that Windows translates, so "Running" can't be
    // matched on a non-English PC.
    let (quiet, running) = (strings(&["--list", "--quiet"]), strings(&["--list", "--running", "--quiet"]));
    let timeout = Duration::from_secs(15);
    let (all, running) = tokio::join!(cli::capture(wsl, &quiet, timeout), cli::capture(wsl, &running, timeout));
    let Some(all) = all.ok().filter(|a| a.success) else { return Vec::new() };
    // With nothing running, wsl.exe prints a sentence (and fails) instead of names.
    let running = running.ok().filter(|r| r.success).map(|r| parse_wsl_names(&r.stdout)).unwrap_or_default();
    parse_wsl_names(&all.stdout)
        .into_iter()
        .map(|name| {
            let up = running.iter().any(|r| r.eq_ignore_ascii_case(&name));
            (name, up)
        })
        .collect()
}

/// Parses `wsl --list --quiet`: one distro name per line, written as UTF-16 (seen here with
/// interleaved NULs). Distro names have no spaces, so a message in their place reads as no names.
pub fn parse_wsl_names(text: &str) -> Vec<String> {
    text.replace('\0', "")
        .lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\u{fffd}'))
        .filter(|name| !name.is_empty() && !name.contains(char::is_whitespace))
        // Docker Desktop's own utility distros aren't a standalone Docker Engine.
        .filter(|name| !name.starts_with("docker-desktop"))
        .map(str::to_string)
        .collect()
}

/// Asks the Docker CLI for client and server versions. Returns `None` when there's no Docker CLI
/// at all (for example, a WSL distro without Docker installed); otherwise the state and the
/// server's own version number, when it answered.
async fn probe(exe: &Path, prefix: &[String]) -> Option<(EngineState, Option<String>)> {
    let (stdout, stderr) = version_output(exe, prefix).await?;
    let state = version_state(&stdout, &stderr)?;
    Some((state, server_version(&stdout)))
}

async fn version_output(exe: &Path, prefix: &[String]) -> Option<(String, String)> {
    let mut args = prefix.to_vec();
    args.extend(strings(&["version", "--format", "{{json .}}"]));
    let out = cli::capture(exe, &args, Duration::from_secs(20)).await.ok()?;
    Some((out.stdout, out.stderr))
}

fn version_json(stdout: &str) -> Option<Value> {
    stdout.lines().find_map(|l| serde_json::from_str(l.trim()).ok())
}

/// The server's version from `docker version --format {{json .}}`.
pub fn server_version(stdout: &str) -> Option<String> {
    version_json(stdout)?.pointer("/Server/Version").and_then(Value::as_str).and_then(parse_version)
}

pub fn version_state(stdout: &str, stderr: &str) -> Option<EngineState> {
    let json = version_json(stdout)?;
    let client = json.pointer("/Client/Version").and_then(Value::as_str).map(str::to_string);
    let server = json.get("Server").filter(|s| !s.is_null());
    let Some(server) = server else {
        let reason = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("The Docker daemon isn't reachable.").to_string();
        return Some(EngineState::Unreachable { version: client, reason });
    };
    let version = server.get("Version").and_then(Value::as_str).and_then(parse_version)?;
    if !version_at_least(&version, MINIMUM_VERSION) {
        return Some(EngineState::Outdated { version, minimum: MINIMUM_VERSION.into() });
    }
    let platform = server.pointer("/Platform/Name").and_then(Value::as_str).filter(|p| !p.is_empty());
    Some(EngineState::Ready { version: platform.map_or(version.clone(), |p| format!("{version} ({p})")) })
}

fn with_location(state: EngineState, distro: &str) -> EngineState {
    match state {
        EngineState::Ready { version } => EngineState::Ready { version: format!("{version} in {distro}") },
        EngineState::Unreachable { version, reason } => EngineState::Unreachable { version, reason: format!("{reason} ({distro})") },
        other => other,
    }
}

/// A running distro whose dockerd isn't up, in the distro Docker Engine was last found in, reads as
/// stopped so Start brings it up. That's what happens after Windows restarts when Docker Engine's
/// data is on a data disk: dockerd waits until Quayside attaches the disk.
pub fn daemon_stopped(state: EngineState, distro: &str, remembered: Option<&Remembered>) -> EngineState {
    match (state, remembered) {
        (EngineState::Unreachable { version, reason }, Some(r)) if r.distro == distro && reason.contains("Is the docker daemon running") => {
            EngineState::Stopped { version: version.unwrap_or_else(|| r.version.clone()), machine: distro.into() }
        }
        (state, _) => state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::{future::Future, pin::Pin};

    /// Distros that take `secs` to answer, counting how many are asked at once.
    fn asking(now: &Arc<AtomicUsize>, most: &Arc<AtomicUsize>) -> impl Fn((&'static str, u64)) -> Pin<Box<dyn Future<Output = &'static str> + Send>> {
        let (now, most) = (now.clone(), most.clone());
        move |(name, secs)| {
            let (now, most) = (now.clone(), most.clone());
            Box::pin(async move {
                most.fetch_max(now.fetch_add(1, SeqCst) + 1, SeqCst);
                tokio::time::sleep(Duration::from_secs(secs)).await;
                now.fetch_sub(1, SeqCst);
                name
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn distros_are_asked_four_at_a_time_and_the_first_ready_one_in_order_wins() {
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let started = tokio::time::Instant::now();
        let mut heard = Vec::new();
        // c is the first with Docker; d and e answer sooner but come after it in the list.
        let distros = vec![("a", 5), ("b", 3), ("c", 4), ("d", 1), ("e", 1), ("f", 30)];
        in_order(distros, DISTRO_PROBES, asking(&now, &most), |name| {
            heard.push(name);
            name == "c"
        })
        .await;
        assert_eq!(heard, ["a", "b", "c"]);
        assert_eq!(most.load(SeqCst), DISTRO_PROBES, "never more than four at once");
        assert!(started.elapsed() < Duration::from_secs(10), "the slow distro after it isn't waited for: {:?}", started.elapsed());

        // Asked one after another, as before, they'd take 5 + 3 + 4 seconds to reach c.
        let mut all = Vec::new();
        let started = tokio::time::Instant::now();
        in_order(vec![("a", 5), ("b", 3), ("c", 4)], DISTRO_PROBES, asking(&now, &most), |name| {
            all.push(name);
            false
        })
        .await;
        assert_eq!(all, ["a", "b", "c"], "every answer, in the distros' order");
        assert!(started.elapsed() < Duration::from_secs(6), "{:?}", started.elapsed());
    }

    #[test]
    fn the_distro_remembered_by_0_2_0_still_loads() {
        let r: Remembered = crate::persist::fixtures::load("v0.2.0/docker-wsl.json");
        assert_eq!(r, Remembered { distro: "Ubuntu-24.04".into(), version: "29.1.0".into() });
    }

    #[test]
    fn macos_contexts_name_what_starts_them() {
        let cases = [
            ("colima", Some("Colima"), Some(strings(&["start", "--profile", "default"]))),
            ("colima-dev", Some("Colima (dev)"), Some(strings(&["start", "--profile", "dev"]))),
            ("desktop-linux", Some("Docker Desktop"), Some(strings(&["-a", "Docker"]))),
            ("orbstack", Some("OrbStack"), Some(strings(&["-a", "OrbStack"]))),
            ("rancher-desktop", Some("Rancher Desktop"), Some(strings(&["-a", "Rancher Desktop"]))),
            ("default", None, None),
            ("colima-", None, None),
        ];
        for (context, label, args) in cases {
            let starter = Starter::of_context(context);
            assert_eq!(starter.as_ref().map(Starter::label).as_deref(), label, "{context}");
            if let Some(starter) = starter {
                assert_eq!(Starter::from_label(&starter.label()), Some(starter.clone()), "the label leads back to it");
                if let Starter::App { .. } = starter {
                    assert_eq!(starter.command().unwrap().1, args.unwrap());
                    assert!(!starter.returns_when_ready());
                } else {
                    assert!(starter.returns_when_ready());
                }
            }
        }
        assert_eq!(Starter::from_label("Ubuntu-24.04"), None, "a WSL distro isn't one");
    }

    #[test]
    fn reads_quiet_distro_names() {
        let utf16_like: String = "\u{feff}Ubuntu-24.04\r\nDebian\r\ndocker-desktop\r\n\r\n".chars().flat_map(|c| [c, '\0']).collect();
        assert_eq!(parse_wsl_names(&utf16_like), ["Ubuntu-24.04", "Debian"]);
        assert_eq!(parse_wsl_names("Ubuntu\n"), ["Ubuntu"], "WSL_UTF8 output");
        assert!(parse_wsl_names("There are no running distributions.\r\n").is_empty());
    }

    #[test]
    fn reads_server_version_or_explains_why_not() {
        let ready = r#"{"Client":{"Version":"29.1.0"},"Server":{"Platform":{"Name":"Docker Engine - Community"},"Version":"29.1.0"}}"#;
        assert_eq!(version_state(ready, ""), Some(EngineState::Ready { version: "29.1.0 (Docker Engine - Community)".into() }));
        assert_eq!(server_version(ready).as_deref(), Some("29.1.0"));

        let down = r#"{"Client":{"Version":"29.1.0"},"Server":null}"#;
        let stderr = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?\n";
        assert!(matches!(
            version_state(down, stderr),
            Some(EngineState::Unreachable { version: Some(v), reason }) if v == "29.1.0" && reason.starts_with("Cannot connect")
        ));

        let old = r#"{"Client":{"Version":"20.10.24"},"Server":{"Version":"20.10.24"}}"#;
        assert!(matches!(version_state(old, ""), Some(EngineState::Outdated { .. })));

        assert_eq!(version_state("", "execvpe(docker) failed: No such file or directory"), None);
    }

    #[test]
    fn reads_docker_contexts_and_tells_podman_apart() {
        let out = concat!(
            r#"{"Current":false,"Description":"","DockerEndpoint":"unix:///var/run/docker.sock","Error":"","Name":"default"}"#,
            "\n",
            r#"{"Current":true,"Description":"colima","DockerEndpoint":"unix:///Users/me/.colima/default/docker.sock","Error":"","Name":"colima"}"#,
        );
        let contexts = parse_contexts(out);
        assert_eq!(contexts.len(), 2);
        assert_eq!(contexts[1], Context { name: "colima".into(), current: true, endpoint: "unix:///Users/me/.colima/default/docker.sock".into() });
        assert!(!contexts[0].current);

        let podman = r#"{"Client":{"APIVersion":"5.4.0","Version":"5.4.0","OsArch":"linux/amd64","Os":"linux"},"Server":{"APIVersion":"5.4.0","Version":"5.4.0","OsArch":"linux/amd64"}}"#;
        assert!(podman_stand_in(podman));
        assert!(!podman_stand_in(r#"{"Client":{"Version":"29.1.0","Os":"linux","Arch":"amd64","Context":"default"},"Server":null}"#));
        let ready = EngineState::Ready { version: "29.1.0".into() };
        assert_eq!(located(ready.clone(), Some("orbstack".into())), EngineState::Ready { version: "29.1.0 in orbstack".into() });
        assert_eq!(located(ready.clone(), None), ready);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_socket_the_user_cant_open_says_how_to_fix_it() {
        let denied = EngineState::Unreachable { version: None, reason: "permission denied while trying to connect to the Docker daemon socket.".into() };
        assert!(matches!(explain(denied), EngineState::Unreachable { reason, .. } if reason.contains("docker group")));
    }

    #[test]
    fn a_remembered_distro_that_stopped_reads_as_stopped() {
        let wsl = Path::new("wsl.exe");
        let known = Some(Remembered { distro: "Ubuntu-24.04".into(), version: "29.1.0".into() });
        let stopped = stopped_remembered(wsl, &[("Ubuntu-24.04".into(), false)], known.clone()).unwrap();
        assert_eq!(stopped.state, EngineState::Stopped { version: "29.1.0".into(), machine: "Ubuntu-24.04".into() });
        assert_eq!(stopped.prefix, ["-d", "Ubuntu-24.04", "--exec", "docker"]);
        assert!(stopped_remembered(wsl, &[("Ubuntu-24.04".into(), true)], known.clone()).is_none(), "running distros are probed instead");
        assert!(stopped_remembered(wsl, &[("Debian".into(), false)], known).is_none(), "a removed distro is forgotten");
        assert_eq!(start_args("Ubuntu-24.04")[..4], ["-d", "Ubuntu-24.04", "-u", "root"]);
    }

    #[test]
    fn a_daemon_waiting_for_its_data_disk_reads_as_stopped() {
        let known = Remembered { distro: "Ubuntu-24.04".into(), version: "29.1.0".into() };
        let down = || EngineState::Unreachable {
            version: Some("29.1.0".into()),
            reason: "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?".into(),
        };
        assert_eq!(daemon_stopped(down(), "Ubuntu-24.04", Some(&known)), EngineState::Stopped { version: "29.1.0".into(), machine: "Ubuntu-24.04".into() });
        assert_eq!(daemon_stopped(down(), "Debian", Some(&known)), down(), "only the distro Docker Engine was found in");
        assert_eq!(daemon_stopped(down(), "Ubuntu-24.04", None), down());
        let denied = EngineState::Unreachable { version: None, reason: "permission denied while trying to connect to the Docker daemon socket".into() };
        assert_eq!(daemon_stopped(denied.clone(), "Ubuntu-24.04", Some(&known)), denied, "starting dockerd wouldn't fix that");
    }
}
