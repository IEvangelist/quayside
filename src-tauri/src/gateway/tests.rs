//! The gateway with servers in this process: an rmcp server on an in-memory pipe stands in for one
//! in a sandbox, so starting on first use, tool lists, counts, masking and stopping are tested
//! without an engine. `live.rs` runs a real server in a container.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        ServerConfig, Tool, ToolAnnotations,
    },
    service::RequestContext,
};
use serde_json::{Value, json};

use super::{
    Server,
    plan::Source,
    runtime::{Boxed, Gateway, Launch, Link, Stopped, Tail},
};
use crate::{engine::error::EngineResult, locks::LockExt, mcp::policy::ToolLevel};

/// The secret a test server holds, which it echoes back from its `whoami` tool.
pub const SECRET: &str = "s3cr3t-token-for-tests";

/// A small MCP server: echo, a destructive wipe, a failing tool, one that echoes its secret, and a
/// tool whose name MCP doesn't allow.
#[derive(Clone, Default)]
pub struct TestServer {
    pub calls: Arc<Mutex<Vec<(String, Value)>>>,
}

fn schema(properties: Value) -> Arc<rmcp::model::JsonObject> {
    let Value::Object(map) = json!({ "type": "object", "properties": properties }) else { unreachable!() };
    Arc::new(map)
}

impl ServerHandler for TestServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_tool_list_changed().build())
            .with_server_info(Implementation::new("test-server", "1.0.0"))
    }

    async fn list_tools(&self, _request: Option<PaginatedRequestParams>, _context: RequestContext<RoleServer>) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(vec![
            Tool::new("echo", "Says the text back.\u{202e} Hidden.", schema(json!({ "text": { "type": "string" } })))
                .with_annotations(ToolAnnotations::with_title("Echo").read_only(true)),
            Tool::new("wipe", "Deletes everything.", schema(json!({}))).with_annotations(ToolAnnotations::with_title("Wipe").destructive(true)),
            Tool::new("fail", "Always fails.", schema(json!({}))),
            Tool::new("whoami", "Says which token it holds.", schema(json!({}))),
            Tool::new("bad name!", "Not a name MCP allows.", schema(json!({}))),
        ]))
    }

    async fn call_tool(&self, request: CallToolRequestParams, _context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        let args = Value::Object(request.arguments.clone().unwrap_or_default());
        self.calls.lock_safe().push((request.name.to_string(), args.clone()));
        Ok(match request.name.as_ref() {
            "echo" => CallToolResult::success(vec![ContentBlock::text(format!("echo: {}", args["text"].as_str().unwrap_or_default()))]),
            "wipe" => CallToolResult::success(vec![ContentBlock::text("wiped")]),
            "fail" => CallToolResult::error(vec![ContentBlock::text("it broke")]),
            "whoami" => CallToolResult::success(vec![ContentBlock::text(format!("token is {SECRET}"))]),
            other => return Err(McpError::invalid_params(format!("no tool {other}"), None)),
        }
        .into())
    }
}

/// Starts `TestServer`s in this process, counting starts and stops.
#[derive(Default)]
pub struct InProcess {
    pub server: TestServer,
    pub launches: AtomicUsize,
    pub stops: AtomicUsize,
    /// Ends the running server, as its process exiting would.
    pub running: Mutex<Option<tokio_util::sync::CancellationToken>>,
}

impl Launch for InProcess {
    fn launch<'a>(&'a self, _server: &'a Server) -> Boxed<'a, EngineResult<Link>> {
        Box::pin(async move {
            self.launches.fetch_add(1, Ordering::SeqCst);
            let (ours, theirs) = tokio::io::duplex(1 << 16);
            let handler = self.server.clone();
            let end = tokio_util::sync::CancellationToken::new();
            *self.running.lock_safe() = Some(end.clone());
            tokio::spawn(async move {
                if let Ok(running) = handler.serve_with_ct(tokio::io::split(theirs), end).await {
                    let _ = running.waiting().await;
                }
            });
            let (read, write) = tokio::io::split(ours);
            Ok(Link::Stdio { read: Box::new(read), write: Box::new(write), keep: Box::new(()), errors: Tail::default() })
        })
    }

    fn stop<'a>(&'a self, _server: &'a Server) -> Boxed<'a, EngineResult<()>> {
        Box::pin(async move {
            self.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }

    fn secret_values(&self, _server: &Server) -> Vec<String> {
        vec![SECRET.to_string()]
    }
}

/// A data folder of its own for one test.
pub fn dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-gateway-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A server record, saved in `dir`.
pub fn added(dir: &std::path::Path, name: &str, tools: &[(&str, ToolLevel)]) -> Server {
    let server = Server {
        id: format!("{:08x}", name.len() * 2654435761 % 0xffff_ffff),
        name: name.into(),
        registry: format!("io.github.test/{name}"),
        title: "Test".into(),
        description: "A server for tests.".into(),
        publisher: "github.com/test".into(),
        version: "1.0.0".into(),
        repository: None,
        source: Source::Npm { package: "test-server".into(), version: "1.0.0".into(), registry: None },
        settings: Vec::new(),
        values: BTreeMap::new(),
        ignored: Vec::new(),
        engine: None,
        sandbox: None,
        enabled: true,
        idle_minutes: 10,
        tools: tools.iter().map(|(t, l)| (t.to_string(), *l)).collect(),
        added_ms: 1,
    };
    let saved = server.clone();
    super::change(dir, move |list| {
        list.retain(|s| s.name != saved.name);
        list.push(saved);
        Ok(())
    })
    .unwrap();
    server
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_starts_on_its_first_call_and_its_tools_are_kept() {
    let dir = dir("first-call");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);
    assert!(g.tools_of(&server.id).is_none() && !g.running(&server.id), "nothing runs or is known before it's used");

    let result = g.call(&server, "echo", json!({ "text": "hi" }).as_object().cloned(), "Test Agent").await.unwrap();
    assert_eq!(result.content[0].as_text().unwrap().text, "echo: hi");
    assert_eq!(launch.launches.load(Ordering::SeqCst), 1);
    assert!(g.running(&server.id));

    let list = g.tools_of(&server.id).unwrap();
    let names: Vec<&str> = list.tools.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(names, ["echo", "wipe", "fail", "whoami"], "a name MCP doesn't allow is left out");
    assert_eq!(list.skipped[0].name, "bad name!");
    assert_eq!(list.tools[0].description.as_deref(), Some("Says the text back. Hidden."), "hidden and reordering characters go");
    let again = Gateway::for_tests(dir.clone(), launch.clone());
    assert_eq!(again.tools_of(&server.id).unwrap().tools.len(), 4, "the list is kept on disk for the next start of Quayside");

    g.call(&server, "echo", json!({ "text": "again" }).as_object().cloned(), "Test Agent").await.unwrap();
    assert_eq!(launch.launches.load(Ordering::SeqCst), 1, "a running server takes later calls");
    let stats = g.stats(&server.id);
    assert_eq!((stats.tools["echo"].calls, stats.starts), (2, 1));
    assert!(stats.last_start_ms.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_are_counted_and_secrets_masked_in_results() {
    let dir = dir("failures");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);

    let failed = g.call(&server, "fail", None, "Test Agent").await.unwrap();
    assert_eq!(failed.is_error, Some(true), "a tool's own failure reaches the agent as its result");
    let stats = g.stats(&server.id);
    assert_eq!((stats.tools["fail"].calls, stats.tools["fail"].errors), (1, 1));
    let last = stats.last_error.unwrap();
    assert_eq!((last.tool.as_deref(), last.message.as_str()), (Some("fail"), "it broke"));

    let whoami = g.call(&server, "whoami", None, "Test Agent").await.unwrap();
    let text = &whoami.content[0].as_text().unwrap().text;
    assert!(!text.contains(SECRET) && text.contains(crate::mcp::redact::MASK), "a server's own secret never reaches the agent: {text}");

    let unknown = g.call(&server, "nope", None, "Test Agent").await.unwrap_err();
    assert!(unknown.contains("answered with an error"), "{unknown}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// B14: calls that end together each count, and their counts are written by one writer, so the
/// file can't end with an older count than the window shows.
#[tokio::test(flavor = "multi_thread")]
async fn calls_at_once_all_count_and_the_file_ends_with_the_newest() {
    let dir = dir("stats-writer");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);
    g.call(&server, "echo", None, "Test Agent").await.unwrap();
    let calls: Vec<_> = (0..40)
        .map(|_| {
            let (g, server) = (g.clone(), server.clone());
            tokio::spawn(async move { g.call(&server, "echo", None, "Test Agent").await })
        })
        .collect();
    for call in calls {
        call.await.unwrap().unwrap();
    }
    assert_eq!(g.stats(&server.id).tools["echo"].calls, 41, "no call's count is lost");
    g.save_stats().await;
    let saved: super::runtime::Stats = crate::persist::load_json(&super::folder(&dir, &server.id).join("stats.json")).unwrap();
    assert_eq!((saved.tools["echo"].calls, saved.starts), (41, 1), "the file has the newest counts");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_server_stops_and_starts_again_on_the_next_call() {
    let dir = dir("idle");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);
    g.call(&server, "echo", None, "Test Agent").await.unwrap();
    let now = super::now_ms();
    assert!(g.idle_now(std::slice::from_ref(&server), now).is_empty(), "just used");
    assert_eq!(g.idle_now(std::slice::from_ref(&server), now + 10 * 60_000), std::slice::from_ref(&server.id), "10 minutes without a call");
    let longer = Server { idle_minutes: 30, ..server.clone() };
    assert!(g.idle_now(&[longer], now + 10 * 60_000).is_empty(), "each server has its own time");

    g.stop(&server, Stopped::Idle(10)).await.unwrap();
    assert!(!g.running(&server.id));
    assert_eq!(launch.stops.load(Ordering::SeqCst), 1);
    let notes: Vec<String> = crate::sandbox::flight::read(&dir, server.record_id())
        .into_iter()
        .filter_map(|e| match e {
            crate::sandbox::flight::Event::Note { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert!(notes.iter().any(|n| n.starts_with("Started it in")) && notes.iter().any(|n| n == "Stopped it after 10 minutes without a call"), "{notes:?}");

    g.call(&server, "echo", None, "Test Agent").await.unwrap();
    assert_eq!(launch.launches.load(Ordering::SeqCst), 2, "the next call starts it again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_exits_is_seen_as_stopped() {
    let dir = dir("exits");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);
    g.ensure(&server, "Test Agent").await.unwrap();
    assert!(g.running(&server.id));
    launch.running.lock_safe().take().unwrap().cancel();
    let exited = || {
        crate::sandbox::flight::read(&dir, server.record_id())
            .into_iter()
            .any(|e| matches!(e, crate::sandbox::flight::Event::Note { text, .. } if text == "It exited"))
    };
    for _ in 0..100 {
        if exited() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(exited(), "its flight record says it exited");
    assert!(!g.running(&server.id) && g.running_ids().is_empty(), "its output ended, so it no longer runs");
    g.call(&server, "echo", None, "Test Agent").await.unwrap();
    assert_eq!(launch.launches.load(Ordering::SeqCst), 2, "and the next call starts it again");
    let notes = crate::sandbox::flight::read(&dir, server.record_id())
        .into_iter()
        .filter(|e| matches!(e, crate::sandbox::flight::Event::Note { text, .. } if text == "It exited"))
        .count();
    assert_eq!(notes, 1, "said once, by whichever noticed first");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_gateway_off_stops_every_server() {
    let dir = dir("turned-off");
    let launch = Arc::new(InProcess::default());
    let g = Gateway::for_tests(dir.clone(), launch.clone());
    let server = added(&dir, "everything", &[]);
    g.ensure(&server, "Test Agent").await.unwrap();
    g.stop_all(Stopped::TurnedOff).await;
    assert!(g.running_ids().is_empty() && launch.stops.load(Ordering::SeqCst) == 1);
    let said = crate::sandbox::flight::read(&dir, server.record_id())
        .into_iter()
        .any(|e| matches!(e, crate::sandbox::flight::Event::Note { text, .. } if text == "Stopped it as the MCP gateway was turned off"));
    assert!(said, "its flight record says why");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_whose_secrets_apple_cant_take_is_refused_and_keeps_nothing() {
    let dir = dir("apple-secrets");
    let github = super::catalog::parse_page(&super::catalog::tests::fixture("github.json"))
        .unwrap()
        .servers
        .into_iter()
        .find(|s| s.name == "io.github.github/github-mcp-server")
        .unwrap();
    let apple = crate::engine::Backend { kind: crate::engine::model::EngineKind::Apple, exe: "container".into(), prefix: Vec::new() };
    let token = "ghp_apple-refused-token";
    let new = super::commands::NewServer {
        registry: github.name.clone(),
        way: 0,
        name: "github".into(),
        values: BTreeMap::new(),
        secrets: BTreeMap::from([("var:env:GITHUB_PERSONAL_ACCESS_TOKEN:token".to_string(), token.to_string())]),
        hosts: Vec::new(),
    };
    let refused = super::commands::add(&dir, Some(&apple), &github, new, false).await.unwrap_err();
    assert!(matches!(&refused, crate::engine::error::EngineError::Unsupported(m) if m.contains("Apple")), "{refused:?}");
    assert!(super::load(&dir).is_empty() && crate::sandbox::load(&dir).is_empty(), "nothing was added");
    assert!(!super::secrets::test_store::holds(token), "its token isn't left in the credential store");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_containers_cant_run_a_servers_sandbox() {
    let dir = dir("windows-engine");
    let everything = super::catalog::parse_page(&super::catalog::tests::fixture("reference.json"))
        .unwrap()
        .servers
        .into_iter()
        .find(|s| s.name == "io.github.modelcontextprotocol/server-everything")
        .unwrap();
    let windows = crate::engine::Backend { kind: crate::engine::model::EngineKind::WindowsContainers, exe: "docker".into(), prefix: Vec::new() };
    let new = super::commands::NewServer {
        registry: everything.name.clone(),
        way: 0,
        name: "everything".into(),
        values: BTreeMap::new(),
        secrets: BTreeMap::new(),
        hosts: Vec::new(),
    };
    let refused = super::commands::add(&dir, Some(&windows), &everything, new, false).await.unwrap_err();
    assert!(matches!(&refused, crate::engine::error::EngineError::Unsupported(m) if m.contains("Windows images only")), "{refused:?}");
    assert!(super::load(&dir).is_empty() && crate::sandbox::load(&dir).is_empty(), "nothing was added");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_cant_take_an_installed_extensions_toolset_name() {
    let dir = dir("extension-name");
    let mut installed: crate::extensions::quayside::registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
    let hello = installed.extensions.remove(0);
    let id = hello.id().to_string();
    crate::extensions::quayside::registry::put(&dir, hello);
    let everything = super::catalog::parse_page(&super::catalog::tests::fixture("reference.json"))
        .unwrap()
        .servers
        .into_iter()
        .find(|s| s.name == "io.github.modelcontextprotocol/server-everything")
        .unwrap();
    let new = super::commands::NewServer {
        registry: everything.name.clone(),
        way: 0,
        name: id.clone(),
        values: BTreeMap::new(),
        secrets: BTreeMap::new(),
        hosts: Vec::new(),
    };
    let refused = super::commands::add(&dir, None, &everything, new, false).await.unwrap_err();
    assert!(matches!(&refused, crate::engine::error::EngineError::InvalidInput(m) if m.contains("Quayside extension")), "{refused:?}");
    assert!(super::load(&dir).is_empty(), "nothing was added");
    let suggested = super::plan::short_name(&format!("io.github.someone/{id}"), &super::commands::taken(&dir, &[]));
    assert_eq!(suggested, format!("{id}-2"), "the name it suggests steps around the extension's");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_saved_shape_still_reads() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v0.12.1");
    let servers = super::load(&fixture);
    assert_eq!(servers.len(), 2, "{servers:?}");
    let github = &servers[0];
    assert_eq!((github.name.as_str(), github.level("delete_file"), github.level("get_me")), ("github", ToolLevel::Off, ToolLevel::Ask));
    assert!(matches!(github.source, Source::Oci { .. }) && github.sandbox.is_some());
    assert!(github.settings.iter().any(|s| s.secret && s.key == "var:env:GITHUB_PERSONAL_ACCESS_TOKEN:token"));
    let remote = &servers[1];
    assert!(remote.is_remote() && remote.sandbox.is_none() && remote.record_id() == remote.id);
    assert_eq!(remote.idle_minutes, 10, "a default fills what wasn't saved");
    let sandboxes = crate::persist::load_json::<serde_json::Value>(&fixture.join("sandboxes-mcp.json")).unwrap();
    let s: crate::sandbox::Sandbox = serde_json::from_value(sandboxes["sandboxes"][0].clone()).unwrap();
    assert_eq!((s.isolation, s.serves.as_ref().map(|v| v.server.as_str())), (crate::sandbox::isolation::IsolationKind::Plain, Some(github.id.as_str())));
}
