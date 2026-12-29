//! Which ways of writing a pipe's address each Docker client reads, and whether its requests carry
//! a test's trace. The live tests here run each client against Quayside's own pipe on Windows and
//! keep what they found in `tests/golden/docker-clients.json`. The other tests hold the table in
//! `website/content/docs/docker-api.md`, and the form [`Address::for_client`] gives each client, to
//! those findings; `src/test/dockerClients.test.ts` holds Settings' Copy for menu to them.
//!
//! ```text
//! cargo test --lib -- --ignored dockerapi::clients::windows --test-threads=1                # every client
//! QUAYSIDE_GOLDEN=update cargo test --lib -- --ignored dockerapi::clients::windows::go     # record one
//! ```
//!
//! Each client is the docker CLI, or the `probe` in its Testcontainers sample
//! (`samples/testcontainers/<lang>`), which connects the way Testcontainers does and asks for the
//! version. Behind the pipe, a stand-in daemon answers with a version no engine has, so a client that
//! quietly falls back to Windows' default pipe doesn't count as reading the address. Each run also
//! carries a test's trace in `QUAYSIDE_TRACEPARENT`, set up in the probe the way OpenTelemetry is for
//! its language. A missing toolchain skips its client unless `QUAYSIDE_LIVE_STRICT=1` is set. The
//! live suite's Windows job runs them (`live.yml`, engine `windows`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::address::{Address, Client};

/// What the clients did, as `tests/golden/docker-clients.json` keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Findings {
    about: String,
    forms: Vec<Form>,
    clients: Vec<Finding>,
}

/// One way of writing a pipe's address.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Form {
    id: String,
    /// Quayside's pipe, `\\.\pipe\quayside-docker`, written this way.
    address: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Finding {
    /// `docker-cli`, `go`, `java`, `python`, `dotnet` or `node`.
    id: String,
    name: String,
    /// The version the client gave in its `User-Agent`.
    version: String,
    /// The forms it reached Quayside's pipe with.
    reads: Vec<String>,
    /// Whether its requests carried the test's `traceparent`, with OpenTelemetry set up the usual
    /// way for its language: the propagator in Go, the agent in Java, the instrumentation for
    /// `requests` in Python and for `http` in Node.js, an `Activity` in .NET, `TRACEPARENT` for the
    /// docker CLI.
    traceparent: bool,
    /// Where it ran.
    ran: String,
}

/// The order clients appear in, in the findings and the docs.
const CLIENTS: [&str; 6] = ["docker-cli", "go", "java", "python", "dotnet", "node"];

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("docker-clients.json")
}

fn load() -> Findings {
    serde_json::from_str(&std::fs::read_to_string(golden()).expect("tests/golden/docker-clients.json")).expect("the findings read")
}

/// The address form a client is given, as [`Address::for_client`] writes it.
fn client(id: &str) -> Client {
    match id {
        "docker-cli" => Client::DockerCli,
        "go" => Client::Go,
        "java" => Client::Java,
        "python" => Client::Python,
        "dotnet" => Client::Dotnet,
        "node" => Client::Node,
        other => panic!("no client {other}"),
    }
}

#[test]
fn every_client_is_given_a_form_it_was_seen_to_read() {
    let findings = load();
    let pipe = Address::Pipe("quayside-docker".into());
    for finding in &findings.clients {
        match pipe.for_client(client(&finding.id)) {
            Some(given) => {
                let form = findings.forms.iter().find(|f| f.address == given).unwrap_or_else(|| panic!("{given} isn't a form the clients ran with"));
                assert!(finding.reads.contains(&form.id), "{} is given {given}, which it didn't read: it read {:?}", finding.name, finding.reads);
            }
            None => assert!(finding.reads.is_empty(), "{} reads {:?}, so give it one of them", finding.name, finding.reads),
        }
    }
    let ids: Vec<&str> = findings.clients.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, CLIENTS.iter().filter(|c| ids.contains(c)).copied().collect::<Vec<_>>(), "clients in their order, once each");
}

/// The table in docker-api.md says what the findings say, row by row.
#[test]
fn the_docs_table_is_what_the_clients_did() {
    let findings = load();
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("website").join("content").join("docs").join("docker-api.md");
    let text = std::fs::read_to_string(docs).expect("docker-api.md");
    let cells = |line: &str| line.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
    let shown = |address: &str| format!("`{}`", address.replace("quayside-docker", "…"));
    let mut lines = text.lines().skip_while(|l| !(l.starts_with("| Client |") && l.contains("npipe:")));
    let header = cells(lines.next().expect("docker-api.md has the clients' table"));
    let mut want = vec!["Client".to_string()];
    want.extend(findings.forms.iter().map(|f| shown(&f.address)));
    want.push("Carries the test's trace".into());
    assert_eq!(header, want, "the table's columns are the forms the clients ran with");
    let rows: Vec<Vec<String>> = lines.skip(1).take_while(|l| l.starts_with('|')).map(cells).collect();
    let yes = |b: bool| if b { "Yes" } else { "No" }.to_string();
    let expected: Vec<Vec<String>> = findings
        .clients
        .iter()
        .map(|c| {
            let mut row = vec![format!("{} {}", c.name, c.version)];
            row.extend(findings.forms.iter().map(|f| yes(c.reads.contains(&f.id))));
            row.push(yes(c.traceparent));
            row
        })
        .collect();
    assert_eq!(rows, expected, "docker-api.md's table is what tests/golden/docker-clients.json says the clients did");
}

/// The live client matrix: Windows only, where pipes are.
#[cfg(windows)]
mod windows {
    use std::{
        convert::Infallible,
        io,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
        time::Duration,
    };

    use bytes::Bytes;
    use http::{Request, Response, StatusCode, header};
    use http_body_util::Full;
    use hyper::{body::Incoming, service::service_fn};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};

    use super::{CLIENTS, Finding, Findings, golden, load};
    use crate::{
        dockerapi::{Cli, Connect, Handler, Target, proxy, upstream},
        engine::{cli, error::EngineResult, model::EngineKind},
        mcp::pipe,
    };

    /// Answers like a daemon whose version no engine has, and keeps the `User-Agent` and
    /// `traceparent` each request came with.
    struct StandIn {
        nonce: String,
        seen: Mutex<Vec<(Option<String>, Option<String>)>>,
    }

    async fn answer(standin: Arc<StandIn>, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
        let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        standin.seen.lock().unwrap().push((header("user-agent"), header("traceparent")));
        let version = format!("99.0.{}", standin.nonce);
        let reply = |status: StatusCode, body: Value| {
            let mut r = Response::new(Full::new(Bytes::from(body.to_string())));
            *r.status_mut() = status;
            r.headers_mut().insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            r.headers_mut().insert("Api-Version", "1.47".parse().unwrap());
            Ok(r)
        };
        match proxy::api_path(req.uri().path()) {
            "/_ping" => {
                let mut r = Response::new(Full::new(Bytes::from_static(b"OK")));
                for (name, value) in [("Api-Version", "1.47"), ("Ostype", "linux"), ("Docker-Experimental", "false"), ("Content-Type", "text/plain")] {
                    r.headers_mut().insert(name, value.parse().unwrap());
                }
                Ok(r)
            }
            "/version" => reply(
                StatusCode::OK,
                json!({
                    "Version": version, "ApiVersion": "1.47", "MinAPIVersion": "1.24", "Os": "linux", "Arch": "amd64", "KernelVersion": "6.6.0",
                    "GitCommit": "stand-in", "GoVersion": "go1.24", "Platform": { "Name": "Quayside stand-in" },
                    "Components": [{ "Name": "Engine", "Version": version, "Details": { "ApiVersion": "1.47", "MinAPIVersion": "1.24", "Os": "linux", "Arch": "amd64" } }]
                }),
            ),
            "/info" => reply(
                StatusCode::OK,
                json!({
                    "ID": "stand-in", "Name": "stand-in", "ServerVersion": version, "OperatingSystem": format!("Quayside stand-in {}", standin.nonce),
                    "OSType": "linux", "Architecture": "x86_64", "NCPU": 2, "MemTotal": 4_294_967_296_u64, "Labels": [], "Containers": 0, "Images": 0,
                    "Driver": "overlay2", "DockerRootDir": "/var/lib/docker", "IndexServerAddress": "https://index.docker.io/v1/", "KernelVersion": "6.6.0",
                    "SecurityOptions": [], "Runtimes": { "runc": { "path": "runc" } }, "DefaultRuntime": "runc"
                }),
            ),
            _ => reply(StatusCode::NOT_FOUND, json!({ "message": "page not found" })),
        }
    }

    #[async_trait::async_trait]
    impl Connect for Arc<StandIn> {
        async fn take(&self) -> io::Result<upstream::Stream> {
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let standin = self.clone();
            tokio::spawn(async move {
                let service = service_fn(move |req| answer(standin.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(theirs), service).await;
            });
            Ok(Box::new(ours))
        }
    }

    struct NoCli;

    #[async_trait::async_trait]
    impl Cli for NoCli {
        async fn run(&self, _: Vec<String>) -> EngineResult<String> {
            Ok(String::new())
        }
    }

    /// Quayside's endpoint on a pipe of its own, as the app serves one, with the stand-in behind it;
    /// and on a loopback port, for a client that reaches no pipe but can still say whether it
    /// carries a trace.
    async fn endpoint(name: &str, standin: Arc<StandIn>) -> io::Result<u16> {
        // Apple's engine with the plain handler: every request goes straight to the stand-in.
        let target = Arc::new(Target {
            kind: EngineKind::Apple,
            generation: 1,
            handler: Handler::Pass,
            cli: Arc::new(NoCli),
            connect: Arc::new(standin),
            session: Default::default(),
            route: "stand-in".into(),
        });
        let mut listener = pipe::Listener::bind_messages(&format!(r"\\.\pipe\{name}")).await?;
        let on_pipe = target.clone();
        tokio::spawn(async move {
            while let Ok(accepted) = listener.accept().await {
                if let Some(stream) = accepted {
                    let pid = crate::testsessions::peer_pid(&stream);
                    tokio::spawn(proxy::serve_client_from(stream, Ok(on_pipe.clone()), pid));
                }
            }
        });
        let tcp = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let port = tcp.local_addr()?.port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = tcp.accept().await {
                tokio::spawn(proxy::serve_client_from(stream, Ok(target.clone()), None));
            }
        });
        Ok(port)
    }

    fn skip(reason: &str) {
        assert!(std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none(), "{reason}");
        eprintln!("skipped: {reason}");
    }

    fn samples(lang: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("testcontainers").join(lang)
    }

    /// A program on PATH, including Windows' `.cmd` shims (npm, mvn).
    fn program(name: &str) -> Option<PathBuf> {
        cli::find_executable(name, &[])
            .or_else(|| std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|dir| dir.join(format!("{name}.cmd"))).find(|p| p.is_file())))
    }

    /// How to run one client's probe: its program, arguments and folder, and anything else it needs.
    struct Probe {
        exe: PathBuf,
        args: Vec<String>,
        dir: Option<PathBuf>,
        env: Vec<(String, String)>,
    }

    /// Runs a step that gets a client ready (a build, an install); its output when it fails.
    async fn prepare(exe: &Path, args: &[&str], dir: &Path) -> Result<(), String> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut cmd = cli::command(exe, &args);
        cmd.current_dir(dir).env("DOTNET_CLI_TELEMETRY_OPTOUT", "1").env("DOTNET_NOLOGO", "1");
        let out =
            tokio::time::timeout(Duration::from_secs(900), cmd.output()).await.map_err(|_| "took over 15 minutes".to_string())?.map_err(|e| e.to_string())?;
        if out.status.success() {
            return Ok(());
        }
        Err(format!("{} {} failed:\n{}{}", exe.display(), args.join(" "), String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// One probe run with `host` in DOCKER_HOST and the test's trace in QUAYSIDE_TRACEPARENT: what
    /// it printed.
    async fn run(probe: &Probe, host: &str, traceparent: &str, scratch: &Path) -> String {
        let mut cmd = cli::command(&probe.exe, &probe.args);
        if let Some(dir) = &probe.dir {
            cmd.current_dir(dir);
        }
        // Each client gets an empty Docker config and nothing else that names an endpoint, and
        // Ryuk stays off: the stand-in runs no containers.
        cmd.env("DOCKER_HOST", host)
            .env("DOCKER_CONFIG", scratch.join("docker"))
            .env("QUAYSIDE_TRACEPARENT", traceparent)
            .env("TRACEPARENT", traceparent)
            .env("TESTCONTAINERS_RYUK_DISABLED", "true")
            .env("TESTCONTAINERS_CHECKS_DISABLE", "true")
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .env("DOTNET_NOLOGO", "1")
            .env("UV_NO_PROGRESS", "1")
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_TLS_VERIFY")
            .env_remove("DOCKER_CERT_PATH")
            .env_remove("TESTCONTAINERS_HOST_OVERRIDE")
            .env_remove("TESTCONTAINERS_DOCKER_SOCKET_OVERRIDE");
        for (k, v) in &probe.env {
            cmd.env(k, v);
        }
        match tokio::time::timeout(Duration::from_secs(180), cmd.output()).await {
            Ok(Ok(out)) => format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
            Ok(Err(e)) => format!("FAIL couldn't start: {e}"),
            Err(_) => "FAIL took over 3 minutes".into(),
        }
    }

    /// A fresh W3C trace context for one run, and its trace id.
    fn trace() -> (String, String) {
        let id = format!("{:016x}{:016x}", crate::telemetry::random_u64(), crate::telemetry::random_u64());
        (format!("00-{id}-{:016x}-01", crate::telemetry::random_u64()), id)
    }

    /// Whether a request the stand-in saw since `from` carried the trace `trace_id`.
    fn carried(standin: &StandIn, from: usize, trace_id: &str) -> bool {
        standin.seen.lock().unwrap()[from..].iter().any(|(_, t)| t.as_deref().and_then(crate::telemetry::trace_id_of).as_deref() == Some(trace_id))
    }

    /// The machine the clients ran on, for the findings.
    fn ran() -> String {
        let build = std::process::Command::new("cmd")
            .args(["/c", "ver"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|v| v.split('.').nth(2).map(|b| b.trim_end_matches([']', '\r', '\n']).to_string()))
            .unwrap_or_default();
        let place = if std::env::var_os("GITHUB_ACTIONS").is_some() { "GitHub's Windows runner" } else { "Windows" };
        if build.is_empty() { place.to_string() } else { format!("{place}, build {build}") }
    }

    /// The version a client named itself with: `Docker-Client/29.1.0 (windows)`, `tc-go/0.45.0`.
    fn version_of(agents: &[String], id: &str) -> String {
        let named = |a: &&String| if id == "docker-cli" { a.starts_with("Docker-Client/") } else { crate::testsessions::hook::agent(a).is_some() };
        let Some(agent) = agents.iter().find(named) else { return String::new() };
        if id == "docker-cli" {
            return agent.trim_start_matches("Docker-Client/").split_whitespace().next().unwrap_or_default().to_string();
        }
        crate::testsessions::hook::agent(agent).and_then(|a| a.version).unwrap_or_default()
    }

    /// Runs a client with every form, then with the trace it should carry, and checks what it did
    /// against the findings, or records it with `QUAYSIDE_GOLDEN=update`.
    async fn matrix(id: &'static str, name: &str, probe: Probe, traced: Option<Probe>) {
        let nonce = format!("{}", 100_000_000 + crate::telemetry::random_u64() % 900_000_000);
        let standin = Arc::new(StandIn { nonce: nonce.clone(), seen: Mutex::new(Vec::new()) });
        let pipe_name = format!("quayside-clients-{}-{id}", std::process::id());
        let port = endpoint(&pipe_name, standin.clone()).await.expect("Quayside's endpoint serves");
        let scratch = std::env::temp_dir().join(format!("quayside-clients-{}-{id}", std::process::id()));
        std::fs::create_dir_all(scratch.join("docker")).unwrap();
        let findings = load();
        let mut reads = Vec::new();
        // What the probe itself carried, and with OpenTelemetry's usual setup when that's another probe.
        let mut plain = None;
        for form in &findings.forms {
            let host = form.address.replace("quayside-docker", &pipe_name);
            let (context, trace_id) = trace();
            let from = standin.seen.lock().unwrap().len();
            let output = run(&probe, &host, &context, &scratch).await;
            let reached = output.contains(&nonce);
            eprintln!("{name} with DOCKER_HOST={host}: {}\n{}", if reached { "reached Quayside" } else { "didn't" }, output.trim());
            if reached {
                reads.push(form.id.clone());
                if plain.is_none() {
                    plain = Some(carried(&standin, from, &trace_id));
                }
            }
        }
        let mut traceparent = if traced.is_none() { plain } else { None };
        if let (Some(_), Some(carried)) = (&traced, plain) {
            assert!(!carried, "{name} carried the trace without its agent: say so in testcontainers.md, and drop the agent here");
        }
        // A client that reads no pipe still says whether it carries a trace, over loopback TCP; a
        // client whose tracing comes from elsewhere (Java's agent) says it with that.
        let carrying = traced.as_ref().unwrap_or(&probe);
        if traceparent.is_none() {
            let (context, trace_id) = trace();
            let from = standin.seen.lock().unwrap().len();
            let host = match reads.first().and_then(|id| findings.forms.iter().find(|f| &f.id == id)) {
                Some(form) => form.address.replace("quayside-docker", &pipe_name),
                None => format!("tcp://127.0.0.1:{port}"),
            };
            let output = run(carrying, &host, &context, &scratch).await;
            // What the run printed shows the tracing it ran with, such as the Java agent's version.
            eprintln!("{name} in a test's trace with DOCKER_HOST={host}:\n{}", output.trim());
            assert!(output.contains(&nonce), "{name} reached Quayside at {host} to say whether it carries a trace:\n{output}");
            traceparent = Some(carried(&standin, from, &trace_id));
        }
        let agents: Vec<String> = standin.seen.lock().unwrap().iter().filter_map(|(a, _)| a.clone()).collect();
        let found =
            Finding { id: id.into(), name: name.into(), version: version_of(&agents, id), reads, traceparent: traceparent.unwrap_or(false), ran: ran() };
        let _ = std::fs::remove_dir_all(&scratch);
        eprintln!("{name}: {found:?}");
        keep(found);
    }

    static GOLDEN: Mutex<()> = Mutex::new(());

    /// Whether `probe` reaches Quayside with the form `form` and its requests carry the test's trace.
    async fn carries_with(id: &str, probe: &Probe, form: &str) -> bool {
        let nonce = format!("{}", 100_000_000 + crate::telemetry::random_u64() % 900_000_000);
        let standin = Arc::new(StandIn { nonce: nonce.clone(), seen: Mutex::new(Vec::new()) });
        let pipe_name = format!("quayside-clients-{}-{id}-traced", std::process::id());
        endpoint(&pipe_name, standin.clone()).await.expect("Quayside's endpoint serves");
        let scratch = std::env::temp_dir().join(format!("quayside-clients-{}-{id}-traced", std::process::id()));
        std::fs::create_dir_all(scratch.join("docker")).unwrap();
        let address = load().forms.into_iter().find(|f| f.id == form).expect("a form the clients ran with").address.replace("quayside-docker", &pipe_name);
        let (context, trace_id) = trace();
        let output = run(probe, &address, &context, &scratch).await;
        let _ = std::fs::remove_dir_all(&scratch);
        assert!(output.contains(&nonce), "{id} reached Quayside at {address}:\n{output}");
        carried(&standin, 0, &trace_id)
    }

    /// Checks a client's finding against the kept one, or keeps it with `QUAYSIDE_GOLDEN=update`.
    fn keep(found: Finding) {
        // A client that failed here doesn't fail the ones after it.
        let _held = GOLDEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut findings: Findings = load();
        let update = std::env::var("QUAYSIDE_GOLDEN").as_deref() == Ok("update");
        let at = findings.clients.iter().position(|c| c.id == found.id);
        if !update {
            let kept = at.map(|i| &findings.clients[i]).unwrap_or_else(|| panic!("no findings for {} yet: run with QUAYSIDE_GOLDEN=update", found.name));
            assert!(
                kept.reads == found.reads && kept.traceparent == found.traceparent,
                "{} read {:?} and carried the trace: {}, where the findings say {:?} and {}. If the client changed, run with QUAYSIDE_GOLDEN=update and update docker-api.md's table.",
                found.name,
                found.reads,
                found.traceparent,
                kept.reads,
                kept.traceparent
            );
            return;
        }
        match at {
            Some(i) => findings.clients[i] = found,
            None => findings.clients.push(found),
        }
        findings.clients.sort_by_key(|c| CLIENTS.iter().position(|id| *id == c.id));
        std::fs::write(golden(), format!("{}\n", serde_json::to_string_pretty(&findings).unwrap())).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs the docker CLI"]
    async fn docker_cli() {
        let Some(docker) = program("docker") else { return skip("the docker CLI isn't installed") };
        let probe = Probe { exe: docker, args: vec!["version".into(), "--format".into(), "{{.Server.Version}}".into()], dir: None, env: Vec::new() };
        matrix("docker-cli", "docker CLI", probe, None).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs Go"]
    async fn go() {
        let Some(go) = program("go") else { return skip("Go isn't installed, for Testcontainers for Go") };
        let dir = samples("go");
        let exe = std::env::temp_dir().join(format!("quayside-probe-go-{}.exe", std::process::id()));
        if let Err(e) = prepare(&go, &["build", "-o", &exe.display().to_string(), "./probe"], &dir).await {
            panic!("{e}");
        }
        matrix("go", "Testcontainers for Go", Probe { exe: exe.clone(), args: Vec::new(), dir: Some(dir), env: Vec::new() }, None).await;
        let _ = std::fs::remove_file(exe);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs the .NET SDK"]
    async fn dotnet() {
        let Some(dotnet) = program("dotnet") else { return skip("the .NET SDK isn't installed, for Testcontainers for .NET") };
        let out = std::env::temp_dir().join(format!("quayside-probe-dotnet-{}", std::process::id()));
        if let Err(e) = prepare(&dotnet, &["build", "-c", "Release", "-o", &out.display().to_string()], &samples("dotnet")).await {
            panic!("{e}");
        }
        let dll = out.join("QuaysideTestcontainers.dll").display().to_string();
        matrix("dotnet", "Testcontainers for .NET", Probe { exe: dotnet.clone(), args: vec![dll.clone(), "probe".into()], dir: None, env: Vec::new() }, None)
            .await;
        // It carries no trace by itself; through a handler that adds one (TraceContext in the
        // sample), it does, as testcontainers.md shows.
        let handler = Probe { exe: dotnet, args: vec![dll, "probe".into(), "handler".into()], dir: None, env: Vec::new() };
        assert!(carries_with("dotnet", &handler, "two").await, "Testcontainers for .NET carries the trace through the sample's TraceContext handler");
        let _ = std::fs::remove_dir_all(out);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs uv"]
    async fn python() {
        let Some(uv) = program("uv") else { return skip("uv isn't installed, for Testcontainers for Python") };
        let dir = samples("python");
        if let Err(e) = prepare(&uv, &["sync"], &dir).await {
            panic!("{e}");
        }
        let probe = Probe { exe: uv, args: vec!["run".into(), "--no-sync".into(), "probe.py".into()], dir: Some(dir), env: Vec::new() };
        matrix("python", "Testcontainers for Python", probe, None).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs Node.js"]
    async fn node() {
        let (Some(npm), Some(node)) = (program("npm"), program("node")) else { return skip("Node.js isn't installed, for Testcontainers for Node.js") };
        let dir = samples("node");
        if let Err(e) = prepare(&npm, &["ci", "--no-audit", "--no-fund"], &dir).await {
            panic!("{e}");
        }
        matrix("node", "Testcontainers for Node.js", Probe { exe: node, args: vec!["probe.ts".into()], dir: Some(dir), env: Vec::new() }, None).await;
    }

    /// The OpenTelemetry Java agent the probe runs with to carry a trace, from Maven Central.
    const JAVA_AGENT: &str = "io.opentelemetry.javaagent:opentelemetry-javaagent:2.15.0";

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "live: needs Java and Maven"]
    async fn java() {
        let (Some(java), Some(mvn)) = (program("java"), program("mvn")) else { return skip("Java or Maven isn't installed, for Testcontainers for Java") };
        let dir = samples("java");
        let work = std::env::temp_dir().join(format!("quayside-probe-java-{}", std::process::id()));
        std::fs::create_dir_all(work.join("home")).unwrap();
        let classpath = work.join("classpath.txt");
        let steps: [Vec<String>; 2] = [
            vec!["-B".into(), "-q".into(), "compile".into(), "dependency:build-classpath".into(), format!("-Dmdep.outputFile={}", classpath.display())],
            vec![
                "-B".into(),
                "-q".into(),
                "dependency:copy".into(),
                format!("-Dartifact={JAVA_AGENT}"),
                format!("-DoutputDirectory={}", work.display()),
                "-Dmdep.stripVersion=true".into(),
            ],
        ];
        for args in steps {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            if let Err(e) = prepare(&mvn, &args, &dir).await {
                panic!("{e}");
            }
        }
        let classes = format!("{};{}", dir.join("target").join("classes").display(), std::fs::read_to_string(&classpath).unwrap().trim());
        // Testcontainers for Java writes what it found to ~/.testcontainers.properties: a home of its own keeps yours as it is.
        let home = format!("-Duser.home={}", work.join("home").display());
        let args = |agent: bool| {
            let mut args = vec![home.clone()];
            if agent {
                args.push(format!("-javaagent:{}", work.join("opentelemetry-javaagent.jar").display()));
            }
            args.extend(["-cp".to_string(), classes.clone(), "dev.quayside.Probe".to_string()]);
            args
        };
        let quiet = vec![
            ("OTEL_TRACES_EXPORTER".to_string(), "none".to_string()),
            ("OTEL_METRICS_EXPORTER".to_string(), "none".to_string()),
            ("OTEL_LOGS_EXPORTER".to_string(), "none".to_string()),
        ];
        let plain = Probe { exe: java.clone(), args: args(false), dir: None, env: Vec::new() };
        let agent = Probe { exe: java, args: args(true), dir: None, env: quiet };
        matrix("java", "Testcontainers for Java", plain, Some(agent)).await;
        let _ = std::fs::remove_dir_all(work);
    }
}
