//! The gateway on a real engine: the reference "everything" server, from its MCP Registry entry,
//! runs in a sandbox of its own and answers an agent connected as `quayside mcp --gateway` would
//! be, its first call starting it and Quayside stopping it again.
//!
//! ```text
//! cargo test --lib -- --ignored gateway::live --test-threads=1
//! ```
//!
//! On a network that reaches npm only through a mirror, set `QUAYSIDE_LIVE_NPM_REGISTRY` to its URL,
//! `QUAYSIDE_LIVE_NPM_VERSION` to the server's version there if the mirror lags behind, and
//! `QUAYSIDE_LIVE_NPM_HOSTS` to the hosts, comma separated, it hands downloads to.

use std::{sync::Arc, time::Instant};

use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation},
};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    Gateway, catalog,
    commands::{self, NewServer},
    launch::EngineLaunch,
    runtime::Stopped,
};
use crate::{
    apps::AppOp,
    engine::{
        Backend,
        error::EngineResult,
        model::{ContainerState, EngineKind},
    },
    mcp::{
        confirm::{Decision, Prompt},
        policy::ToolLevel,
        relay,
        server::Session,
        tools::{AppStage, Host, JobEvent},
    },
};

/// The app, minus the window: one engine, the gateway, and a user who denies anything that asks.
struct LiveHost {
    backend: Backend,
    dir: std::path::PathBuf,
    gateway: Arc<Gateway>,
    book: crate::mcp::confirm::Book,
}

impl Host for LiveHost {
    fn active(&self) -> Option<EngineKind> {
        Some(self.backend.kind)
    }
    fn backend(&self) -> EngineResult<Backend> {
        Ok(self.backend.clone())
    }
    fn data_dir(&self) -> std::path::PathBuf {
        self.dir.clone()
    }
    fn start_job(&self, _id: &str) -> EngineResult<CancellationToken> {
        Ok(CancellationToken::new())
    }
    fn finish_job(&self, _id: &str) {}
    fn job_live(&self, _id: &str) -> bool {
        false
    }
    fn job(&self, _event: JobEvent) {}
    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
        let (prompt, answer) = self.book.open(session, prompt, 0);
        let _ = self.book.respond(prompt.id, Decision::Deny, 1);
        (prompt, answer)
    }
    fn withdraw(&self, id: u64) {
        self.book.withdraw(id);
    }
    fn app_action(&self, _engine: EngineKind, _op: &AppOp, _stage: AppStage) {}
    fn gateway(&self) -> Option<Arc<Gateway>> {
        Some(self.gateway.clone())
    }
}

fn text(result: &rmcp::model::CallToolResult) -> String {
    result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n")
}

/// The "everything" server's registry entry, and the hosts its sandbox reaches when they differ
/// from the ones its package needs.
fn everything_entry() -> (catalog::CatalogServer, Vec<String>) {
    let mut entry = catalog::parse_entry(
        &serde_json::from_str::<Value>(&std::fs::read_to_string(crate::live::fixture("mcp-registry/everything-latest.json")).unwrap()).unwrap(),
    )
    .unwrap();
    // A PC that reaches npm only through a mirror names it, as an entry's registryBaseUrl would, and
    // the version it has when the mirror lags behind the registry.
    if let Some(mirror) = std::env::var("QUAYSIDE_LIVE_NPM_REGISTRY").ok().filter(|m| !m.is_empty()) {
        entry.packages.iter_mut().for_each(|p| p.registry_base_url = Some(mirror.clone()));
    }
    if let Some(version) = std::env::var("QUAYSIDE_LIVE_NPM_VERSION").ok().filter(|v| !v.is_empty()) {
        entry.packages.iter_mut().for_each(|p| p.version = Some(version.clone()));
    }
    // A mirror may hand downloads to hosts of its own, which its sandbox then needs to reach too, as
    // the hosts you can add on the review before Add Server.
    let extra: Vec<String> =
        std::env::var("QUAYSIDE_LIVE_NPM_HOSTS").unwrap_or_default().split(',').map(str::trim).filter(|h| !h.is_empty()).map(str::to_string).collect();
    let hosts = if extra.is_empty() { Vec::new() } else { super::plan::ways(&entry)[0].hosts.iter().cloned().chain(extra).collect() };
    (entry, hosts)
}

/// Runs a live test as a task of its own, then removes every sandbox it made, whether it passed or not.
async fn cleaned_up<F: std::future::Future<Output = ()> + Send + 'static>(b: Backend, name: &str, test: impl FnOnce(Backend, std::path::PathBuf) -> F) {
    let dir = crate::live::temp_dir(name);
    let outcome = tokio::spawn(crate::live::current().scope(test(b.clone(), dir.clone()))).await;
    for s in crate::sandbox::load(&dir) {
        let _ = crate::sandbox::remove(&b, &s).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

/// What a server's sandbox makes on the engine, named from its own id: its container, its egress
/// gateway and their two networks go with the rest when the test ends, however it ends.
fn sandbox_made(server: &super::Server) {
    use crate::{
        live::{Made, made},
        sandbox,
    };
    let id = server.sandbox.as_deref().expect("a server on this computer has a sandbox");
    made(Made::Container(sandbox::container_name(id)));
    made(Made::Container(sandbox::gateway_name(id)));
    made(Made::Network(sandbox::inner_network(id)));
    made(Made::Network(sandbox::outer_network(id)));
}

async fn everything_through_the_gateway(b: Backend) {
    cleaned_up(b, "gateway", everything).await;
}

async fn everything(b: Backend, dir: std::path::PathBuf) {
    let (entry, hosts) = everything_entry();
    let new = NewServer { registry: entry.name.clone(), way: 0, name: "everything".into(), values: Default::default(), secrets: Default::default(), hosts };
    let server = commands::add(&dir, Some(&b), &entry, new, true).await.unwrap();
    sandbox_made(&server);
    let sandbox = crate::sandbox::find(&crate::sandbox::load(&dir), server.sandbox.as_deref().unwrap()).unwrap().clone();
    eprintln!("{} runs with {} ({})", server.name, sandbox.isolation.label(), sandbox.runtime.as_deref().unwrap_or("the engine's own kernel"));
    // Its flight recorder, as the app runs it once the sandbox does: no follower, a read after use.
    let (kept, recording) = (Kept::default(), CancellationToken::new());
    let recorder = tokio::spawn(crate::sandbox::recorder::record(b.clone(), sandbox.clone(), 0, kept.clone(), recording.clone()));

    let gateway = Gateway::for_tests(dir.clone(), Arc::new(EngineLaunch { backend: b.clone(), dir: dir.clone() }));
    let host: Arc<dyn Host> = Arc::new(LiveHost { backend: b.clone(), dir: dir.clone(), gateway: gateway.clone(), book: Default::default() });

    // The first line `quayside mcp --gateway` sends, read as the app reads it.
    let options = relay::read_options(relay::options_header(relay::Options { all_tools: false, gateway: true }).trim_end().as_bytes()).unwrap();
    let (theirs, ours) = tokio::io::duplex(1 << 20);
    let session = Session::new(host.clone(), 1, Arc::new(|_, _| {})).with_gateway(options.gateway);
    let stop = CancellationToken::new();
    let serving = stop.clone();
    tokio::spawn(async move {
        if let Ok(running) = session.serve_with_ct(tokio::io::split(theirs), serving).await {
            let _ = running.waiting().await;
        }
    });
    let agent = ClientConfig::new(ClientCapabilities::default(), Implementation::new("live-agent", "1.0").with_title("Live Agent"));
    let client = agent.serve(tokio::io::split(ours)).await.unwrap();

    let listed = client.list_all_tools().await.unwrap();
    let load = listed.iter().find(|t| t.name == "load_toolset").unwrap();
    assert!(load.description.as_deref().unwrap_or_default().contains("everything: Everything, MCP server"), "{:?}", load.description);
    assert!(!gateway.running(&server.id), "listing doesn't start it");

    // Its tools aren't known yet, so loading its toolset starts it: Node's image, then npx fetches
    // the package through the sandbox's egress gateway.
    let began = Instant::now();
    let Value::Object(args) = json!({ "toolsets": ["everything"] }) else { unreachable!() };
    let loaded = client.call_tool(CallToolRequestParams::new("load_toolset").with_arguments(args)).await.unwrap();
    assert_ne!(loaded.is_error, Some(true), "{}", text(&loaded));
    eprintln!("first start, with its image and package: {:.1} s", began.elapsed().as_secs_f64());
    assert!(gateway.running(&server.id));
    let names: Vec<String> = client.list_all_tools().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
    assert!(names.contains(&"everything.echo".to_string()), "{names:?}");

    // Ask First, and the user denies: nothing reaches the server.
    let Value::Object(args) = json!({ "message": "hello" }) else { unreachable!() };
    let denied = client.call_tool(CallToolRequestParams::new("everything.echo").with_arguments(args.clone())).await.unwrap();
    assert!(denied.is_error == Some(true) && text(&denied).contains("declined"), "{}", text(&denied));

    // Allow: it runs, and each call is timed.
    super::change(&dir, |list| {
        list.iter_mut().for_each(|s| {
            s.tools.insert("echo".into(), ToolLevel::Allow);
        });
        Ok(())
    })
    .unwrap();
    let mut times = Vec::new();
    for _ in 0..20 {
        let began = Instant::now();
        let echoed = client.call_tool(CallToolRequestParams::new("everything.echo").with_arguments(args.clone())).await.unwrap();
        times.push(began.elapsed().as_secs_f64() * 1000.0);
        assert!(text(&echoed).contains("hello"), "{}", text(&echoed));
    }
    times.sort_by(f64::total_cmp);
    eprintln!("echo through the gateway on {}: median {:.1} ms, slowest {:.1} ms", b.kind.display_name(), times[times.len() / 2], times[times.len() - 1]);

    let record = crate::sandbox::flight::read(&dir, &sandbox.id);
    assert!(
        record.iter().any(|e| matches!(e, crate::sandbox::flight::Event::Tool { tool, ok: true, consent: Some(c), .. } if tool == "everything.echo" && c == "Allowed by your policy")),
        "the flight record has each call"
    );

    // Stopping it stops its container; the next call would start it again.
    gateway.stop(&server, Stopped::By("You")).await.unwrap();
    let container = crate::sandbox::container_name(&sandbox.id);
    let state = b.containers().await.unwrap().into_iter().find(|c| c.name == container).map(|c| c.state);
    assert!(matches!(state, Some(ContainerState::Exited) | Some(ContainerState::Created) | None), "{state:?}");

    // Its recorder reads the egress gateway's log once more as it stops, as the app's does when the
    // engine says the container stopped. A tunnel is logged when it closes, and npm may hold one open
    // while the server runs, so what npx fetched is there by now.
    recording.cancel();
    let _ = recorder.await;
    assert!(
        kept.0.lock().unwrap().iter().any(|e| matches!(e, crate::sandbox::flight::Event::Egress { allowed: true, .. })),
        "the package's download reaches the flight record"
    );
    stop.cancel();
}

/// What the recorder writes for an idle server: nothing anyone reads here.
struct Nowhere;

impl crate::sandbox::recorder::Sink for Nowhere {
    fn batch(&mut self, _sandbox: &str, _events: &[crate::sandbox::flight::Event]) {}
}

/// What the recorder writes, kept for the test to read.
#[derive(Clone, Default)]
struct Kept(Arc<std::sync::Mutex<Vec<crate::sandbox::flight::Event>>>);

impl crate::sandbox::recorder::Sink for Kept {
    fn batch(&mut self, _sandbox: &str, events: &[crate::sandbox::flight::Event]) {
        self.0.lock().unwrap().extend_from_slice(events);
    }
}

/// Idle CPU with three servers (docs/performance.md): enabled and not started, nothing runs; started
/// and idle, each has its attached server process; then with its flight recorder too, as in the
/// app, which reads the egress gateway's log and samples only after the server is used. Under 1% of
/// one core for the three, held only with `QUAYSIDE_LIVE_BUDGETS` set, since a busy PC or runner
/// skews the share; otherwise it's printed, and on CI it goes in the run's summary.
async fn three_idle_servers(b: Backend) {
    cleaned_up(b, "gateway-idle", idle).await;
}

async fn idle(b: Backend, dir: std::path::PathBuf) {
    use std::time::Duration;
    let (entry, hosts) = everything_entry();
    let mut servers = Vec::new();
    for name in ["one", "two", "three"] {
        let new = NewServer {
            registry: entry.name.clone(),
            way: 0,
            name: name.into(),
            values: Default::default(),
            secrets: Default::default(),
            hosts: hosts.clone(),
        };
        let server = commands::add(&dir, Some(&b), &entry, new, true).await.unwrap();
        sandbox_made(&server);
        servers.push(server);
    }
    let gateway = Gateway::for_tests(dir.clone(), Arc::new(EngineLaunch { backend: b.clone(), dir: dir.clone() }));
    let meter = crate::sandbox::live::CpuMeter::new();
    let measure = async |window: Duration| {
        let (used, own, began) = (meter.used(), meter.own(), Instant::now());
        tokio::time::sleep(window).await;
        (meter.used() - used, meter.own() - own, began.elapsed())
    };
    let pct = |d: Duration, wall: Duration| d.as_secs_f64() / wall.as_secs_f64() * 100.0;

    let (enabled, _, enabled_wall) = measure(Duration::from_secs(30)).await;
    assert!(gateway.running_ids().is_empty(), "enabling a server doesn't start it");

    for server in &servers {
        gateway.ensure(server, "Live Agent").await.unwrap();
    }
    // Started and idle, with nothing but the servers' own attached processes.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (alone, alone_own, alone_wall) = measure(Duration::from_secs(60)).await;

    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let token = CancellationToken::new();
    let recordings: Vec<_> = servers
        .iter()
        .map(|server| {
            let sandbox = crate::sandbox::find(&crate::sandbox::load(&dir), server.sandbox.as_deref().unwrap()).unwrap().clone();
            tokio::spawn(crate::sandbox::recorder::record(b.clone(), sandbox, since, Nowhere, token.clone()))
        })
        .collect();
    // The recorders read and sample once as they start, since the servers were just used; the
    // window then begins once that's done, and shows what they cost while nothing is called.
    tokio::time::sleep(Duration::from_secs(15)).await;
    let before = (meter.used(), meter.own());
    let began = Instant::now();
    tokio::time::sleep(Duration::from_secs(120)).await;
    let wall = began.elapsed();
    // Read before the recorders end: ending them reads each gateway's log once more.
    let (used, own) = (meter.used() - before.0, meter.own() - before.1);
    token.cancel();
    for recording in recordings {
        let _ = recording.await;
    }
    assert_eq!(gateway.running_ids().len(), 3, "the three stayed up while idle");
    gateway.stop_all(Stopped::By("You")).await;

    let share = pct(used, wall);
    let line = format!(
        "Three MCP servers on {}: enabled and not started, {:.2}% of one core; started and idle, {:.2}% ({:.2}% in this process); with their flight recorders, {share:.2}% over {:.0} s, {:.2}% in this process and {:.2}% in the engine commands.",
        b.kind.display_name(),
        pct(enabled, enabled_wall),
        pct(alone, alone_wall),
        pct(alone_own, alone_wall),
        wall.as_secs_f64(),
        pct(own, wall),
        pct(used.saturating_sub(own), wall)
    );
    {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{line}");
        if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY")
            && let Ok(mut file) = std::fs::OpenOptions::new().append(true).open(summary)
        {
            let _ = writeln!(file, "{line}\n");
        }
    }
    if std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some() {
        assert!(share < 1.0, "three idle servers used {share:.2}% of one core; their budget is 1%");
    }
}

crate::live::on_every_engine!(everything_through_the_gateway, three_idle_servers);
