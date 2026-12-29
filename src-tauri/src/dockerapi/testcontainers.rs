//! Live: Testcontainers for .NET, Node.js, Java, Go and Python (`samples/testcontainers`) through
//! Quayside's Docker API, generated for every engine, so each client is held to one bar
//! everywhere. Each program runs the same checks and prints `N of N passed`. A program that can
//! carry a test's trace runs in one (`QUAYSIDE_TRACEPARENT`), and its requests must export under it.
//!
//! ```text
//! cargo test --lib -- --ignored dockerapi::testcontainers --test-threads=1        # everything here
//! cargo test --lib -- --ignored dockerapi::testcontainers::go:: --test-threads=1  # one client
//! cargo test --lib -- --ignored dockerapi::testcontainers --skip ::wslc --skip ::docker --skip ::podman --test-threads=1  # Apple
//! ```
//!
//! An engine or a language toolchain that isn't installed is skipped with a note;
//! `QUAYSIDE_LIVE_STRICT=1` fails instead. Apple's containers need a Mac that boots VMs, so
//! GitHub's hosted macOS runners skip them.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use tokio_util::sync::CancellationToken;

use super::{Target, address::Client, docker_host, proxy};
use crate::{
    engine::{
        Backend, cli,
        model::{ContainerState, EngineKind},
    },
    mcp::pipe,
    telemetry::CallKind,
    testsessions::{self, RECORDER, SessionView, now_ms},
};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Lang {
    Dotnet,
    Node,
    Java,
    Go,
    Python,
}

impl Lang {
    /// The language Testcontainers names itself with, as test sessions record it.
    fn word(self) -> &'static str {
        match self {
            Lang::Dotnet => "dotnet",
            Lang::Node => "node",
            Lang::Java => "java",
            Lang::Go => "go",
            Lang::Python => "python",
        }
    }

    fn dir(self) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("testcontainers").join(self.word())
    }

    /// The commands that install and run the program, from its folder.
    fn steps(self) -> Result<Vec<(PathBuf, Vec<&'static str>)>, &'static str> {
        let find = |name: &'static str| program(name).ok_or(name);
        Ok(match self {
            Lang::Dotnet => vec![(find("dotnet")?, vec!["run"])],
            Lang::Node => vec![(find("npm")?, vec!["ci", "--no-audit", "--no-fund"]), (find("node")?, vec!["index.ts"])],
            Lang::Java => {
                find("java")?;
                // An installed Maven saves the wrapper's download.
                let maven = program("mvn").unwrap_or_else(|| self.dir().join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" }));
                vec![(maven, vec!["-B", "-q", "compile", "exec:java"])]
            }
            Lang::Go => vec![(find("go")?, vec!["run", "."])],
            Lang::Python => vec![(find("uv")?, vec!["run", "main.py"])],
        })
    }

    /// The client, as the address it reads goes.
    fn client(self) -> Client {
        match self {
            Lang::Dotnet => Client::Dotnet,
            Lang::Node => Client::Node,
            Lang::Java => Client::Java,
            Lang::Go => Client::Go,
            Lang::Python => Client::Python,
        }
    }

    /// `DOCKER_HOST` in the form the client reads, or none for a client that finds the address by
    /// itself: Testcontainers for Node.js reaches Windows' default pipe only.
    fn docker_host(self, address: &str) -> Option<String> {
        super::address::read(&docker_host(address))?.for_client(self.client())
    }

    /// Whether the sample's requests carry its test's trace, from `QUAYSIDE_TRACEPARENT`, set up the
    /// way a test would be: Go's propagator, OpenTelemetry's instrumentation for Python's requests
    /// and Node.js's http, and .NET's `TraceContext` handler on the endpoint every builder starts
    /// from (`TestcontainersSettings.OS`). Java's can't:
    /// docker-java sends through its own copy of Apache HttpClient, which the OpenTelemetry Java
    /// agent doesn't instrument (`tests/golden/docker-clients.json`).
    fn traced(self) -> bool {
        !matches!(self, Lang::Java)
    }
}

/// A test's span, as a test framework's OpenTelemetry setup starts one, for the program to carry.
struct TestSpan {
    trace: String,
    span: String,
}

impl TestSpan {
    fn new() -> Self {
        let id = || crate::telemetry::random_u64().max(1);
        TestSpan { trace: format!("{:016x}{:016x}", id(), id()), span: format!("{:016x}", id()) }
    }

    fn traceparent(&self) -> String {
        format!("00-{}-{}-01", self.trace, self.span)
    }
}

/// A program on PATH, including Windows' `.cmd` shims (npm).
fn program(name: &str) -> Option<PathBuf> {
    cli::find_executable(name, &[]).or_else(|| {
        cfg!(windows)
            .then(|| std::env::var_os("PATH"))
            .flatten()
            .and_then(|path| std::env::split_paths(&path).map(|dir| dir.join(format!("{name}.cmd"))).find(|p| p.is_file()))
    })
}

fn skip(reason: &str) {
    assert!(std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none(), "{reason}");
    eprintln!("skipped: {reason}");
}

/// Whether this Mac can boot Apple's VMs; GitHub's hosted runners can't.
fn boots_vms() -> bool {
    std::process::Command::new("sysctl").args(["-n", "kern.hv_support"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

async fn target(kind: EngineKind) -> Option<(Arc<Target>, Option<Arc<super::upstream::Pool>>, Option<Backend>)> {
    if kind == EngineKind::Apple {
        let Some(exe) = crate::engine::apple::cli().filter(|_| EngineKind::HERE.contains(&EngineKind::Apple)) else {
            skip("Apple's container CLI isn't installed");
            return None;
        };
        if !boots_vms() {
            // Not a missing install: nothing here can run a container, so strict mode doesn't apply.
            eprintln!("skipped: this Mac can't boot Apple's VMs");
            return None;
        }
        return Some((Target::apple(exe, 1), None, None));
    }
    let backend = crate::live::backend(kind).await?;
    let (target, pool) = Target::new(backend.clone(), 1).await.unwrap();
    Some((target, pool, Some(backend)))
}

/// Quayside's endpoint for the engine on an address of its own, serving until the test ends, with
/// the engine it reaches.
async fn endpoint(kind: EngineKind, lang: Lang) -> Option<(String, Option<Backend>)> {
    let (target, pool, backend) = target(kind).await?;
    let name = format!("quayside-tc-live-{}-{lang:?}", std::process::id()).to_lowercase();
    // Testcontainers for Node.js reads DOCKER_HOST with WHATWG URL, which drops the `.` from
    // `npipe:////./pipe/name`, so on Windows it only reaches the default pipe.
    #[cfg(windows)]
    let address = if matches!(lang, Lang::Node) { r"\\.\pipe\docker_engine".to_string() } else { format!(r"\\.\pipe\{name}") };
    #[cfg(unix)]
    let address = pipe::private_path(&format!("{name}.sock")).display().to_string();
    let mut listener = match pipe::Listener::bind_messages(&address).await {
        Ok(listener) => listener,
        Err(e) => {
            skip(&format!("{address} is taken ({e}); Testcontainers for {lang:?} needs it here"));
            return None;
        }
    };
    tokio::spawn(async move {
        let _pool = pool;
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                // As the app's endpoint does: the client's process names its test session's folder.
                let conn = proxy::Conn::new(Ok::<Arc<Target>, String>(target.clone()));
                conn.tests.set_pid(testsessions::peer_pid(&stream));
                tokio::spawn(proxy::serve(stream, conn));
            }
        }
    });
    Some((address, backend))
}

/// `N of N passed`, the last line each program prints before its per-check list.
fn all_passed(output: &str) -> bool {
    output.lines().any(|line| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next(), words.next(), words.next()) {
            (Some(passed), Some("of"), Some(total), Some("passed"), None) => passed == total && passed.parse::<u32>().is_ok_and(|n| n >= 7),
            _ => false,
        }
    })
}

/// A download that failed before the program started: Maven's plugins and artifacts, or a
/// connection dropped on the way. The program printed no check, so none ran, and trying the step
/// once more can't hide a real failure.
fn download_failed(output: &str) -> bool {
    const SIGNS: [&str; 5] = ["No plugin found for prefix", "Could not transfer artifact", "Could not resolve dependencies", "ECONNRESET", "ETIMEDOUT"];
    let checked = output.lines().any(|line| line.starts_with("PASS ") || line.starts_with("FAIL "));
    !checked && SIGNS.iter().any(|sign| output.contains(sign))
}

/// Runs one step from the program's folder: whether it succeeded, and everything it printed.
async fn step(lang: Lang, exe: &Path, args: &[String], host: Option<&str>, traceparent: Option<&str>) -> (bool, String) {
    let mut cmd = cli::command(exe, args);
    cmd.current_dir(lang.dir())
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env_remove("DOCKER_CONTEXT")
        .env_remove("TESTCONTAINERS_HOST_OVERRIDE")
        .env_remove("TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE");
    match host {
        Some(host) => cmd.env("DOCKER_HOST", host),
        None => cmd.env_remove("DOCKER_HOST"),
    };
    match traceparent {
        Some(traceparent) => cmd.env("QUAYSIDE_TRACEPARENT", traceparent),
        None => cmd.env_remove("QUAYSIDE_TRACEPARENT"),
    };
    let out = tokio::time::timeout(Duration::from_secs(1200), cmd.output()).await.expect("finished in 20 minutes").expect("ran");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    eprintln!("$ {} {}\n{text}", exe.display(), args.join(" "));
    (out.status.success(), text)
}

/// Feeds the engine's events to test sessions, as the app's event stream does, until dropped.
struct Following(CancellationToken);

impl Drop for Following {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

async fn follow(backend: &Backend) -> Following {
    let cancel = CancellationToken::new();
    let (backend, token) = (backend.clone(), cancel.clone());
    let (started, connected) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let mut started = Some(started);
        let args = backend.args_events();
        let _ = crate::streams::stream_lines(&backend.exe, &args, token, |signal| match signal {
            crate::streams::Signal::Started => {
                if let Some(started) = started.take() {
                    let _ = started.send(());
                }
            }
            crate::streams::Signal::Line { stderr: false, text } => {
                if let Some(event) = backend.parse_event(&text, 0) {
                    testsessions::on_engine_event(&event);
                }
            }
            _ => {}
        })
        .await;
    });
    let _ = tokio::time::timeout(Duration::from_secs(30), connected).await;
    Following(cancel)
}

/// Keep Containers on, with its Labs flag, for one run; off after, letting go whatever it holds.
struct Keeping;

impl Keeping {
    fn on() -> Keeping {
        RECORDER.set_labs(true);
        RECORDER.set_keep(true);
        Keeping
    }
}

impl Drop for Keeping {
    fn drop(&mut self) {
        RECORDER.set_keep(false);
        RECORDER.set_labs(false);
    }
}

/// The session Quayside recorded for this run.
fn recorded(lang: Lang, since: i64) -> Option<SessionView> {
    RECORDER.view(now_ms()).sessions.into_iter().find(|s| s.started >= since && s.lang.as_deref() == Some(lang.word()))
}

/// The run's requests sat in its test's trace: a container the test made carries the trace's id,
/// and each of the requests in it exports under a span of the program's, not one of Quayside's.
fn assert_traced(lang: Lang, test: &TestSpan, session: &SessionView, calls_before: u64) {
    let lanes = RECORDER.detail(&session.id, now_ms()).map(|d| d.lanes).unwrap_or_default();
    assert!(
        lanes.iter().any(|lane| lane.trace_id.as_deref() == Some(test.trace.as_str())),
        "Testcontainers for {lang:?} carried its test's trace, so a container it made has the trace's id: {lanes:?}"
    );
    let calls = crate::telemetry::since(calls_before);
    let quaysides: HashSet<&str> = calls.iter().filter_map(|c| c.trace.as_ref()).map(|t| t.span_id.as_str()).collect();
    let requests: Vec<serde_json::Value> =
        calls.iter().filter(|c| c.kind == CallKind::DockerApi).map(crate::otel::exported).filter(|span| span["traceId"] == test.trace.as_str()).collect();
    assert!(!requests.is_empty(), "Testcontainers for {lang:?}'s requests export in its test's trace");
    for span in &requests {
        let parent = span["parentSpanId"].as_str();
        assert!(parent.is_some_and(|p| !quaysides.contains(p)), "a request exports under the program's span: {span}");
    }
    eprintln!("{} of the run's requests exported in the test's trace {}", requests.len(), test.trace);
}

/// Waits, up to a minute, for every Ryuk on the engine to go. Testcontainers for Node.js joins a
/// Ryuk of its own that still runs, taking its session ID, so a run started within Ryuk's last 10
/// seconds of a run before it would be that run's session rather than one of its own.
async fn ryuk_gone(backend: &Backend) {
    for _ in 0..60 {
        let list = backend.containers().await.unwrap_or_default();
        if !list.iter().any(|c| c.state == ContainerState::Running && testsessions::hook::is_ryuk(&c.image)) {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    eprintln!("A Ryuk from an earlier run still runs after a minute; this run may join its session.");
}

/// Waits for Keep Containers to hold one of the run's removals, checks a moment later that what it
/// holds is still there, then releases the session: how many it held, and how many were there.
/// After 10 minutes without a hold it lets go of everything Keep Containers holds, so a run held in
/// a session this one doesn't know finishes rather than waits out its step.
async fn hold_then_release(lang: Lang, since: i64, backend: Option<Backend>) -> Option<(usize, usize)> {
    let waited = tokio::time::timeout(Duration::from_secs(600), async {
        loop {
            if let Some(s) = recorded(lang, since).filter(|s| s.held > 0) {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await;
    let Ok(session) = waited else {
        eprintln!("Keep Containers held nothing of this run's session in 10 minutes; releasing everything it holds");
        testsessions::release(None);
        return None;
    };
    let held: Vec<String> = RECORDER.detail(&session.id, now_ms()).map(|d| d.holds.into_iter().map(|h| h.container).collect()).unwrap_or_default();
    // The tests wait for the answer meanwhile, and nothing else removes the containers.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let there = match &backend {
        Some(backend) => {
            let list = backend.containers().await.unwrap_or_default();
            held.iter().filter(|id| list.iter().any(|c| id.starts_with(c.id.as_str()) || c.id.starts_with(id.as_str()))).count()
        }
        None => held.len(),
    };
    eprintln!("Keep Containers held {} of {}'s removals; releasing them", held.len(), testsessions::title(&session));
    testsessions::release(Some(&session.id));
    Some((held.len(), there))
}

/// Runs a sample through Quayside's endpoint and checks every check passed and the run was
/// recorded as a test session. With `keep`, Keep Containers holds the run's first removal: the
/// containers stay until Quayside releases them, then the run finishes as it would have.
pub(crate) async fn run(lang: Lang, kind: EngineKind, keep: bool) {
    let steps = match lang.steps() {
        Ok(steps) => steps,
        Err(missing) => return skip(&format!("{missing} isn't installed, for Testcontainers for {lang:?}")),
    };
    let Some((address, backend)) = endpoint(kind, lang).await else { return };
    let host = lang.docker_host(&address);
    if let (Lang::Node, Some(backend)) = (lang, &backend) {
        ryuk_gone(backend).await;
    }
    let _following = match &backend {
        Some(backend) => Some(follow(backend).await),
        None => None,
    };
    let _keeping = keep.then(Keeping::on);
    let since = now_ms();
    let test = lang.traced().then(TestSpan::new);
    let traceparent = test.as_ref().map(TestSpan::traceparent);
    let calls_before = crate::telemetry::since(0).last().map_or(0, |c| c.id);
    eprintln!(
        "Testcontainers for {lang:?} on {} via DOCKER_HOST={}{}{}",
        kind.display_name(),
        host.as_deref().unwrap_or("(unset: Windows' default pipe)"),
        traceparent.as_deref().map(|t| format!(" in the test's trace {t}")).unwrap_or_default(),
        if keep { ", keeping containers" } else { "" }
    );
    let mut output = String::new();
    let mut held = None;
    let last = steps.len() - 1;
    for (i, (exe, args)) in steps.into_iter().enumerate() {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut retried = false;
        let (ok, text) = loop {
            let (ok, text) = if keep && i == last {
                let watcher = tokio::spawn(hold_then_release(lang, since, backend.clone()));
                let ran = step(lang, &exe, &args, host.as_deref(), traceparent.as_deref()).await;
                held = if watcher.is_finished() {
                    watcher.await.ok().flatten()
                } else {
                    watcher.abort();
                    None
                };
                ran
            } else {
                step(lang, &exe, &args, host.as_deref(), traceparent.as_deref()).await
            };
            if !ok && !retried && download_failed(&text) {
                eprintln!("A download failed before the program started; trying once more.");
                retried = true;
                continue;
            }
            break (ok, text);
        };
        assert!(ok || i == last, "{} {} failed", exe.display(), args.join(" "));
        output = text;
    }
    assert!(all_passed(&output), "Testcontainers for {lang:?} failed on {} through Quayside's endpoint", kind.display_name());
    let session = recorded(lang, since).unwrap_or_else(|| panic!("Quayside recorded no test session for Testcontainers for {lang:?}"));
    assert!(session.version.is_some() && session.containers >= 1, "the session names its library and its containers: {session:?}");
    // Go sends its folder; the others' comes from their process, which Quayside reads on Windows and Linux.
    if matches!(lang, Lang::Go) || cfg!(any(windows, target_os = "linux")) {
        assert_eq!(session.folder.as_deref().and_then(testsessions::folder_name), Some(lang.word()), "the session is named by its folder: {session:?}");
    }
    if keep {
        let (held, there) = held.unwrap_or_else(|| panic!("Keep Containers held none of the run's removals: {session:?}"));
        assert!(held >= 1 && there == held, "what Keep Containers held stayed until it was released: {there} of {held}");
    }
    if let Some(test) = &test {
        assert_traced(lang, test, &session, calls_before);
    }
}

/// Generates `<lang>::{wslc,docker,podman,apple}`, and `<lang>::keep::{...}` with Keep Containers.
macro_rules! every_engine {
    ($($lang:ident => $variant:ident),* $(,)?) => {$(
        mod $lang {
            use $crate::engine::model::EngineKind;

            use super::{Lang, run};

            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs WSL Containers and the client's toolchain"]
            async fn wslc() {
                run(Lang::$variant, EngineKind::Wslc, false).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Docker Engine and the client's toolchain"]
            async fn docker() {
                run(Lang::$variant, EngineKind::Docker, false).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Podman and the client's toolchain"]
            async fn podman() {
                run(Lang::$variant, EngineKind::Podman, false).await
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "live: needs Apple's container on a Mac that boots VMs, and the client's toolchain"]
            async fn apple() {
                run(Lang::$variant, EngineKind::Apple, false).await
            }

            mod keep {
                use $crate::engine::model::EngineKind;

                use super::{Lang, run};

                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                #[ignore = "live: needs WSL Containers and the client's toolchain"]
                async fn wslc() {
                    run(Lang::$variant, EngineKind::Wslc, true).await
                }
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                #[ignore = "live: needs Docker Engine and the client's toolchain"]
                async fn docker() {
                    run(Lang::$variant, EngineKind::Docker, true).await
                }
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                #[ignore = "live: needs Podman and the client's toolchain"]
                async fn podman() {
                    run(Lang::$variant, EngineKind::Podman, true).await
                }
                #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
                #[ignore = "live: needs Apple's container on a Mac that boots VMs, and the client's toolchain"]
                async fn apple() {
                    run(Lang::$variant, EngineKind::Apple, true).await
                }
            }
        }
    )*};
}

every_engine!(dotnet => Dotnet, node => Node, java => Java, go => Go, python => Python);

#[test]
fn all_passed_needs_every_check() {
    assert!(all_passed("PASS a\n\n7 of 7 passed\n  ok   a: b"));
    assert!(!all_passed("6 of 7 passed"));
    assert!(!all_passed("3 of 3 passed"));
    assert!(!all_passed("FAIL everything"));
}

#[test]
fn only_a_download_that_failed_before_any_check_is_tried_again() {
    assert!(download_failed("[ERROR] No plugin found for prefix 'exec' in the current project and in the plugin groups"));
    assert!(download_failed("[ERROR] Failed to execute goal on project sample: Could not resolve dependencies for project dev.quayside:sample"));
    assert!(download_failed("[ERROR] Could not transfer artifact org.postgresql:postgresql:pom:42.7.4 from/to central"));
    assert!(download_failed("npm error code ECONNRESET\nnpm error network aborted"));
    assert!(download_failed("npm error code ETIMEDOUT"));
    assert!(!download_failed("PASS nginx: 200\nFAIL redis: read ECONNRESET\n\n6 of 7 passed"), "the program ran: its failure is real");
    assert!(!download_failed("FAIL postgres: connection refused"));
    assert!(!download_failed("error[E0425]: cannot find value"), "a build that fails for its own reasons");
}
