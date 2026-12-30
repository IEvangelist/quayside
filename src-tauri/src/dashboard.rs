//! The Aspire dashboard Quayside runs for its own telemetry: one container from Microsoft's nightly
//! dashboard image on the active engine, published only on this computer's loopback
//! address. Its sign-in token and OTLP API key are made here, kept in the credential store and
//! handed to the container, so the dashboard isn't open to other processes even on loopback.

use std::time::Duration;

use serde::Serialize;

use crate::{
    ai::secrets::{self, Secret},
    engine::{
        ContainerAction, EnvVar, ObjectType, PortSpec, RunSpec,
        error::{EngineError, EngineResult},
        model::{ContainerState, EngineKind},
    },
    state::AppState,
};

/// The repository Quayside pins so cleanups never delete the dashboard (`pins::APP_PINS`). The
/// nightly channel: `mcr.microsoft.com/dotnet/aspire-dashboard` stopped at 9.5.2.
pub const REPOSITORY: &str = "mcr.microsoft.com/aspire/nightly/dashboard";
pub const IMAGE: &str = "mcr.microsoft.com/aspire/nightly/dashboard:latest";
pub const NAME: &str = "quayside-aspire-dashboard";
pub const UI_URL: &str = "http://localhost:18888";
pub const OTLP_ENDPOINT: &str = "http://127.0.0.1:18890";
const UI_PORT: u16 = 18888;
const OTLP_PORT: u16 = 18890;
const READY_WAIT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DashboardState {
    /// There's no dashboard container on this engine.
    Missing,
    Stopped,
    Running,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DashboardStatus {
    pub state: DashboardState,
    pub image: &'static str,
    pub url: &'static str,
}

/// The sign-in token and the OTLP API key, made once and kept in the credential store.
struct Keys {
    token: String,
    api_key: String,
}

fn random_hex() -> String {
    (0..4).map(|_| format!("{:016x}", crate::telemetry::random_u64())).collect()
}

fn stored_keys() -> Option<Keys> {
    let text = secrets::get(Secret::AspireDashboard).ok().flatten()?;
    let (token, api_key) = text.split_once('\n')?;
    Some(Keys { token: token.to_string(), api_key: api_key.to_string() })
}

fn new_keys() -> EngineResult<Keys> {
    let keys = Keys { token: random_hex(), api_key: random_hex() };
    secrets::set(Secret::AspireDashboard, &format!("{}\n{}", keys.token, keys.api_key))
        .map_err(|e| EngineError::Io(format!("Couldn't reach the credential store: {e}")))?;
    Ok(keys)
}

/// The container, set up to accept only Quayside's API key and sign-in token.
fn spec(keys: &Keys) -> RunSpec {
    let loopback = |port| PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(port), container_port: port, protocol: "tcp".into() };
    let env = |key: &str, value: &str| EnvVar { key: key.into(), value: value.into() };
    RunSpec {
        image: IMAGE.into(),
        name: Some(NAME.into()),
        ports: vec![loopback(UI_PORT), loopback(OTLP_PORT)],
        env: vec![
            env("Dashboard__ApplicationName", "Quayside"),
            env("Dashboard__Frontend__AuthMode", "BrowserToken"),
            env("Dashboard__Frontend__BrowserToken", &keys.token),
            env("Dashboard__Otlp__AuthMode", "ApiKey"),
            env("Dashboard__Otlp__PrimaryApiKey", &keys.api_key),
        ],
        labels: vec![env("dev.quayside.role", "aspire-dashboard")],
        restart: Some("unless-stopped".into()),
        ..Default::default()
    }
}

/// The dashboard container on `backend`: its id, whether it's running, and whether it runs
/// `REPOSITORY`'s image. An engine that reports only an image ID counts as current.
async fn find(backend: &crate::engine::Backend) -> EngineResult<Option<(String, bool, bool)>> {
    Ok(backend.containers().await?.into_iter().find(|c| c.name == NAME).map(|c| (c.id, c.state == ContainerState::Running, current(&c.image))))
}

fn current(image: &str) -> bool {
    crate::pins::canonical(image).is_none_or(|repository| repository == REPOSITORY)
}

fn status(state: DashboardState) -> DashboardStatus {
    DashboardStatus { state, image: IMAGE, url: UI_URL }
}

#[crate::telemetry::command]
pub async fn otel_dashboard_status(state: tauri::State<'_, AppState>, engine: EngineKind) -> EngineResult<DashboardStatus> {
    let backend = state.backend_for(engine)?;
    Ok(status(match find(&backend).await? {
        None => DashboardState::Missing,
        Some((_, true, _)) => DashboardState::Running,
        Some((_, false, _)) => DashboardState::Stopped,
    }))
}

/// Waits until the dashboard answers on its loopback port; any HTTP answer, such as its sign-in redirect, will do.
async fn ready() -> EngineResult<()> {
    let client = crate::http::client(crate::http::Purpose::Loopback(Duration::from_secs(3))).map_err(|e| EngineError::Io(e.to_string()))?;
    let deadline = tokio::time::Instant::now() + READY_WAIT;
    while tokio::time::Instant::now() < deadline {
        if client.get(format!("http://127.0.0.1:{UI_PORT}/")).send().await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(750)).await;
    }
    Err(EngineError::Io(format!(
        "The Aspire dashboard didn't start answering on port {UI_PORT} within {} seconds. Check its logs on the Containers page.",
        READY_WAIT.as_secs()
    )))
}

/// Starts the dashboard, creating it (and pulling its image) the first time, then sends
/// everything Quayside records to it.
#[crate::telemetry::command]
pub async fn otel_dashboard_start(state: tauri::State<'_, AppState>, engine: EngineKind) -> EngineResult<DashboardStatus> {
    let api_key = start_on(&state.backend_for(engine)?).await?;
    crate::otel::use_dashboard(&api_key)?;
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "dashboard.started",
        "Aspire dashboard started",
        &[("quayside.engine", engine.display_name().into()), ("url.full", UI_URL.into())],
    );
    Ok(status(DashboardState::Running))
}

/// Starts the dashboard on `backend` and waits until it answers, returning its OTLP API key.
pub async fn start_on(backend: &crate::engine::Backend) -> EngineResult<String> {
    let existing = find(backend).await?;
    let keys = match (existing, stored_keys()) {
        (Some((id, running, true)), Some(keys)) => {
            if !running {
                backend.container_action(&id, ContainerAction::Start).await?;
            }
            keys
        }
        // A dashboard whose keys Quayside no longer has can't be signed in to, and one from an
        // older image would never update, so either is made again.
        (existing, _) => {
            if let Some((id, ..)) = existing {
                backend.remove(ObjectType::Container, &id, true).await?;
            }
            let keys = stored_keys().map_or_else(new_keys, Ok)?;
            backend.run_container(&spec(&keys)).await?;
            keys
        }
    };
    crate::telemetry::work("dashboard.ready", UI_URL, ready()).await?;
    Ok(keys.api_key)
}

#[crate::telemetry::command]
pub async fn otel_dashboard_stop(state: tauri::State<'_, AppState>, engine: EngineKind) -> EngineResult<DashboardStatus> {
    let backend = state.backend_for(engine)?;
    if let Some((id, true, _)) = find(&backend).await? {
        backend.container_action(&id, ContainerAction::Stop).await?;
    }
    crate::telemetry::event(
        crate::telemetry::Level::Info,
        "dashboard.stopped",
        "Aspire dashboard stopped",
        &[("quayside.engine", engine.display_name().into())],
    );
    crate::otel::dashboard_stopped()?;
    Ok(status(DashboardState::Stopped))
}

/// A link that signs in to the dashboard and lands on `path`, such as `/traces/detail/<id>`.
pub fn sign_in_url(path: &str) -> EngineResult<String> {
    let keys = stored_keys().ok_or_else(|| EngineError::Io("Start the Aspire dashboard from Diagnostics first.".into()))?;
    let mut url = reqwest::Url::parse(&format!("{UI_URL}/login")).map_err(|e| EngineError::Io(e.to_string()))?;
    url.query_pairs_mut().append_pair("t", &keys.token).append_pair("returnUrl", path);
    Ok(url.into())
}

#[cfg(test)]
mod live {
    use super::*;
    use crate::engine::Backend;

    crate::live::on_every_engine!(dashboard_starts_and_only_takes_its_key);

    /// From src-tauri: `cargo test --lib -- --ignored dashboard::live --test-threads=1`. The dashboard
    /// keeps Quayside's own name, so one that was here before the test is kept, and only one the
    /// test makes is removed when it ends.
    async fn dashboard_starts_and_only_takes_its_key(b: Backend) {
        if find(&b).await.expect("the engine lists containers").is_none() {
            crate::live::made(crate::live::Made::Container(NAME.into()));
        }
        let api_key = start_on(&b).await.expect("the dashboard starts");
        let client = crate::http::client(crate::http::Purpose::Loopback(Duration::from_secs(10))).unwrap();
        let post = |key: Option<&str>| {
            let mut r = client.post(format!("{OTLP_ENDPOINT}/v1/traces")).header("Content-Type", "application/json").body(r#"{"resourceSpans":[]}"#);
            if let Some(k) = key {
                r = r.header("x-otlp-api-key", k);
            }
            r.send()
        };
        assert!(post(Some(&api_key)).await.unwrap().status().is_success());
        assert_eq!(post(None).await.unwrap().status(), reqwest::StatusCode::UNAUTHORIZED);
        let home = client.get(format!("{UI_URL}/")).send().await.unwrap();
        assert!(home.status().is_redirection(), "the dashboard asks for its sign-in token");
        // Starting again reuses the running container.
        assert_eq!(start_on(&b).await.unwrap(), api_key);
    }

    /// Fills a real Aspire dashboard with real Quayside work on WSL Containers, for the docs'
    /// screenshots: a small shop app running, Docker client and agent requests that run engine
    /// commands, registry requests, a pull that fails, and container metrics. Leaves the dashboard
    /// and the app running and writes the dashboard's sign-in link to e2e/_aspire/login.txt for
    /// e2e/aspire-shots.mjs. From src-tauri: `cargo test --lib -- --ignored dashboard::live::showcase --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "live: fills an Aspire dashboard for the docs"]
    async fn showcase() {
        use crate::{
            engine::model::{Container, EngineKind},
            telemetry::{Call, CallKind, Outcome, Scope, TimedSend},
        };
        let Some(b) = crate::live::backend(EngineKind::Wslc).await else { return };
        // start_on keeps a dashboard container from an older pull of the same image, so the
        // screenshots would show an old dashboard. Make it again from the local image; pull
        // IMAGE first to capture a newer one.
        if let Some((id, ..)) = find(&b).await.expect("the engine lists containers") {
            b.remove(ObjectType::Container, &id, true).await.expect("the old dashboard is removed");
        }
        let api_key = start_on(&b).await.expect("the dashboard starts");
        crate::otel::send_to(OTLP_ENDPOINT, vec![("x-otlp-api-key".into(), api_key)]);

        let app = [("shop-cache-1", "redis:8-alpine", 6379u16, 16379u16), ("shop-web-1", "nginx:1.29-alpine", 80, 18080)];
        for (name, image, port, host) in app {
            if !b.containers().await.unwrap().iter().any(|c| c.name == name) {
                let spec = RunSpec {
                    image: image.into(),
                    name: Some(name.into()),
                    ports: vec![PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host), container_port: port, protocol: "tcp".into() }],
                    ..Default::default()
                };
                b.run_container(&spec).await.expect("the shop app runs");
            }
        }
        let id_of = |list: &[Container], name: &str| list.iter().find(|c| c.name == name).map(|c| c.id.clone()).unwrap_or_default();
        let mut traces: Vec<(&str, String)> = Vec::new();
        let http = reqwest::Client::builder().user_agent(concat!("Quayside/", env!("CARGO_PKG_VERSION"))).build().unwrap();

        for round in 0..8 {
            // What the window does while you look at it.
            let containers = b.containers().await.unwrap_or_default();
            let _ = b.images().await;
            let _ = b.volumes().await;
            let _ = b.networks().await;
            let web = id_of(&containers, "shop-web-1");
            let cache = id_of(&containers, "shop-cache-1");

            // A Docker client restarting a container through Quayside's Docker API endpoint.
            if round % 3 == 0 {
                let scope = Scope::begin();
                let result = scope
                    .run(async {
                        b.inspect(ObjectType::Container, &web).await?;
                        b.container_action(&web, ContainerAction::Restart).await
                    })
                    .await;
                traces.push(("restart", scope.ids().trace_id));
                scope.record(Call {
                    id: 0,
                    at: scope.started.0,
                    kind: CallKind::DockerApi,
                    operation: "Docker API · POST /containers/{id}/restart".into(),
                    detail: format!("POST /containers/{}/restart", &web[..web.len().min(12)]),
                    duration_ms: scope.started.1.elapsed().as_millis() as u64,
                    outcome: if result.is_ok() { Outcome::Ok } else { Outcome::Error },
                    status: Some(if result.is_ok() { "204" } else { "500" }.into()),
                    error: result.err().map(|e| e.to_string()),
                    output: None,
                    trace: None,
                    background: false,
                });
            }

            // An agent asking about the cache through the MCP server.
            let scope = Scope::begin();
            scope
                .run(async {
                    let _ = b.containers().await;
                    let _ = b.inspect(ObjectType::Container, &cache).await;
                })
                .await;
            traces.push(("agent", scope.ids().trace_id));
            scope.record(Call {
                id: 0,
                at: scope.started.0,
                kind: CallKind::Mcp,
                operation: "MCP · get_container".into(),
                detail: r#"Visual Studio Code · get_container {"container":"shop-cache-1"}"#.into(),
                duration_ms: scope.started.1.elapsed().as_millis() as u64,
                outcome: Outcome::Ok,
                status: None,
                error: None,
                output: None,
                trace: None,
                background: false,
            });

            // Explore searching Docker Hub, and checking a registry.
            let _ = http.get("https://hub.docker.com/v2/search/repositories?query=redis&page_size=25").send_timed().await;
            let _ = http.get("https://ghcr.io/v2/").send_timed().await;

            // Things going wrong, the way they do: a pull of an image that doesn't exist, starting a
            // container that's gone, and a volume that's still in use.
            match round {
                2 => drop(b.run_container(&RunSpec { image: "quayside-docs/shop-api:1.4".into(), ..Default::default() }).await),
                4 => drop(b.container_action("shop-worker-1", ContainerAction::Start).await),
                6 => drop(b.remove(ObjectType::Network, "bridge", false).await),
                _ => {}
            }

            // The exporter's own sampling, so container metrics have a line to draw.
            sample(&b).await;
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
        // Long enough for the last spans and logs to go out.
        tokio::time::sleep(Duration::from_secs(6)).await;

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("e2e").join("_aspire");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("login.txt"), sign_in_url("/").unwrap()).unwrap();
        let traces: serde_json::Map<String, serde_json::Value> = traces.into_iter().map(|(k, v)| (k.to_string(), v.into())).collect();
        std::fs::write(dir.join("traces.json"), serde_json::Value::Object(traces).to_string()).unwrap();

        // Capture while metrics still flow, so the charts don't end in a drop.
        let sampling = tokio::spawn(async move {
            loop {
                sample(&b).await;
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        });
        let mut capture = std::process::Command::new("node");
        capture.arg("e2e/aspire-shots.mjs").current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
        if std::env::var_os("QUAYSIDE_SHOTS_REVIEW").is_some() {
            capture.arg("--review");
        }
        let status = tokio::task::spawn_blocking(move || capture.status()).await.unwrap();
        sampling.abort();
        assert!(status.is_ok_and(|s| s.success()), "e2e/aspire-shots.mjs failed");
    }

    /// The exporter's own reads, done here because the test has no app to ask.
    async fn sample(b: &Backend) {
        let kind = crate::engine::model::EngineKind::Wslc;
        crate::otel::saw_containers(kind, crate::telemetry::quietly(b.containers()).await.as_deref());
        crate::otel::saw_stats(kind, crate::telemetry::quietly(b.stats()).await.as_deref().unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dashboard_listens_only_on_loopback_and_needs_its_keys() {
        let keys = Keys { token: "tok".into(), api_key: "key".into() };
        let spec = spec(&keys);
        assert!(spec.ports.iter().all(|p| p.host_ip.as_deref() == Some("127.0.0.1")));
        let env: Vec<(String, String)> = spec.env.iter().map(|e| (e.key.clone(), e.value.clone())).collect();
        assert!(env.contains(&("Dashboard__Frontend__AuthMode".into(), "BrowserToken".into())));
        assert!(env.contains(&("Dashboard__Otlp__PrimaryApiKey".into(), "key".into())));
        assert!(!env.iter().any(|(k, _)| k.contains("ALLOW_ANONYMOUS") || k.contains("Unsecured")));
        let args = crate::engine::Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() }.args_run(&spec).unwrap();
        assert!(args.contains(&"127.0.0.1:18888:18888/tcp".to_string()) && args.contains(&"127.0.0.1:18890:18890/tcp".to_string()));
    }

    #[test]
    fn the_image_it_runs_is_the_one_quayside_pins() {
        assert_eq!(crate::pins::canonical(IMAGE).as_deref(), Some(REPOSITORY));
    }

    /// Dashboards made before 0.8.3 run `mcr.microsoft.com/dotnet/aspire-dashboard`, which stopped at 9.5.2.
    #[test]
    fn a_dashboard_from_another_image_is_made_again() {
        assert!(!current("mcr.microsoft.com/dotnet/aspire-dashboard:latest"));
        assert!(current(IMAGE));
        assert!(current("mcr.microsoft.com/aspire/nightly/dashboard@sha256:0123456789abcdef"));
        assert!(current("sha256:0123456789abcdef0123456789abcdef"), "an engine that reports only an ID keeps its container");
    }

    #[test]
    fn made_keys_are_long_and_different() {
        let (a, b) = (random_hex(), random_hex());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }
}
