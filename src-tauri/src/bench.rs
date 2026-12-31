//! Entry points for the criterion benches in `benches/`. They link the library from outside, so they
//! reach only public items; these wrap hot paths that live in private modules without opening those
//! modules up. Not part of Quayside's API.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::craft::{context::ContextFacts, dockerfile, rules, scaffold};
use crate::devcontainers;
use crate::engine::logs::{LogLine, LogStream};
use crate::layers::index::{self, Compression};
use crate::locks::LockExt;
use crate::logquery::{
    eval,
    outbox::{BATCH, Outbox, TICK},
    summary,
    views::{self, FeedSpec, View},
};
use crate::timeline::{self, Actor, Detail, Entry, Kind, Outcome};

/// Indexes one layer blob, a plain tar or a gzipped one, the way reading an image's layers does,
/// and returns how many entries it holds.
pub fn index_layer(blob: &[u8], gzip: bool) -> io::Result<usize> {
    let compression = if gzip { Compression::Gzip } else { Compression::None };
    let indexed = index::index_layer(blob, compression, &mut io::sink(), |_| {})?;
    Ok(indexed.index.entries.len())
}

/// Parses a Dockerfile and runs every check on it, as the Dockerfile workbench does for a build
/// context with nothing notable in it, and returns how many findings there are.
pub fn dockerfile_findings(source: &str) -> usize {
    rules::check(&dockerfile::parse(source), &ContextFacts::default()).len()
}

/// Checks the editor's text as it does while someone types (`craft_dockerfile_check_text`) for a
/// Dockerfile at `path`: the build folder's facts come from the first check, then from the cache.
/// Returns how many findings there are.
pub fn dockerfile_check_text(text: &str, path: &Path) -> usize {
    crate::craft::editor::check_text(text, path, None).map_or(0, |c| c.findings.len())
}

/// How many times the editor's checks have walked a build folder.
pub fn dockerfile_folder_walks() -> usize {
    crate::craft::editor::FACTS.walks()
}

/// Reads a project folder as Containerize a Folder does, and returns the stack it found.
pub fn containerize_detect(folder: &std::path::Path) -> Option<&'static str> {
    let tree = scaffold::walk::walk(folder);
    scaffold::detect::detect(folder, &tree, None).map(|p| p.stack.label())
}

/// Suggest a Free Subnet's search, as it runs once the create dialog has read what's in use: the
/// first free /24 in Quayside's pools, given the IPv4 blocks in use as (first address, prefix length).
pub fn free_subnet(used: &[(u32, u8)]) -> Option<String> {
    use crate::subnets::{
        POOLS_V4,
        cidr::{Block, first_free},
    };
    let used: Vec<Block> = used.iter().map(|&(start, len)| Block::around(std::net::IpAddr::V4(start.into()), len)).collect();
    first_free(&POOLS_V4, 24, &used).map(|b| b.to_string())
}

/// Checks a compose project against every engine, as an app page's portability chips do once
/// the file is read, and returns how many findings there are across the engines.
pub fn portability_findings(project: &crate::engine::compose::Project) -> usize {
    let report = crate::portability::project(project, &crate::portability::Context::here());
    report.engines.iter().map(|e| e.findings.len()).sum()
}

/// The same check with two remote engines' columns after this computer's engines, as an app page
/// runs it once remote engines are added: a Docker Engine on a host with the other processor and a
/// rootless Podman. Their verdicts come from what connection tests read of their hosts and kept,
/// so it asks no engine either.
pub fn portability_findings_with_remotes(project: &crate::engine::compose::Project) -> usize {
    use crate::engine::{model::EngineKind, remote::info::HostFacts};
    use crate::portability::{Context, RemoteTarget};
    let facts = |arch: &str, rootless: bool| HostFacts {
        os: "linux".into(),
        arch: arch.into(),
        rootless,
        cgroup: Some(2),
        limits: Some(true),
        runtimes: vec!["runc".into()],
        cdi_devices: Vec::new(),
        lists_gpus: !rootless,
        system: None,
        read_ms: 0,
    };
    let remote = |id: &str, name: &str, kind: EngineKind, facts: HostFacts| RemoteTarget {
        id: id.into(),
        name: name.into(),
        label: format!("dev@{name}"),
        host: name.into(),
        kind,
        facts: Some(facts),
    };
    let ctx = Context::here();
    // A host with the other processor, so images get checked for it wherever this runs.
    let other = if ctx.arch == "arm64" { "amd64" } else { "arm64" };
    let ctx = Context {
        remotes: vec![
            remote("3f9a0c1e", "build-box", EngineKind::Docker, facts(other, false)),
            remote("b71d24a0", "gpu-lab", EngineKind::Podman, facts(ctx.arch, true)),
        ],
        ..ctx
    };
    let report = crate::portability::project(project, &ctx);
    report.engines.iter().map(|e| e.findings.len()).sum()
}

/// Resource saver's idle clock through a busy stretch: `events` container starts and stops across
/// 50 containers, each with a Docker API request begun and ended and the timer asking when the
/// engine rests, as every engine event and request does while the flag is on. Returns whether
/// the engine is due to rest at the end, which it isn't.
pub fn saver_idle(events: usize) -> bool {
    use crate::saver::idle::{Change, Idle};
    let now = tokio::time::Instant::now();
    let mut idle = Idle::new(std::time::Duration::from_secs(600), now);
    let ids: Vec<String> = (0..50u64).map(|n| format!("{n:064x}")).collect();
    for n in 0..events {
        idle.event(&ids[n % ids.len()], if n % 2 == 0 { Change::Started } else { Change::Stopped }, now);
        idle.begin(now);
        idle.end(now);
        std::hint::black_box(idle.deadline());
    }
    idle.due(now)
}

/// A repository under `root` with one linked worktree, laid out as `git worktree add` leaves them,
/// and the worktree's folder.
pub fn stack_worktree(root: &Path) -> std::path::PathBuf {
    let meta = root.join("repo").join(".git").join("worktrees").join("feature-x");
    let tree = root.join("wt").join("feature-x");
    for (path, text) in [
        (meta.join("HEAD"), "ref: refs/heads/feature/x\n".to_string()),
        (meta.join("commondir"), "../..\n".to_string()),
        (tree.join(".git"), format!("gitdir: {}\n", meta.display())),
    ] {
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("a folder for git's file");
        std::fs::write(path, text).expect("git's file");
    }
    tree
}

/// What reading a compose file does after parsing it with Parallel stacks on: looks for the git
/// worktree it's in, reads the stacks apps.json in `data_dir` keeps, and for a worktree's file gives
/// the stack its ports and renames what it makes. Returns how many ports the stack published.
pub fn stack_adopt(data_dir: &Path, project: crate::engine::compose::Project) -> usize {
    let place = crate::stacks::Place { data_dir: data_dir.to_path_buf(), on: true, domains: false };
    let stacked = crate::stacks::adopt(Some(&place), project, |_| Err(crate::engine::error::EngineError::InvalidInput("no variables to read again".into())));
    stacked.stack.map(|s| s.ports.len()).unwrap_or(0)
}

/// The `n`th of a run of change timeline entries, as one line of its file: engine events on the
/// shop app's containers, with an Apply Changes now and then. `at` is in milliseconds since 1970.
pub fn timeline_line(at: i64, n: u64) -> Vec<u8> {
    let service = ["web", "api", "worker", "db", "cache"][(n % 5) as usize];
    let (kind, title, outcome, exit_code) = match n % 6 {
        0 => (Kind::Start, "Started".to_string(), Some(Outcome::Ok), None),
        1 => (Kind::Die, "Exited with code 1".to_string(), Some(Outcome::Failed), Some(1)),
        2 => (Kind::Health, "Became healthy".to_string(), Some(Outcome::Ok), None),
        3 => (Kind::Create, format!("Created from shop-{service}:latest"), None, None),
        4 => (Kind::Die, "Stopped (exit code 143)".to_string(), Some(Outcome::Ok), Some(143)),
        _ => (Kind::Apply, format!("Recreated {service}"), Some(Outcome::Ok), None),
    };
    let entry = Entry {
        at,
        kind,
        by: if kind == Kind::Apply || n.is_multiple_of(4) { Actor::You } else { Actor::Engine },
        title,
        app: Some("shop".into()),
        service: Some(service.into()),
        container: Some(format!("shop-{service}-1")),
        container_id: Some(format!("{:012x}", n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 16)),
        outcome,
        detail: Detail { exit_code, ..Detail::default() },
        ..Entry::default()
    };
    serde_json::to_vec(&entry).unwrap_or_default()
}

/// Appends one line to a timeline file as the recorder's writer does: opens it, appends, and
/// compacts it once it passes its cap.
pub fn timeline_append(path: &Path, line: &[u8], now: i64) -> io::Result<()> {
    timeline::append(path, line, now)
}

/// A sandbox's flight recorder handling one batch of its egress gateway's access log: reads each
/// line, turns requests into events, works out which hosts to ask about, and hands the batch on
/// (here, to nowhere). Returns how long that took.
pub fn sandbox_access_batch(lines: &[String]) -> std::time::Duration {
    struct Discard;
    impl crate::sandbox::recorder::Sink for Discard {
        fn batch(&mut self, _: &str, _: &[crate::sandbox::flight::Event]) {}
    }
    let s: crate::sandbox::Sandbox = serde_json::from_value(serde_json::json!({
        "id": "bench0001", "name": "bench", "engine": "docker", "image": "node:22-bookworm", "runtime": "runsc", "isolation": "gvisor",
        "network": { "mode": "allow", "hosts": ["registry.npmjs.org", "github.com", "api.anthropic.com"] }, "createdMs": 0
    }))
    .unwrap_or_else(|_| unreachable!("a fixed sandbox reads"));
    crate::sandbox::recorder::handle_lines(&s, lines, &mut Discard)
}

/// A sandbox's flight recorder reading its gateway's log through the engine's API: `body` is the
/// log as Docker sends it, a frame for each line, read in pieces of `read` bytes as a pipe hands
/// them over, every line taken out whole. Returns how many lines it took out.
pub fn sandbox_demux(body: &[u8], read: usize) -> usize {
    use crate::sandbox::recorder::api::{Demux, Layout};
    let mut demux = Demux::new(Layout::Multiplexed);
    let mut lines = 0;
    for piece in body.chunks(read.max(1)) {
        let _ = demux.push(piece, &mut |_, text| {
            std::hint::black_box(text);
            lines += 1;
        });
    }
    lines
}

/// Reads the newest `limit` entries of a timeline file, as the Timeline tab's first page does,
/// and returns how many it read.
pub fn timeline_read(path: &Path, limit: usize, now: i64) -> io::Result<usize> {
    timeline::read(path, &timeline::Query { before: None, after: None, limit }, now).map(|page| page.entries.len())
}

/// What a Logs tab's view holds once its follow has read `lines` (stream and raw line, engine
/// timestamp first), in batches as the follow sends them.
pub struct LogView(View);

pub fn log_view(lines: &[(&'static str, String)]) -> LogView {
    let mut view = View::new(lines.len());
    let source = view.source("bench", "api");
    let (mut stdout, mut stderr) = (LogStream::default(), LogStream::default());
    let mut out = Vec::with_capacity(1024);
    for (i, (stream, raw)) in lines.iter().enumerate() {
        let follower = if *stream == "stdout" { &mut stdout } else { &mut stderr };
        follower.push(stream, raw, &mut out);
        if i % 1000 == 999 {
            stdout.tick(&mut out);
            stderr.tick(&mut out);
            view.push(source, &mut out);
            out.clear();
        }
    }
    stdout.finish(&mut out);
    stderr.finish(&mut out);
    view.push(source, &mut out);
    LogView(view)
}

/// Runs a query over everything the view holds, as typing one in the Logs tab does: compiles it,
/// checks every entry and builds the bitmap for the window. Returns how many entries match.
pub fn log_query(view: &mut LogView, query: &str, now: i64) -> usize {
    let compiled = eval::compile(query, now).ok().flatten().map(Arc::new);
    view.0.set_query(compiled).entries as usize
}

/// Sums up what a query matches, as the Summary panel does, and returns how many entries it counted.
pub fn log_summary(view: &LogView, query: &str, now: i64) -> usize {
    let compiled = eval::compile(query, now).ok().flatten();
    summary::summarize(&view.0, compiled.as_ref(), false, None, None).entries as usize
}

/// Lines a container logging in a tight loop writes in one tick, read as a follow reads them:
/// `lines` (stream and raw line, engine timestamp first) through the log reader, `BATCH` at a time
/// to the follow's outbox, which sends what the tick allows through the Logs tab's view and
/// channel and holds the newest of the rest, then the next tick, which sends those after the
/// marker for what it skipped. Returns the messages and the JSON bytes the channel carried.
pub fn follow_flood(lines: &[(&'static str, String)]) -> (usize, usize) {
    let carried = Arc::new(Mutex::new((0, 0)));
    let sink = carried.clone();
    let channel = tauri::ipc::Channel::<Vec<LogLine>>::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(text) = body {
            let mut carried = sink.lock_safe();
            carried.0 += 1;
            carried.1 += text.len();
        }
        Ok(())
    });
    let spec = FeedSpec { id: "bench-follow-flood".into(), source: "bench".into(), name: "api".into(), keep: 50_000 };
    let feed = views::attach(&spec).ok();
    let now = Instant::now();
    {
        let mut outbox = Outbox::new(feed.as_ref(), &channel);
        let (mut stdout, mut stderr) = (LogStream::default(), LogStream::default());
        let mut batch = Vec::with_capacity(BATCH);
        for (stream, raw) in lines {
            let follower = if *stream == "stdout" { &mut stdout } else { &mut stderr };
            follower.push(stream, raw, &mut batch);
            if batch.len() >= BATCH {
                outbox.read(&mut batch, now);
            }
        }
        stdout.finish(&mut batch);
        stderr.finish(&mut batch);
        outbox.read(&mut batch, now);
        outbox.tick(now + TICK);
    }
    drop(feed);
    views::close("bench-follow-flood");
    *carried.lock_safe()
}

/// Reads a devcontainer.json's text as JSONC and summarizes it for the page, and returns how many
/// features it adds, or `None` when the file has a mistake.
pub fn devcontainer_config(text: &str) -> Option<usize> {
    match devcontainers::config::parse(text, "/src/app/.devcontainer/devcontainer.json", "/src/app") {
        devcontainers::config::Read::Config(c) => Some(c.features.len()),
        _ => None,
    }
}

/// An engine's containers with dev containers among them, for [`DevContainerList::discover`].
pub struct DevContainerList {
    containers: Vec<crate::engine::model::Container>,
}

impl DevContainerList {
    /// One labeled container for each of `folders`, each a folder with a `.devcontainer/devcontainer.json`,
    /// among `others` containers that aren't dev containers.
    pub fn new(folders: &[std::path::PathBuf], others: usize) -> Self {
        use crate::engine::model::ContainerState::{Exited, Running};
        let mut containers: Vec<_> = (0..others)
            .map(|n| {
                devcontainers::container_for_test(&format!("{n:064x}"), &format!("shop-web-{n}"), if n % 3 == 0 { Exited } else { Running }, None, None, None)
            })
            .collect();
        for (n, folder) in folders.iter().enumerate() {
            let folder = folder.to_string_lossy();
            let config = devcontainers::default_config(&folder);
            let id = format!("dev{n:061x}");
            containers.push(devcontainers::container_for_test(&id, &format!("dev_{n}"), Running, Some(&folder), Some(&config), None));
        }
        Self { containers }
    }

    /// Finds the dev containers and reads each one's devcontainer.json, as the Apps page's list does
    /// once a minute, and returns how many it found.
    pub fn discover(&self) -> usize {
        devcontainers::discover(&self.containers, &[]).len()
    }
}

/// One Docker API request through test sessions' hook (`testsessions::hook`), as
/// `dockerapi::proxy::handle` runs it before the request goes to the engine.
pub enum HookRequest {
    /// `docker ps`: the hook reads its headers and lets it go.
    Cli,
    /// Testcontainers for .NET inspecting its container, with the engine's answer read.
    Inspect,
}

/// Test sessions' hook with a session under way, for [`HookRequest`]s.
pub struct TestsHook {
    tests: crate::testsessions::Client,
    other: crate::testsessions::Client,
    session: String,
    cli: http::Request<()>,
    inspect: http::Request<()>,
}

/// An inspect's answer as the engine sends it, for a container of the bench's session.
const INSPECT: &str = r#"{"Id":"5f0c7a1d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d","Name":"/sweet_turing","State":{"Status":"running","Running":true,"Health":{"Status":"healthy"}},"Config":{"Image":"postgres:17-alpine","Labels":{"org.testcontainers":"true","org.testcontainers.lang":"dotnet","org.testcontainers.version":"4.17.0","org.testcontainers.session-id":"b7e1c0de-0000-4000-8000-00000000be4c"}},"NetworkSettings":{"Ports":{"5432/tcp":[{"HostIp":"0.0.0.0","HostPort":"32818"},{"HostIp":"::","HostPort":"32818"}]}}}"#;

impl Default for TestsHook {
    fn default() -> Self {
        let session = "b7e1c0de-0000-4000-8000-00000000be4c".to_string();
        let tests = |path: &str| {
            http::Request::builder()
                .uri(path)
                .header(http::header::USER_AGENT, "Docker.DotNet, tc-dotnet/4.17.0")
                .header("x-tc-sid", &session)
                .body(())
                .expect("a request")
        };
        TestsHook {
            tests: crate::testsessions::Client::default(),
            other: crate::testsessions::Client::default(),
            cli: http::Request::builder()
                .uri("/v1.44/containers/json")
                .header(http::header::USER_AGENT, "Docker-Client/29.1.0 (windows)")
                .body(())
                .expect("a request"),
            inspect: tests("/v1.44/containers/5f0c7a1d2e3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d/json"),
            session,
        }
    }
}

impl TestsHook {
    /// Runs one request through the hook, and its answer for an inspect; whether it was recorded.
    pub fn run(&self, request: &HookRequest) -> bool {
        use crate::testsessions::{RECORDER, hook};
        match request {
            HookRequest::Cli => hook::seen(&self.other, None, None, &self.cli).is_some(),
            HookRequest::Inspect => {
                let seen = hook::seen(&self.tests, None, None, &self.inspect).is_some();
                if let Some(found) = hook::inspected(INSPECT.as_bytes()) {
                    let from = hook::From { lang: Some("dotnet".into()), ..Default::default() };
                    RECORDER.inspected(Some(&self.session), &from, &found, crate::testsessions::now_ms());
                }
                seen
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_a_plain_layer() {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, body) in [("etc/hostname", "box\n"), ("usr/bin/tool", "#!/bin/sh\n")] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, body.as_bytes()).unwrap();
        }
        assert_eq!(index_layer(&tar.into_inner().unwrap(), false).unwrap(), 2);
    }

    #[test]
    fn checks_a_dockerfile() {
        assert!(dockerfile_findings("FROM node:22\nRUN npm install\nCMD npm start\n") > 0);
    }

    #[test]
    fn finds_a_free_subnet() {
        let v4 = |a: u32, b: u32, c: u32| (a << 24) | (b << 16) | (c << 8);
        assert_eq!(free_subnet(&[(v4(172, 20, 0), 16)]).as_deref(), Some("172.21.0.0/24"));
    }

    #[test]
    fn checks_an_apps_portability() {
        let dir = Path::new("bench");
        let (project, _) = crate::engine::compose::parse_lenient(
            "services:\n  web:\n    image: nginx\n    privileged: true\n",
            &dir.join("compose.yaml"),
            dir,
            &Default::default(),
        )
        .unwrap();
        assert_eq!(portability_findings(&project), 2, "privileged blocks WSL Containers and Apple's");
        // Rootless Podman on gpu-lab gives it only its user's rights, and nginx's processors are
        // unknown for build-box.
        assert_eq!(portability_findings_with_remotes(&project), 4);
    }

    #[test]
    fn appends_and_reads_a_timeline() {
        let path = std::env::temp_dir().join(format!("quayside-bench-timeline-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let now = 1_797_870_600_000;
        for n in 0..12 {
            timeline_append(&path, &timeline_line(now - 60_000 * (12 - n as i64), n), now).unwrap();
        }
        assert_eq!(timeline_read(&path, 10, now).unwrap(), 10);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn queries_and_sums_up_a_log_view() {
        let lines: [(&'static str, String); 4] = [
            ("stdout", "2026-12-21T16:29:00.000000000Z level=info msg=ok duration_ms=12".into()),
            ("stdout", "2026-12-21T16:29:01.000000000Z level=warn msg=slow duration_ms=812".into()),
            ("stderr", "2026-12-21T16:29:02.000000000Z java.lang.IllegalStateException: closed".into()),
            ("stderr", "2026-12-21T16:29:02.000100000Z \tat com.example.Api.handle(Api.java:118)".into()),
        ];
        let mut view = log_view(&lines);
        let now = 1_797_870_600_000;
        assert_eq!(log_query(&mut view, "level>=warn OR Api.java", now), 2);
        assert_eq!(log_query(&mut view, "duration_ms>100", now), 1);
        assert_eq!(log_summary(&view, "", now), 3);
    }

    #[test]
    fn a_flood_reaches_the_window_a_ticks_allowance_at_a_time() {
        let lines: Vec<(&'static str, String)> = (0..12_000).map(|n| ("stdout", format!("2026-12-21T16:30:00.{n:06}000Z INFO request {n}"))).collect();
        let (messages, bytes) = follow_flood(&lines);
        // Ten batches of 500 before the tick's allowance runs out, then the newest 5,000 after their marker.
        assert_eq!(messages, 11);
        assert!(bytes > 5_000 * "INFO request".len());
    }

    #[test]
    fn reads_a_devcontainer_json_and_lists_its_dev_container() {
        assert_eq!(devcontainer_config("// A comment.\n{ \"image\": \"node:22\", \"features\": { \"ghcr.io/devcontainers/features/git:1\": {}, }, }"), Some(1));
        assert_eq!(devcontainer_config("{ \"image\": \"node:22\" \"features\": {} }"), None);
        let folder = std::env::temp_dir().join(format!("quayside-bench-devcontainer-{}", std::process::id()));
        std::fs::create_dir_all(folder.join(".devcontainer")).unwrap();
        std::fs::write(folder.join(".devcontainer").join("devcontainer.json"), "{ \"image\": \"node:22\" }").unwrap();
        assert_eq!(DevContainerList::new(std::slice::from_ref(&folder), 3).discover(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
