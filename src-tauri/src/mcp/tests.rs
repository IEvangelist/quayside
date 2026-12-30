//! The server end to end in one process: a real pipe with the production ACL, the rmcp server
//! with a stand-in for the app, and an rmcp client playing the agent.

use std::sync::{Arc, Mutex};

use rmcp::{
    ServiceExt,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation},
};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    confirm::{Book, Decision, Prompt},
    pipe,
    policy::{Level, ToolLevel},
    server,
    tools::{AppStage, Host, JobEvent},
};
use crate::{
    apps::AppOp,
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    gateway::tests::{self as gateway_tests, InProcess},
    locks::LockExt,
};

/// The app, minus the window: an engine whose CLI doesn't exist, and a user who answers at once.
struct FakeHost {
    engine: Option<Backend>,
    answer: Mutex<Decision>,
    book: Book,
    prompts: Mutex<Vec<Prompt>>,
    jobs: Mutex<Vec<JobEvent>>,
    policy: Mutex<Level>,
    sandbox_policy: Mutex<Level>,
    dir: Mutex<std::path::PathBuf>,
    /// Parallel stacks, on or off for this connection.
    stacks: Mutex<bool>,
    gateway: Mutex<Option<Arc<crate::gateway::Gateway>>>,
    /// Stand-ins for the USB devices attached now where the engine runs. The usb-devices flag is on
    /// while there are any. Nothing touches a real device.
    usb: Mutex<Option<Vec<(crate::usb::Node, String)>>>,
}

impl Host for FakeHost {
    fn active(&self) -> Option<EngineKind> {
        self.engine.as_ref().map(|b| b.kind)
    }

    fn gateway(&self) -> Option<Arc<crate::gateway::Gateway>> {
        self.gateway.lock_safe().clone()
    }

    fn backend(&self) -> EngineResult<Backend> {
        self.engine.clone().ok_or(EngineError::NoEngine)
    }

    fn data_dir(&self) -> std::path::PathBuf {
        self.dir.lock_safe().clone()
    }

    fn start_job(&self, _id: &str) -> EngineResult<CancellationToken> {
        Ok(CancellationToken::new())
    }

    fn finish_job(&self, _id: &str) {}

    fn job_live(&self, _id: &str) -> bool {
        false
    }

    fn job(&self, event: JobEvent) {
        self.jobs.lock_safe().push(event);
    }

    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
        let (prompt, answer) = self.book.open(session, prompt, 0);
        self.prompts.lock_safe().push(prompt.clone());
        self.book.respond(prompt.id, *self.answer.lock_safe(), 1).unwrap();
        (prompt, answer)
    }

    fn withdraw(&self, id: u64) {
        self.book.withdraw(id);
    }

    fn policy(&self, scope: &str) -> Level {
        if scope.starts_with("engine:") {
            *self.policy.lock_safe()
        } else if scope.starts_with("sandbox:") {
            *self.sandbox_policy.lock_safe()
        } else {
            Level::Ask
        }
    }

    fn app_action(&self, _engine: EngineKind, _op: &AppOp, _stage: AppStage) {}

    fn feature(&self, id: crate::features::FeatureId) -> bool {
        match id {
            crate::features::FeatureId::ParallelStacks => *self.stacks.lock_safe(),
            crate::features::FeatureId::UsbDevices => self.usb.lock_safe().is_some(),
            _ => crate::features::enabled(id),
        }
    }

    fn attached_devices(&self, _backend: &Backend) -> super::tools::AttachedDevices<'_> {
        let nodes = self.usb.lock_safe().clone();
        Box::pin(std::future::ready(nodes.ok_or_else(|| "there are no stand-in devices".to_string())))
    }
}

fn host(engine: Option<Backend>) -> Arc<FakeHost> {
    Arc::new(FakeHost {
        engine,
        answer: Mutex::new(Decision::Deny),
        book: Book::default(),
        prompts: Mutex::default(),
        jobs: Mutex::default(),
        policy: Mutex::default(),
        sandbox_policy: Mutex::default(),
        dir: Mutex::new(std::env::temp_dir().join("quayside-mcp-test")),
        stacks: Mutex::new(false),
        gateway: Mutex::default(),
        usb: Mutex::new(None),
    })
}

fn missing_engine() -> Backend {
    Backend { kind: EngineKind::Wslc, exe: std::env::temp_dir().join("quayside-no-such-engine").join("wslc.exe"), prefix: Vec::new() }
}

type Client = rmcp::service::RunningService<rmcp::RoleClient, ClientConfig>;

/// Serves `host` on a pipe of its own and connects an agent named "Test Agent" to it.
async fn connect(host: Arc<FakeHost>, tag: &str) -> (Client, CancellationToken) {
    connect_with(host, tag, ClientCapabilities::default()).await
}

async fn connect_with(host: Arc<FakeHost>, tag: &str, capabilities: ClientCapabilities) -> (Client, CancellationToken) {
    connect_session(host, tag, capabilities, false).await
}

/// `connect_with`, for `quayside mcp --gateway` when `gateway` is set.
async fn connect_session(host: Arc<FakeHost>, tag: &str, capabilities: ClientCapabilities, gateway: bool) -> (Client, CancellationToken) {
    let name = pipe::test_address(tag);
    let mut listener = pipe::Listener::bind_named(&name).await.unwrap();
    let stop = CancellationToken::new();
    let host: Arc<dyn Host> = host;
    let serving = stop.clone();
    tokio::spawn(async move {
        let stream = listener.accept().await.unwrap().expect("the same user may connect");
        let session = server::Session::new(host, 1, Arc::new(|_, _| {})).with_gateway(gateway);
        if let Ok(running) = session.serve_with_ct(tokio::io::split(stream), serving).await {
            let _ = running.waiting().await;
        }
    });
    let stream = pipe::connect_named(&name).await.unwrap();
    let agent = ClientConfig::new(capabilities, Implementation::new("test-agent", "1.0").with_title("Test Agent"));
    (agent.serve(tokio::io::split(stream)).await.unwrap(), stop)
}

async fn call(client: &Client, tool: &str, args: Value) -> (bool, String) {
    let Value::Object(args) = args else { unreachable!() };
    let result = client.call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args)).await.unwrap();
    let text = result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n");
    (result.is_error == Some(true), text)
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_list_tools_and_get_clear_errors() {
    let (client, stop) = connect(host(None), "reads").await;
    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().map(|s| s.name.as_str()), Some("quayside"));
    assert!(info.instructions.as_deref().unwrap_or_default().contains("allows them in Quayside"));

    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), super::tools::CORE_TOOLS.len() + 1, "the core tools and load_toolset");
    assert!(tools.iter().any(|t| t.name == "stop_container" && t.annotations.as_ref().and_then(|a| a.destructive_hint) == Some(false)));
    assert!(!client.list_all_resources().await.unwrap().is_empty());
    assert_eq!(client.list_all_prompts().await.unwrap().len(), super::prompts::PROMPTS.len());
    assert!(client.get_prompt(rmcp::model::GetPromptRequestParams::new("no_such_prompt")).await.is_err());

    assert_eq!(call(&client, "list_containers", json!({})).await, (true, "Select a container engine to continue.".to_string()));
    let (failed, text) = call(&client, "inspect", json!({ "kind": "container", "id": "--privileged" })).await;
    assert!(failed && text.contains("can't start with a hyphen"), "{text}");
    let (failed, text) = call(&client, "restart_container", json!({ "container": "web", "signal": "KILL" })).await;
    assert!(failed && text.contains("unknown field `signal`"), "{text}");
    let (failed, text) = call(&client, "get_logs", json!({ "tail": 5 })).await;
    assert!(failed && text.contains("Select a container engine"), "{text}");

    assert!(client.call_tool(CallToolRequestParams::new("format_disk")).await.is_err(), "unknown tools are protocol errors");
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn list_endpoints_checks_its_port_before_asking_the_engine() {
    let (client, stop) = connect(host(None), "endpoints").await;
    assert!(!call(&client, "load_toolset", json!({ "toolsets": ["network"] })).await.0);
    let (failed, text) = call(&client, "list_endpoints", json!({ "port": 0 })).await;
    assert!(failed && text.contains("port runs from 1 to 65535"), "{text}");
    let (failed, text) = call(&client, "list_endpoints", json!({ "port": 70000 })).await;
    assert!(failed && text.contains("arguments aren't valid"), "{text}");
    let (failed, text) = call(&client, "list_endpoints", json!({ "ports": [80] })).await;
    assert!(failed && text.contains("unknown field `ports`"), "{text}");
    assert_eq!(call(&client, "list_endpoints", json!({ "port": 8080 })).await, (true, "Select a container engine to continue.".to_string()));
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn query_logs_takes_the_logs_tabs_language_and_says_where_a_query_is_wrong() {
    let (client, stop) = connect(host(Some(missing_engine())), "query-logs").await;
    assert!(!call(&client, "load_toolset", json!({ "toolsets": ["logs"] })).await.0);
    let (failed, text) = call(&client, "query_logs", json!({ "container": "api", "query": "level>=" })).await;
    assert!(failed && text.contains("The query doesn't read at character 6: Add a value after level>=."), "{text}");
    let (failed, text) = call(&client, "query_logs", json!({ "container": "api", "query": "  " })).await;
    assert!(failed && text.contains("Give a query"), "{text}");
    let (failed, text) = call(&client, "query_logs", json!({ "app": "k8s/shop/web", "query": "timeout" })).await;
    assert!(failed && text.contains("use get_logs"), "{text}");
    let (failed, text) = call(&client, "query_logs", json!({ "container": "api", "app": "shop", "query": "timeout" })).await;
    assert!(failed && text.contains("exactly one of container or app"), "{text}");
    let (failed, text) = call(&client, "query_logs", json!({ "container": "api", "query": "timeout", "tail": -1 })).await;
    assert!(failed && text.contains("arguments aren't valid"), "{text}");
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_models_tools_wait_for_local_models_and_check_their_arguments() {
    let (client, stop) = connect(host(Some(missing_engine())), "models-tools").await;
    let models = super::tools::toolset("models").unwrap();
    assert_eq!(models.tools, ["list_models", "pull_model"]);
    assert!(models.tools.iter().all(|t| super::tools::feature_of(t) == Some(crate::features::FeatureId::LocalModels)));
    if crate::features::enabled(crate::features::FeatureId::LocalModels) {
        assert!(!call(&client, "load_toolset", json!({ "toolsets": ["models"] })).await.0);
        let (failed, text) = call(&client, "pull_model", json!({ "model": "llama3.2:1b", "server": "lm-studio" })).await;
        assert!(failed && text.contains("ollama or model-runner"), "{text}");
        let (failed, text) = call(&client, "pull_model", json!({ "model": "--rm", "server": "ollama" })).await;
        assert!(failed && text.contains("isn't a model name"), "{text}");
    } else {
        let (failed, text) = call(&client, "load_toolset", json!({ "toolsets": ["models"] })).await;
        assert!(failed && text.contains("Local models is off"), "{text}");
        let (failed, text) = call(&client, "pull_model", json!({ "model": "llama3.2:1b", "server": "ollama" })).await;
        assert!(failed && text.contains("Settings > Labs"), "{text}");
    }
    stop.cancel();
}

/// MCP Apps: a host that shows views sees tools point at them and can list and read them; any
/// other host gets the plain catalog, and the same text results either way.
#[tokio::test(flavor = "multi_thread")]
async fn hosts_that_show_views_get_them_and_others_do_not() {
    use rmcp::model::ReadResourceRequestParams;
    let views = |tools: &[rmcp::model::Tool]| {
        tools.iter().filter_map(|t| Some((t.name.to_string(), t.meta.as_ref()?.0["ui"]["resourceUri"].as_str()?.to_string()))).collect::<Vec<_>>()
    };

    let (plain, stop) = connect(host(None), "plain-views").await;
    assert!(views(&plain.list_all_tools().await.unwrap()).is_empty());
    assert!(plain.list_all_resources().await.unwrap().iter().all(|r| !r.uri.starts_with("ui://")));
    let plain_text = call(&plain, "get_container_stats", json!({})).await;
    stop.cancel();

    let mut capabilities = ClientCapabilities::default();
    let Value::Object(settings) = json!({ "mimeTypes": [super::apps::MIME] }) else { unreachable!() };
    capabilities.extensions = Some([(super::apps::EXTENSION.to_string(), settings)].into());
    let (client, stop) = connect_with(host(None), "views", capabilities).await;
    assert_eq!(views(&client.list_all_tools().await.unwrap()).len(), 2, "get_insights and get_app are core tools");
    assert!(!call(&client, "load_toolset", json!({ "toolsets": ["apps", "system"] })).await.0);
    let linked = views(&client.list_all_tools().await.unwrap());
    assert_eq!(linked.len(), 5, "{linked:?}");
    assert!(linked.contains(&("get_container_stats".into(), "ui://quayside/stats".into())));
    let listed = client.list_all_resources().await.unwrap();
    for (_, uri) in &linked {
        assert!(listed.iter().any(|r| &r.uri == uri), "{uri} is listed");
        let read = client.read_resource(ReadResourceRequestParams::new(uri.clone())).await.unwrap();
        let contents = serde_json::to_value(&read.contents[0]).unwrap();
        assert_eq!(contents["mimeType"], super::apps::MIME);
        assert_eq!(contents["_meta"]["ui"]["csp"]["connectDomains"], json!([]));
    }
    assert_eq!(call(&client, "get_container_stats", json!({})).await, plain_text, "text results don't change");
    stop.cancel();
}

/// Agents read Settings > Network: the active engine's row and what new containers get, without
/// the steps only Quayside's Apply shows, and the registry mirrors without Apply's file preview.
#[tokio::test(flavor = "multi_thread")]
async fn agents_read_the_proxy_status() {
    let (client, stop) = connect(host(Some(missing_engine())), "proxy-status").await;
    let (failed, text) = call(&client, "get_proxy_status", json!({})).await;
    assert!(!failed, "{text}");
    let status: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((status["engine"]["engine"].as_str(), status["engine"]["state"].as_str()), (Some("wslc"), Some("unsupported")), "{text}");
    assert!(status["engine"].get("changes").is_none(), "{text}");
    assert_eq!(status["newContainers"]["proxy"], false, "the switches start off");
    assert!(status["fix"].as_str().is_some_and(|f| f.contains("Settings > Network")));
    let mirrors = &status["mirrors"];
    assert_eq!((mirrors["engine"]["engine"].as_str(), mirrors["engine"]["state"].as_str()), (Some("wslc"), Some("unsupported")), "{text}");
    assert!(mirrors["engine"].get("changes").is_none() && mirrors["engine"].get("diff").is_none(), "{text}");
    assert!(mirrors["registries"].is_array() && mirrors["health"].is_array(), "{text}");
    assert!(mirrors["fix"].as_str().is_some_and(|f| f.contains("Settings > Registries > Mirrors")));
    stop.cancel();
}

#[test]
fn the_on_switch_saved_by_0_1_2_still_loads() {
    let settings: super::Settings = crate::persist::fixtures::load("v0.1.2/mcp.json");
    assert!(settings.enabled);
}

/// A folder holding one reviewed Docker sandbox, `web-dev`, handed over with `key` (or not).
fn sandbox_dir(tag: &str, key: Option<&str>) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-mcp-sandbox-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let new = crate::sandbox::NewSandbox::plain(
        "web-dev",
        "ubuntu:24.04",
        Some("runsc"),
        crate::sandbox::egress::Network::Allow { hosts: vec!["github.com".into()] },
        Vec::new(),
    );
    let mut s = crate::sandbox::validate(EngineKind::Docker, new, &[], |_| true, |_| true).unwrap();
    s.approved = Some(crate::sandbox::fingerprint(&s));
    s.handoff = key.map(|k| crate::sandbox::Handoff { key_sha256: crate::sandbox::hash_key(k), agent: "cli".into(), since_ms: 1 });
    crate::sandbox::change(&dir, |list| {
        list.push(s);
        Ok(())
    })
    .unwrap();
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn a_handed_off_agent_gets_its_sandbox_and_nothing_else() {
    let docker = Backend { kind: EngineKind::Docker, exe: std::env::temp_dir().join("quayside-no-such-engine").join("docker.exe"), prefix: Vec::new() };
    let host = host(Some(docker));
    let dir = sandbox_dir("bound", Some("k3y"));
    *host.dir.lock_safe() = dir.clone();
    let id = crate::sandbox::load(&dir)[0].id.clone();

    let name = pipe::test_address("bound");
    let mut listener = pipe::Listener::bind_named(&name).await.unwrap();
    let stop = CancellationToken::new();
    let (served, serving): (Arc<dyn Host>, _) = (host.clone(), stop.clone());
    let bound = super::tools::Bound { id: id.clone(), key: "k3y".into() };
    tokio::spawn(async move {
        let stream = listener.accept().await.unwrap().expect("the same user may connect");
        if let Ok(running) = server::Session::bound_to(served, 1, Arc::new(|_, _| {}), bound).serve_with_ct(tokio::io::split(stream), serving).await {
            let _ = running.waiting().await;
        }
    });
    let stream = pipe::connect_named(&name).await.unwrap();
    let client = ClientConfig::new(ClientCapabilities::default(), Implementation::new("test-agent", "1.0")).serve(tokio::io::split(stream)).await.unwrap();

    assert!(client.peer_info().unwrap().instructions.as_deref().unwrap_or_default().contains("handed you one sandbox"));
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.iter().map(|t| t.name.to_string()).collect::<Vec<_>>(), super::tools::BOUND_TOOLS);
    assert!(tools.iter().all(|t| !t.input_schema.get("properties").unwrap().as_object().unwrap().contains_key("sandbox")), "they name no sandbox");
    assert!(client.list_all_resources().await.unwrap().is_empty() && client.list_all_prompts().await.unwrap().is_empty());
    assert!(client.call_tool(CallToolRequestParams::new("list_containers")).await.is_err(), "nothing outside the sandbox");
    assert!(client.call_tool(CallToolRequestParams::new("list_sandboxes")).await.is_err(), "not even other sandboxes");

    let (failed, text) = call(&client, "get_sandbox", json!({})).await;
    assert!(!failed && text.contains("web-dev") && text.contains("github.com"), "{text}");
    let (failed, text) = call(&client, "get_sandbox", json!({ "sandbox": "other" })).await;
    assert!(failed && text.contains("takes no sandbox argument"), "{text}");

    *host.sandbox_policy.lock_safe() = Level::AllowChanges;
    let (failed, text) = call(&client, "stop_sandbox", json!({})).await;
    assert!(failed, "allowed by the sandbox's policy without asking, then the missing engine CLI fails it: {text}");
    assert!(host.prompts.lock_safe().is_empty(), "allow changes inside the sandbox: no dialog");
    *host.sandbox_policy.lock_safe() = Level::ReadOnly;
    let (failed, text) = call(&client, "stop_sandbox", json!({})).await;
    assert!(failed && text.contains("read only") && text.contains("this sandbox"), "{text}");

    crate::sandbox::change(&dir, |list| {
        list[0].handoff = None;
        Ok(())
    })
    .unwrap();
    let (failed, text) = call(&client, "get_sandbox", json!({})).await;
    assert!(failed && text.contains("revoked"), "revoking takes effect on the next call: {text}");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_agents_name_a_sandbox_and_ask_under_its_scope() {
    let docker = Backend { kind: EngineKind::Docker, exe: std::env::temp_dir().join("quayside-no-such-engine").join("docker.exe"), prefix: Vec::new() };
    let host = host(Some(docker));
    let dir = sandbox_dir("named", None);
    *host.dir.lock_safe() = dir.clone();
    let (client, stop) = connect(host.clone(), "named-sandbox").await;

    let (failed, text) = call(&client, "list_sandboxes", json!({})).await;
    assert!(!failed && text.contains("web-dev") && text.contains("\"reviewed\":true"), "{text}");
    let (failed, text) = call(&client, "stop_sandbox", json!({})).await;
    assert!(failed && text.contains("Name the sandbox"), "{text}");
    let (failed, _) = call(&client, "stop_sandbox", json!({ "sandbox": "web-dev" })).await;
    assert!(failed, "the user declined");
    let prompts = host.prompts.lock_safe().clone();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].title, "Stop the sandbox web-dev?");

    crate::sandbox::change(&dir, |list| {
        list[0].approved = None;
        Ok(())
    })
    .unwrap();
    let (failed, text) = call(&client, "start_sandbox", json!({ "sandbox": "web-dev" })).await;
    assert!(failed && text.contains("hasn't reviewed"), "only the user approves what a sandbox reaches: {text}");
    assert_eq!(host.prompts.lock_safe().len(), 1, "and the agent can't ask its way past that");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn network_doctor_checks_its_target_and_asks_before_it_runs() {
    let docker = Backend { kind: EngineKind::Docker, exe: std::env::temp_dir().join("quayside-no-such-engine").join("docker.exe"), prefix: Vec::new() };
    let host = host(Some(docker));
    let (client, stop) = connect(host.clone(), "doctor").await;
    let (failed, text) = call(&client, "run_network_doctor", json!({ "to": "localhost:8080" })).await;
    assert!(failed && text.contains("the way out of this computer"), "{text}");
    let (failed, text) = call(&client, "run_network_doctor", json!({ "to": "example.com" })).await;
    assert!(failed && text.contains("declined"), "{text}");
    let prompts = host.prompts.lock_safe().clone();
    assert_eq!(prompts.len(), 1, "a target it refuses never reaches the user");
    assert_eq!(prompts[0].title, "Run Network Doctor from a new container to example.com?");
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn actions_wait_for_the_user_and_remember_session_grants() {
    let host = host(Some(missing_engine()));
    let (client, stop) = connect(host.clone(), "actions").await;

    let (failed, text) = call(&client, "pull_image", json!({ "reference": "alpine:3.20" })).await;
    assert!(failed && text.contains("declined"), "{text}");
    {
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].client, "Test Agent");
        assert_eq!(prompts[0].title, "Pull alpine:3.20?");
        assert!(prompts[0].detail.contains("WSL Containers") && !prompts[0].destructive);
    }
    assert!(host.jobs.lock_safe().is_empty(), "nothing ran");

    *host.answer.lock_safe() = Decision::AllowSession;
    let (failed, _) = call(&client, "pull_image", json!({ "reference": "alpine:3.20" })).await;
    assert!(failed, "allowed, then the missing engine CLI fails it");
    assert_eq!(host.prompts.lock_safe().len(), 2);
    {
        let jobs = host.jobs.lock_safe();
        assert!(matches!(&jobs[0], JobEvent::Started { kind: "pull", title, client, .. } if title == "Pull alpine:3.20" && client == "Test Agent"));
        assert!(matches!(jobs.last(), Some(JobEvent::Finished { status: "failed", .. })));
    }

    let _ = call(&client, "pull_image", json!({ "reference": "nginx:1.27" })).await;
    assert_eq!(host.prompts.lock_safe().len(), 2, "allowed for this session: not asked again");

    let (failed, text) = call(&client, "pull_image", json!({ "reference": "nginx; rm -rf /" })).await;
    assert!(failed && text.contains("isn't an image reference"), "{text}");
    assert_eq!(host.prompts.lock_safe().len(), 2, "invalid input never reaches the user");
    stop.cancel();
}

/// One thread, so the policy this test puts in effect holds where the server runs the tools.
#[tokio::test]
async fn registries_the_policy_leaves_out_are_refused_before_the_user_is_asked() {
    let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
    let _windows = crate::org::allow::testing::set(None);
    let host = host(Some(missing_engine()));
    *host.answer.lock_safe() = Decision::AllowSession;
    let (client, stop) = connect(host.clone(), "registries").await;
    for (tool, args) in [("pull_image", json!({ "reference": "redis:7" })), ("run_container", json!({ "image": "redis:7" }))] {
        let (failed, text) = call(&client, tool, args).await;
        assert!(failed && text.contains("Your organization doesn't allow images from docker.io (registries.allow)."), "{tool}: {text}");
        assert!(!text.contains("mcr.microsoft.com"), "a refusal never shows the whole list: {text}");
    }
    assert!(host.prompts.lock_safe().is_empty(), "a refused image never reaches the user");
    assert!(host.jobs.lock_safe().is_empty(), "nothing ran");
    let (failed, text) = call(&client, "check_image_allowed", json!({ "image": "redis:7" })).await;
    assert!(!failed, "{text}");
    let answer: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(answer["allowed"], false);
    assert_eq!(answer["refusal"]["registry"], "docker.io");
    let (_, text) = call(&client, "check_image_allowed", json!({ "image": "mcr.microsoft.com/dotnet/sdk:9.0" })).await;
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["allowed"], true);
    stop.cancel();
}

/// An agent working in a git worktree names a folder in it, and start_app starts that worktree's
/// stack under a name and ports of its own, never the main checkout's app.
#[tokio::test(flavor = "multi_thread")]
async fn start_app_with_a_path_in_a_worktree_starts_its_stack() {
    use crate::stacks::git::testing::{fake_repo, temp};
    let root = temp("mcp-start");
    fake_repo(&root, &[("feature-cart", "ref: refs/heads/feature/cart")]);
    let tree = root.join("wt").join("feature-cart");
    std::fs::write(tree.join("compose.yaml"), "name: shop\nservices:\n  web:\n    image: nginx:1.29-alpine\n    ports: [\"8080:80\"]\n").unwrap();
    let host = host(Some(missing_engine()));
    *host.dir.lock_safe() = root.join("data");
    *host.stacks.lock_safe() = true;
    let (client, stop) = connect(host.clone(), "stack-start").await;

    // A folder deep in the worktree finds the compose file at its top.
    let (failed, text) = call(&client, "start_app", json!({ "app": tree.join("deploy").to_string_lossy() })).await;
    assert!(failed && text.contains("declined"), "{text}");
    {
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts[0].title, "Start shop-feature-cart?");
        let detail = &prompts[0].detail;
        assert!(detail.contains("the stack for the worktree feature/cart of shop") && detail.contains("web on 127.0.0.1:4"), "{detail}");
    }
    assert!(crate::stacks::recorded(&root.join("data")).is_empty(), "nothing is kept until the user allows it");

    // Off, the same folder is the app its file names, and the agent's user hears why.
    *host.stacks.lock_safe() = false;
    let (failed, _) = call(&client, "start_app", json!({ "app": tree.to_string_lossy() })).await;
    assert!(failed);
    {
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts[1].title, "Start shop?");
        assert!(prompts[1].detail.contains("Parallel stacks is off"), "{}", prompts[1].detail);
    }

    // A relative path, or a folder with no compose file up to its worktree's top, never reaches the user.
    let (failed, text) = call(&client, "start_app", json!({ "app": "wt/feature-cart" })).await;
    assert!(failed && text.contains("Give a full path"), "{text}");
    std::fs::remove_file(tree.join("compose.yaml")).unwrap();
    let (failed, text) = call(&client, "start_app", json!({ "app": tree.join("deploy").to_string_lossy() })).await;
    assert!(failed && text.contains("There's no compose.yaml"), "{text}");
    assert_eq!(host.prompts.lock_safe().len(), 2);
    stop.cancel();
    let _ = std::fs::remove_dir_all(&root);
}

/// A compose file an agent may have written can reach past its containers: the prompt lists each
/// setting, and it asks every time, even where the user's policy allows changes.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_reaches_this_computer_asks_every_time() {
    let dir = std::env::temp_dir().join(format!("quayside-mcp-reach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = dir.join("app");
    std::fs::create_dir_all(&app).unwrap();
    let file = app.join("compose.yaml");
    std::fs::write(
        &file,
        "name: probe\nservices:\n  tool:\n    image: alpine:3.21\n    privileged: true\n    volumes: [\"../keys:/keys\", \"./data:/data\"]\n",
    )
    .unwrap();
    let host = host(Some(missing_engine()));
    *host.policy.lock_safe() = Level::AllowChanges;
    *host.answer.lock_safe() = Decision::AllowSession;
    let (client, stop) = connect(host.clone(), "reach").await;
    for round in 1..=2 {
        let (failed, text) = call(&client, "start_app", json!({ "app": app.to_string_lossy() })).await;
        assert!(failed, "allowed, then the missing engine fails it: {text}");
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts.len(), round, "asked again: allowing it for the session doesn't cover it");
        let asked = prompts.last().unwrap();
        assert_eq!(asked.host.len(), 2, "{:?}", asked.host);
        assert!(asked.host[0].starts_with("tool runs privileged"), "{:?}", asked.host);
        assert!(asked.host[1].starts_with("tool mounts") && asked.host[1].contains("keys, outside the app's folder"), "{:?}", asked.host);
    }
    std::fs::write(&file, "name: probe\nservices:\n  web:\n    image: nginx\n    volumes: [\"./data:/data\"]\n").unwrap();
    let (failed, _) = call(&client, "start_app", json!({ "app": app.to_string_lossy() })).await;
    assert!(failed, "the missing engine fails it");
    assert_eq!(host.prompts.lock_safe().len(), 2, "an ordinary start runs under Allow Changes without asking");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

crate::live::on_every_engine!(agents_cant_play_yaml_that_reaches_past_its_containers);

/// A device an agent gives a container reaches past it: an attached one asks every time, even
/// under Allow Changes and after Allow for This Session, and a disk, memory or a whole bus is
/// refused before the user is asked. Stand-in devices: nothing touches real hardware.
#[tokio::test(flavor = "multi_thread")]
async fn devices_ask_every_time_and_only_attached_usb_ones_pass() {
    use crate::usb::{Node, nodes::NodeKind};
    let host = host(Some(missing_engine()));
    let serial = Node { path: "/dev/ttyACM0".into(), kind: NodeKind::Serial, by_id: Some("/dev/serial/by-id/usb-Arduino_Uno-if00".into()) };
    *host.usb.lock_safe() = Some(vec![(serial, "Arduino Uno".into())]);
    *host.policy.lock_safe() = Level::AllowChanges;
    *host.answer.lock_safe() = Decision::AllowSession;
    // A tag of its own: cli/tests.rs serves "devices" in the same test binary.
    let (client, stop) = connect(host.clone(), "mcp-devices").await;
    for refused in ["/dev/sda", "/dev/mem", "/dev/bus/usb", "/dev/nvme0n1"] {
        let (failed, text) = call(&client, "run_container", json!({ "image": "alpine", "devices": [refused] })).await;
        assert!(failed && text.contains(&format!("{refused} isn't a USB device attached now")), "{text}");
    }
    assert!(host.prompts.lock_safe().is_empty(), "refused before the user is asked");
    for round in 1..=2 {
        let (failed, text) = call(&client, "run_container", json!({ "image": "alpine", "devices": ["/dev/ttyACM0"] })).await;
        assert!(failed, "allowed, then the missing engine fails it: {text}");
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts.len(), round, "asked every time: neither Allow Changes nor Allow for This Session answers for it");
        assert_eq!(prompts.last().unwrap().host, ["The container gets Arduino Uno at /dev/ttyACM0 and can talk to the device directly."]);
    }
    stop.cancel();
}

/// Live: play_kube refuses YAML that reaches past its containers, naming each setting, before the
/// user is asked or anything is made, even where changes are allowed. Other engines refuse it as
/// Podman's alone.
async fn agents_cant_play_yaml_that_reaches_past_its_containers(b: Backend) {
    let kind = b.kind;
    let host = host(Some(b.clone()));
    *host.policy.lock_safe() = Level::AllowChanges;
    *host.answer.lock_safe() = Decision::Allow;
    let (client, stop) = connect(host.clone(), &format!("live-reach-{kind:?}")).await;
    assert!(!call(&client, "load_toolset", json!({ "toolsets": ["podman"] })).await.0);
    let (reach, review): (&str, &str) = (&crate::live::named("reach"), &crate::live::named("review"));
    let yaml = format!(
        "kind: Pod\nmetadata: {{name: {reach}}}\nspec:\n  hostNetwork: true\n  volumes:\n    - name: root\n      hostPath: {{path: /}}\n  containers:\n    - name: tool\n      image: docker.io/library/alpine:3.21\n      securityContext: {{privileged: true, capabilities: {{add: [SYS_ADMIN]}}}}\n      ports: [{{containerPort: 80, hostPort: 18799}}]\n"
    );
    let (failed, text) = call(&client, "play_kube", json!({ "yaml": yaml })).await;
    assert!(failed, "{text}");
    if kind == EngineKind::Podman {
        for said in [
            "Agents can't play YAML that reaches past its containers",
            &format!("Pod {reach} sets hostNetwork: true"),
            "mounts the host folder / as root (hostPath)",
            "sets privileged: true",
            "adds the capabilities SYS_ADMIN",
            "publishes host port 18799 on every address",
        ] {
            assert!(text.contains(said), "missing {said:?} in: {text}");
        }
        assert!(!b.pods().await.unwrap().iter().any(|p| p.name == reach), "nothing was made");
    }
    // What security review 5 played past the check: other cases, a merge key, a claim binding the
    // host's root, a device asked for as a resource, and the annotations Podman acts on.
    let yaml = format!(
        "kind: Pod\nmetadata:\n  name: {review}\n  annotations: {{io.podman.annotations.volumes-from/tool: other, container.apparmor.security.beta.kubernetes.io/tool: unconfined}}\nspec:\n  base: &b {{securityContext: {{Privileged: true}}}}\n  HostPID: true\n  containers:\n    - {{<<: *b, name: tool, image: docker.io/library/alpine:3.21, resources: {{limits: {{podman.io/device=/dev/sda: 1}}}}}}\n---\nkind: PersistentVolumeClaim\nmetadata:\n  name: {review}\n  annotations: {{volume.podman.io/type: none, volume.podman.io/device: /, volume.podman.io/mount-options: bind}}\n"
    );
    let (failed, text) = call(&client, "play_kube", json!({ "yaml": yaml })).await;
    assert!(failed, "{text}");
    if kind == EngineKind::Podman {
        for said in [
            "Agents can't play YAML that reaches past its containers",
            "sets hostPID: true",
            &format!("Container tool in Pod {review} sets privileged: true"),
            "gets the host's device /dev/sda",
            "io.podman.annotations.volumes-from/tool",
            "container.apparmor.security.beta.kubernetes.io/tool: unconfined",
            "volume.podman.io/device: /",
            "volume.podman.io/mount-options: bind",
        ] {
            assert!(text.contains(said), "missing {said:?} in: {text}");
        }
        assert!(!b.pods().await.unwrap().iter().any(|p| p.name == review), "nothing was made");
        assert!(!b.volumes().await.unwrap().iter().any(|v| v.name == review), "no volume either");
    }
    assert!(host.prompts.lock_safe().is_empty(), "refused before the user is asked: {text}");
    assert!(host.jobs.lock_safe().is_empty(), "nothing ran");
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_can_undo_their_file_edits_after_asking() {
    let host = host(Some(missing_engine()));
    let context = std::env::temp_dir().join(format!("quayside-mcp-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&context);
    std::fs::create_dir_all(&context).unwrap();
    std::fs::write(context.join("Dockerfile"), "FROM alpine:3.20\n").unwrap();
    let spec = crate::engine::build::BuildSpec { context: context.to_string_lossy().into(), ..Default::default() };
    let id = format!("undo-{}", std::process::id());
    crate::builds::BuildLog::start(&host.data_dir(), &id, EngineKind::Wslc, &spec).unwrap();
    let (client, stop) = connect(host.clone(), "undo").await;

    let (failed, text) = call(&client, "undo_app_file_edit", json!({ "build": id, "path": "Dockerfile" })).await;
    assert!(failed && text.contains("no change to Dockerfile"), "{text}");
    let (failed, text) = call(&client, "undo_app_file_edit", json!({ "build": id, "path": "Dockerfile", "edits": [] })).await;
    assert!(failed && text.contains("unknown field `edits`"), "{text}");

    *host.answer.lock_safe() = Decision::Allow;
    let edit = json!({ "build": id, "path": "Dockerfile", "edits": [{ "find": "FROM alpine:3.20", "replace": "FROM alpine:3.21" }] });
    let (failed, text) = call(&client, "edit_app_file", edit).await;
    assert!(!failed && text.contains("undo_app_file_edit"), "{text}");

    *host.answer.lock_safe() = Decision::Deny;
    let (failed, text) = call(&client, "undo_app_file_edit", json!({ "build": id, "path": "Dockerfile" })).await;
    assert!(failed && text.contains("declined"), "{text}");
    assert_eq!(std::fs::read_to_string(context.join("Dockerfile")).unwrap(), "FROM alpine:3.21\n", "declined: nothing changed");
    {
        let prompts = host.prompts.lock_safe();
        let asked = prompts.last().unwrap();
        assert!(asked.title == "Undo the change to Dockerfile?" && asked.destructive && asked.detail.contains("Test Agent"), "{asked:?}");
        assert!(asked.diff.as_ref().is_some_and(|d| d.iter().any(|l| l.text.contains("alpine:3.20"))));
    }

    *host.answer.lock_safe() = Decision::Allow;
    let (failed, text) = call(&client, "undo_app_file_edit", json!({ "build": id, "path": "Dockerfile" })).await;
    assert!(!failed, "{text}");
    assert_eq!(std::fs::read_to_string(context.join("Dockerfile")).unwrap(), "FROM alpine:3.20\n");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&context);
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_draft_container_files_and_write_them_after_the_user_sees_each_diff() {
    let dir = std::env::temp_dir().join(format!("quayside-mcp-craft-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/containerize/node");
    std::fs::create_dir_all(dir.join("public")).unwrap();
    for file in ["package.json", "package-lock.json", "server.js", "public/index.html"] {
        std::fs::copy(sample.join(file), dir.join(file)).unwrap();
    }
    let host = host(Some(missing_engine()));
    let data = dir.with_extension("data");
    let _ = std::fs::remove_dir_all(&data);
    *host.dir.lock_safe() = data.clone();
    let (client, stop) = connect(host.clone(), "craft").await;
    assert!(!call(&client, "load_toolset", json!({ "toolsets": ["craft"] })).await.0);
    let folder = dir.to_string_lossy().to_string();

    let (failed, text) = call(&client, "propose_container_files", json!({ "folder": folder })).await;
    assert!(!failed && text.contains("\"stack\":\"node\"") && text.contains("FROM node:26-slim"), "{text}");
    assert!(!dir.join("Dockerfile").exists(), "proposing writes nothing");
    let (failed, text) = call(&client, "propose_container_files", json!({ "folder": "relative/shop" })).await;
    assert!(failed && text.contains("full path"), "{text}");

    let (failed, text) = call(&client, "write_container_files", json!({ "folder": folder })).await;
    assert!(failed && text.contains("declined"), "{text}");
    assert!(!dir.join("Dockerfile").exists(), "declined: nothing written");
    {
        let prompts = host.prompts.lock_safe();
        let asked = prompts.last().unwrap();
        assert_eq!(asked.files.iter().map(|f| f.created).collect::<Vec<_>>(), [true, true, true]);
        assert!(!asked.destructive, "creating files can be allowed for the session");
    }

    *host.answer.lock_safe() = Decision::Allow;
    let (failed, text) = call(&client, "write_container_files", json!({ "folder": folder })).await;
    assert!(!failed && text.contains("Wrote Dockerfile, .dockerignore, compose.yaml"), "{text}");
    assert!(dir.join("compose.yaml").is_file());

    // A file the user changed stays unless the agent asks to replace it, and replacing always asks.
    std::fs::write(dir.join("Dockerfile"), "FROM node:20\nCMD node server.js\n").unwrap();
    let (failed, text) = call(&client, "write_container_files", json!({ "folder": folder })).await;
    assert!(!failed && text.contains("which differs from the draft. Nothing was written"), "{text}");
    let (failed, text) = call(&client, "write_container_files", json!({ "folder": folder, "overwrite": true })).await;
    assert!(!failed, "{text}");
    {
        let prompts = host.prompts.lock_safe();
        let asked = prompts.last().unwrap();
        assert!(asked.destructive && asked.files.len() == 1 && !asked.files[0].created, "{asked:?}");
    }
    assert!(std::fs::read_to_string(dir.join("Dockerfile")).unwrap().contains("FROM node:26-slim\nWORKDIR /app"));

    // Every file it wrote is in Recent file changes, and undoing the replacement brings the user's back.
    assert_eq!(host.data_dir(), data);
    let edits = super::undo::list(&data);
    let made: Vec<(&str, bool)> = edits.iter().map(|e| (e.edit.shown.as_str(), e.edit.created)).collect();
    assert_eq!(made, [("Dockerfile", false), ("compose.yaml", true), (".dockerignore", true), ("Dockerfile", true)], "newest first");
    assert!(edits.iter().all(|e| e.edit.client == "Test Agent" && e.edit.build.is_none()), "{edits:?}");
    super::undo::undo(&data, &edits[0].edit.id).unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("Dockerfile")).unwrap(), "FROM node:20\nCMD node server.js\n");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&data);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_policy_answers_for_the_user_except_on_deletes() {
    let host = host(Some(Backend { kind: EngineKind::Docker, ..missing_engine() }));
    let (client, stop) = connect(host.clone(), "policy").await;
    let started = || host.jobs.lock_safe().iter().filter(|j| matches!(j, JobEvent::Started { .. })).count();

    *host.policy.lock_safe() = Level::AllowChanges;
    let (failed, _) = call(&client, "pull_image", json!({ "reference": "alpine:3.20" })).await;
    assert!(failed, "allowed by the policy, then the missing engine CLI fails it");
    assert!(host.prompts.lock_safe().is_empty(), "changes don't ask");
    assert_eq!(started(), 1);
    let (failed, text) = call(&client, "prune_build_cache", json!({})).await;
    assert!(failed && text.contains("declined"), "{text}");
    assert_eq!(host.prompts.lock_safe().len(), 1, "deleting still asks");

    *host.policy.lock_safe() = Level::Ask;
    *host.answer.lock_safe() = Decision::AllowSession;
    let _ = call(&client, "pull_image", json!({ "reference": "alpine:3.20" })).await;
    assert_eq!((host.prompts.lock_safe().len(), started()), (2, 2), "Ask first asks");

    *host.policy.lock_safe() = Level::ReadOnly;
    for (tool, args) in [("pull_image", json!({ "reference": "alpine:3.20" })), ("prune_build_cache", json!({}))] {
        let (failed, text) = call(&client, tool, args).await;
        assert!(failed && text.contains("set Docker Engine to read only") && text.contains("Don't try again"), "{text}");
    }
    assert_eq!((host.prompts.lock_safe().len(), started()), (2, 2), "read only refuses without asking, even what the session allowed");
    stop.cancel();
}

/// Renaming and committing check what the engine can do and what they were given before the
/// engine or the user is asked.
#[tokio::test(flavor = "multi_thread")]
async fn container_changes_check_their_input_before_asking() {
    let wslc = host(Some(missing_engine()));
    let (client, stop) = connect(wslc.clone(), "container-ops").await;
    let (failed, text) = call(&client, "load_toolset", json!({ "toolsets": ["containers"] })).await;
    assert!(!failed && text.contains("rename_container") && text.contains("commit_container"), "{text}");
    for (tool, args, says) in [
        ("rename_container", json!({ "container": "web", "name": "web old" }), "letters, numbers"),
        ("rename_container", json!({ "container": "--rm", "name": "web-old" }), "can't start with a hyphen"),
        ("commit_container", json!({ "container": "web", "image": "Web:debug" }), "lowercase"),
        ("commit_container", json!({ "container": "web", "image": "web:debug", "message": "\u{7}" }), "control characters"),
        ("commit_container", json!({ "container": "web", "image": "web:debug", "squash": true }), "unknown field `squash`"),
    ] {
        let (failed, text) = call(&client, tool, args).await;
        assert!(failed && text.contains(says), "{tool}: {text}");
    }
    stop.cancel();

    let apple = host(Some(Backend { kind: EngineKind::Apple, ..missing_engine() }));
    let (client, stop) = connect(apple.clone(), "container-ops-apple").await;
    let (failed, text) = call(&client, "rename_container", json!({ "container": "web", "name": "web-old" })).await;
    assert!(failed && text.contains("use their name as their ID"), "{text}");
    let (failed, text) = call(&client, "commit_container", json!({ "container": "web", "image": "web:debug", "author": "Ana" })).await;
    assert!(failed && text.contains("no message or author"), "{text}");
    assert!(wslc.prompts.lock_safe().is_empty() && apple.prompts.lock_safe().is_empty(), "nothing reached the user");
    assert!(wslc.jobs.lock_safe().is_empty() && apple.jobs.lock_safe().is_empty(), "nothing ran");
    stop.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_save_app_notes_after_asking_and_see_who_saved_them() {
    let host = host(None);
    let (client, stop) = connect(host.clone(), "notes").await;
    let app = format!("k8s/notes-{}/shop", std::process::id());

    let (failed, text) = call(&client, "add_app_note", json!({ "app": "shop", "text": "slow" })).await;
    assert!(failed && text.contains("Select a container engine"), "a Compose app's notes are per engine: {text}");
    let (failed, text) = call(&client, "get_app_notes", json!({ "app": app, "limit": 3 })).await;
    assert!(failed && text.contains("unknown field `limit`"), "{text}");
    let (failed, text) = call(&client, "add_app_note", json!({ "app": app, "text": "ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD" })).await;
    assert!(failed && text.contains("mostly a secret"), "{text}");
    assert!(host.prompts.lock_safe().is_empty(), "invalid notes never reach the user");

    let (failed, text) = call(&client, "add_app_note", json!({ "app": app, "text": "db takes 40 s to start; DB_PASSWORD=hunter2" })).await;
    assert!(failed && text.contains("declined"), "{text}");
    {
        let prompts = host.prompts.lock_safe();
        assert_eq!(prompts[0].title, format!("Save a note about {app}?"));
        assert!(
            prompts[0].detail.ends_with("db takes 40 s to start; DB_PASSWORD=[redacted]") && !prompts[0].destructive,
            "the exact note, masked: {:?}",
            prompts[0]
        );
    }
    assert_eq!(call(&client, "get_app_notes", json!({ "app": app })).await.1, json!({ "app": app, "notes": [] }).to_string());

    *host.answer.lock_safe() = Decision::Allow;
    let (failed, text) = call(&client, "add_app_note", json!({ "app": app, "text": "db takes 40 s to start" })).await;
    assert!(!failed, "{text}");
    let (_, text) = call(&client, "get_app_notes", json!({ "app": app })).await;
    let notes: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((notes["notes"][0]["text"].as_str(), notes["notes"][0]["by"].as_str()), (Some("db takes 40 s to start"), Some("Test Agent")));
    let id = notes["notes"][0]["id"].as_str().unwrap();
    crate::notes::remove(&host.data_dir(), None, &app, id).unwrap();
    stop.cancel();
}

/// The whole path an agent uses: `quayside mcp` (the real GUI-subsystem executable) on stdio,
/// relaying over the real debug pipe to a server in this process. Skips itself when the debug
/// executable hasn't been built or a debug Quayside already owns the pipe.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs target/debug/quayside.exe mcp; build first, with no debug Quayside running"]
async fn quayside_mcp_relays_stdio_to_the_app() {
    let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("debug").join(if cfg!(windows) { "quayside.exe" } else { "quayside" });
    if !exe.exists() {
        eprintln!("skipped: build {} first", exe.display());
        return;
    }
    let Ok(mut listener) = pipe::Listener::bind().await else {
        eprintln!("skipped: a debug Quayside is already listening");
        return;
    };
    let host = host(Some(missing_engine()));
    let served: Arc<dyn Host> = host.clone();
    tokio::spawn(async move {
        let stream = listener.accept().await.unwrap().expect("the same user may connect");
        if let Ok(running) = server::Session::new(served, 1, Arc::new(|_, _| {})).serve(tokio::io::split(stream)).await {
            let _ = running.waiting().await;
        }
    });

    let mut relay = tokio::process::Command::new(&exe)
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let transport = (relay.stdout.take().unwrap(), relay.stdin.take().unwrap());
    let agent = ClientConfig::new(ClientCapabilities::default(), Implementation::new("relay-agent", "1.0"));
    let client = agent.serve(transport).await.unwrap();
    assert_eq!(client.list_all_tools().await.unwrap().len(), super::tools::CORE_TOOLS.len() + 1);
    let (failed, text) = call(&client, "pull_image", json!({ "reference": "alpine:3.20" })).await;
    assert!(failed && text.contains("declined"), "{text}");
    assert_eq!(host.prompts.lock_safe()[0].client, "relay-agent");
    drop(client);
    let status = tokio::time::timeout(std::time::Duration::from_secs(10), relay.wait()).await.unwrap().unwrap();
    assert!(status.success(), "the relay exits cleanly when the agent closes stdin");
}

/// Every connected agent, and Quayside's own assistant, pays for the listed catalog on each turn.
/// An agent starts with the core tools and load_toolset, so that's the budget that matters most;
/// the full catalog (`--all-tools`, or every toolset loaded) has its own. Raise either only on
/// purpose, and trim descriptions first.
#[test]
fn the_catalog_stays_within_its_budget() {
    let prompts = serde_json::to_string(&super::prompts::catalog()).unwrap().len();
    let core = serde_json::to_string(&super::tools::listed_catalog(&[])).unwrap().len();
    assert!(core + prompts <= CORE_BUDGET, "the core tools/list and prompts/list are {} bytes, over the {CORE_BUDGET}-byte budget", core + prompts);
    let tools = serde_json::to_string(&super::tools::catalog()).unwrap().len();
    assert!(tools + prompts <= CATALOG_BUDGET, "tools/list and prompts/list are {} bytes, over the {CATALOG_BUDGET}-byte budget", tools + prompts);
}

/// 13,000 since toolsets (11.6 KB then): the core tools, load_toolset and the prompts.
const CORE_BUDGET: usize = 13_000;

/// What loading one toolset adds to an agent's tools/list. An agent pays for a toolset only once it
/// loads it, but then pays for all of it. 10,000 when it was set, with apps (9.8 KB) and images
/// (9.2 KB) the largest: a feature whose tools would push a toolset over gets a toolset of its own.
#[test]
fn each_toolset_stays_within_its_budget() {
    let all = super::tools::catalog();
    let over: Vec<String> = super::tools::TOOLSETS
        .iter()
        .map(|set| {
            let tools: Vec<_> = all.iter().filter(|t| set.tools.contains(&t.name.as_ref())).collect();
            (set.name, serde_json::to_string(&tools).unwrap().len())
        })
        .filter(|(_, bytes)| *bytes > TOOLSET_BUDGET)
        .map(|(name, bytes)| format!("{name} {bytes}"))
        .collect();
    assert!(over.is_empty(), "toolsets over the {TOOLSET_BUDGET}-byte budget: {}", over.join(", "));
}

const TOOLSET_BUDGET: usize = 10_000;

/// The full catalog, every toolset loaded. 85,000 for the rest of the strategic backlog
/// (docs/backlog.md), whose features each bring a toolset of their own: 59.5 KB with half of them in,
/// against 60,000 set for all of them at 42.4 KB. An agent pays for a toolset only once it loads it,
/// so the core budget above and the toolset budget stay the tight ones. Fit a new toolset by trimming
/// its own descriptions, never another feature's. History: 60,000 for the strategic backlog; 42,500
/// for the templates toolset; 41,500 for list_endpoints; 41,000 for check_dockerfile and
/// get_image_readiness; 40,000 for the five sandbox tools.
const CATALOG_BUDGET: usize = 85_000;

#[test]
fn every_tool_is_core_or_in_exactly_one_toolset() {
    use super::tools::{CORE_TOOLS, SPECS, TOOLSETS};
    for spec in SPECS {
        let homes = usize::from(CORE_TOOLS.contains(&spec.name)) + TOOLSETS.iter().filter(|t| t.tools.contains(&spec.name)).count();
        assert_eq!(homes, 1, "{}", spec.name);
    }
    for name in CORE_TOOLS.iter().chain(TOOLSETS.iter().flat_map(|t| t.tools.iter())) {
        assert!(super::tools::spec(name).is_some(), "{name} is a tool");
    }
    for prompt in super::prompts::PROMPTS {
        assert!(prompt.toolsets.iter().all(|t| super::tools::toolset(t).is_some()), "{}", prompt.name);
    }
}

/// An agent that remembers when its list changed, as VS Code and the Copilot CLI do.
#[derive(Clone, Default)]
struct Listening(Arc<std::sync::atomic::AtomicUsize>);

impl rmcp::ClientHandler for Listening {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("listening-agent", "1.0"))
    }

    async fn on_tool_list_changed(&self, _context: rmcp::service::NotificationContext<rmcp::RoleClient>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn load_toolset_lists_a_group_and_says_the_list_changed() {
    let name = pipe::test_address("toolsets");
    let mut listener = pipe::Listener::bind_named(&name).await.unwrap();
    let stop = CancellationToken::new();
    let served: Arc<dyn Host> = host(Some(missing_engine()));
    let serving = stop.clone();
    tokio::spawn(async move {
        let stream = listener.accept().await.unwrap().expect("the same user may connect");
        if let Ok(running) = server::Session::new(served, 1, Arc::new(|_, _| {})).serve_with_ct(tokio::io::split(stream), serving).await {
            let _ = running.waiting().await;
        }
    });
    let agent = Listening::default();
    let changes = agent.0.clone();
    let client = agent.serve(tokio::io::split(pipe::connect_named(&name).await.unwrap())).await.unwrap();
    let names = |tools: Vec<rmcp::model::Tool>| tools.into_iter().map(|t| t.name.to_string()).collect::<Vec<_>>();

    assert!(!names(client.list_all_tools().await.unwrap()).contains(&"list_images".to_string()));
    let (failed, text) = call_any(&client, "load_toolset", json!({ "toolsets": ["disks"] })).await;
    assert!(failed && text.contains("no toolset named disks") && text.contains("images"), "{text}");

    let (failed, text) = call_any(&client, "load_toolset", json!({ "toolsets": ["images"] })).await;
    assert!(!failed, "{text}");
    let reply: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(reply["loaded"], json!(["images"]));
    assert!(
        reply["tools"].as_array().unwrap().iter().any(|t| t["name"] == "list_images" && t["inputSchema"]["type"] == "object"),
        "the reply carries the tools for agents that don't refresh"
    );
    let listed = names(client.list_all_tools().await.unwrap());
    assert!(listed.contains(&"list_images".to_string()) && listed.contains(&"load_toolset".to_string()) && !listed.contains(&"list_builds".to_string()));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1);

    assert!(!call_any(&client, "load_toolset", json!({ "toolsets": ["images"] })).await.0);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1, "loading it again changes nothing");

    let (failed, text) = call_any(&client, "list_builds", json!({})).await;
    assert!(!failed || !text.contains("no tool named"), "a known tool runs whether it's listed or not: {text}");

    let _ = client.get_prompt(rmcp::model::GetPromptRequestParams::new("free_space")).await;
    // Every toolset with something to offer now: a Labs feature's waits until it's on.
    for set in super::tools::TOOLSETS.iter().filter(|t| t.name != "images" && t.tools.iter().any(|tool| super::tools::open(tool))).map(|t| t.name) {
        assert!(!call_any(&client, "load_toolset", json!({ "toolsets": [set] })).await.0);
    }
    let listed = names(client.list_all_tools().await.unwrap());
    let open = super::tools::SPECS.iter().filter(|s| super::tools::open(s.name)).count();
    assert_eq!(listed.len(), open, "every toolset loaded lists every tool its Labs flag allows, and load_toolset goes away");
    if !crate::features::enabled(crate::features::FeatureId::ChangeTimeline) {
        assert!(!listed.contains(&"get_timeline".to_string()), "a Labs feature's tools stay out while it's off");
        let (failed, text) = call_any(&client, "load_toolset", json!({ "toolsets": ["timeline"] })).await;
        assert!(failed && text.contains("Change timeline is off"), "{text}");
        let (failed, text) = call_any(&client, "get_timeline", json!({ "app": "shop" })).await;
        assert!(failed && text.contains("Settings > Labs"), "and refuse a call that names one anyway: {text}");
    }
    stop.cancel();
}

/// A Quayside extension's tools are its own toolset, listed while it's installed and on, and
/// refused while the Labs flag is off, even when an agent names one.
#[tokio::test(flavor = "multi_thread")]
async fn extension_tools_wait_for_their_labs_flag() {
    let (client, stop) = connect(host(Some(missing_engine())), "ext-tools").await;
    if !crate::extensions::quayside::enabled() {
        let listed: Vec<String> = client.list_all_tools().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
        assert!(!listed.iter().any(|t| t.starts_with("ext_")), "{listed:?}");
        let (failed, text) = call_any(&client, "ext_hello_count_containers", json!({})).await;
        assert!(failed && text.contains("Quayside extensions is off") && text.contains("Settings > Labs"), "{text}");
        let (failed, text) = call_any(&client, "load_toolset", json!({ "toolsets": ["hello"] })).await;
        assert!(failed && text.contains("no toolset named hello"), "{text}");
    }
    stop.cancel();
}

async fn call_any<S: rmcp::service::Service<rmcp::RoleClient>>(
    client: &rmcp::service::RunningService<rmcp::RoleClient, S>,
    tool: &str,
    args: Value,
) -> (bool, String) {
    let Value::Object(args) = args else { unreachable!() };
    let result = client.call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args)).await.unwrap();
    let text = result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n");
    (result.is_error == Some(true), text)
}

/// Tokio gives a runtime thread 2 MiB of stack, and a debug build gives every temporary of every
/// branch a slot in its function's frame. When `dispatch` awaited each tool in place, a call that
/// stopped at its arguments needed 1.6 MiB of it. Built and boxed one at a time, it needs under
/// 100 KiB; a tool whose future is built in `dispatch`'s frame again fails here first.
#[test]
fn a_tool_call_leaves_a_runtime_thread_most_of_its_stack() {
    std::thread::Builder::new()
        .name("a tool call in 256 KiB of stack".into())
        .stack_size(256 << 10)
        .spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let ctx = super::tools::Ctx {
                host: host(None),
                session: 1,
                client: "test".into(),
                grants: Arc::default(),
                progress: Arc::new(|_| Box::pin(async {})),
                bound: None,
            };
            let outcome = runtime.block_on(super::tools::call(&ctx, "inspect", json!({ "bogus": true }).as_object().cloned()));
            assert!(matches!(&outcome.result, Err(e) if e.contains("aren't valid")), "{:?}", outcome.result);
        })
        .unwrap()
        .join()
        .unwrap();
}

// ───────────── The MCP gateway ─────────────

/// A host whose gateway has one server, `name`, that runs in this process once it's called.
fn with_gateway(tag: &str, name: &str, levels: &[(&str, ToolLevel)]) -> (Arc<FakeHost>, Arc<InProcess>, std::path::PathBuf) {
    let dir = gateway_tests::dir(tag);
    let launch = Arc::new(InProcess::default());
    gateway_tests::added(&dir, name, levels);
    let host = host(None);
    *host.gateway.lock_safe() = Some(crate::gateway::Gateway::for_tests(dir.clone(), launch.clone()));
    (host, launch, dir)
}

/// The flight record's tool calls for a gateway server: tool, whether it worked, and how it was allowed.
fn recorded_calls(dir: &std::path::Path, name: &str) -> Vec<(String, bool, Option<String>)> {
    let server = crate::gateway::load(dir).into_iter().find(|s| s.name == name).unwrap();
    crate::sandbox::flight::read(dir, server.record_id())
        .into_iter()
        .filter_map(|e| match e {
            crate::sandbox::flight::Event::Tool { tool, ok, consent, .. } => Some((tool, ok, consent)),
            _ => None,
        })
        .collect()
}

fn tool_names(tools: Vec<rmcp::model::Tool>) -> Vec<String> {
    tools.into_iter().map(|t| t.name.to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_connection_offers_each_server_as_a_toolset_of_its_own() {
    let (host, launch, dir) = with_gateway("offers", "everything", &[("wipe", ToolLevel::Off)]);

    let (plain, stop_plain) = connect(host.clone(), "gateway-plain").await;
    assert!(!tool_names(plain.list_all_tools().await.unwrap()).iter().any(|n| n.contains('.')));
    let (failed, text) = call(&plain, "load_toolset", json!({ "toolsets": ["everything"] })).await;
    assert!(failed && text.contains("no toolset named everything"), "without --gateway the servers aren't offered: {text}");
    assert!(plain.call_tool(CallToolRequestParams::new("everything.echo")).await.is_err(), "nor are their tools");
    stop_plain.cancel();

    let (client, stop) = connect_session(host.clone(), "gateway-offers", ClientCapabilities::default(), true).await;
    assert!(client.peer_info().unwrap().instructions.as_deref().unwrap_or_default().contains("<server>.<tool>"));
    let listed = client.list_all_tools().await.unwrap();
    let load = listed.iter().find(|t| t.name == "load_toolset").unwrap();
    assert!(load.description.as_deref().unwrap_or_default().contains("everything: Test, MCP server"), "{:?}", load.description);
    assert!(serde_json::to_string(&load.input_schema).unwrap().contains("\"everything\""), "and takes its name");
    assert_eq!(listed.len(), super::tools::CORE_TOOLS.len() + 1, "a server's tools wait until its toolset loads");
    assert_eq!(launch.launches.load(std::sync::atomic::Ordering::SeqCst), 0, "listing starts nothing");

    let (failed, text) = call(&client, "load_toolset", json!({ "toolsets": ["everything", "images"] })).await;
    assert!(!failed, "{text}");
    assert_eq!(launch.launches.load(std::sync::atomic::Ordering::SeqCst), 1, "Quayside didn't know its tools yet, so it started it to read them");
    let reply: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(reply["loaded"], json!(["images", "everything"]));
    let theirs: Vec<&str> = reply["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).filter(|n| n.contains('.')).collect();
    assert_eq!(theirs, ["everything.echo", "everything.fail", "everything.whoami"], "named after their server, and an Off tool isn't offered");
    let listed = tool_names(client.list_all_tools().await.unwrap());
    assert!(listed.contains(&"everything.echo".to_string()) && listed.contains(&"list_images".to_string()) && !listed.contains(&"everything.wipe".to_string()));
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_tool_is_off_asks_first_or_runs() {
    let (host, launch, dir) = with_gateway("levels", "levels", &[("wipe", ToolLevel::Off), ("whoami", ToolLevel::Allow)]);
    let (client, stop) = connect_session(host.clone(), "gateway-levels", ClientCapabilities::default(), true).await;
    let reached = |tool: &str| launch.server.calls.lock_safe().iter().filter(|(t, _)| t == tool).count();

    let (failed, text) = call(&client, "levels.wipe", json!({})).await;
    assert!(failed && text.contains("turned levels.wipe off"), "Off refuses: {text}");
    assert!(host.prompts.lock_safe().is_empty() && reached("wipe") == 0, "without asking, and the server never hears of it");

    let (failed, text) = call(&client, "levels.echo", json!({ "text": "hi" })).await;
    assert!(failed && text.contains("declined"), "Ask First asks, and the user said no: {text}");
    assert_eq!(reached("echo"), 0, "a denied call never reaches the server");
    let prompt = host.prompts.lock_safe()[0].clone();
    assert_eq!((prompt.tool.as_str(), prompt.title.as_str()), ("levels.echo", "Run echo on Test?"));
    let shown = prompt.server.expect("the prompt names the server");
    assert_eq!((shown.name.as_str(), shown.publisher.as_str(), shown.local), ("levels", "github.com/test", true));
    assert!(shown.arguments.contains("\"hi\""), "and shows the arguments: {}", shown.arguments);

    *host.answer.lock_safe() = Decision::AllowSession;
    assert_eq!(call(&client, "levels.echo", json!({ "text": "hi" })).await, (false, "echo: hi".to_string()));
    assert_eq!(call(&client, "levels.echo", json!({ "text": "again" })).await, (false, "echo: again".to_string()));
    assert_eq!(host.prompts.lock_safe().len(), 2, "allowed for the session, it asked once more and then ran");

    *host.answer.lock_safe() = Decision::Deny;
    let (failed, text) = call(&client, "levels.whoami", json!({})).await;
    assert!(!failed && text.contains(super::redact::MASK) && !text.contains(gateway_tests::SECRET), "Allow runs without asking: {text}");
    assert_eq!(host.prompts.lock_safe().len(), 2);

    let (failed, text) = call(&client, "levels.nope", json!({})).await;
    assert!(failed && text.contains("levels has no tool named nope"), "{text}");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each server has a grant scope of its own, `mcp:<server>`: allowing a tool for the session there
/// allows it nowhere else.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_grant_covers_its_own_server_only() {
    let (host, _launch, dir) = with_gateway("scope", "scoped", &[]);
    *host.answer.lock_safe() = Decision::AllowSession;
    let grants: Arc<Mutex<super::confirm::Grants>> = Arc::default();
    let ctx = super::tools::Ctx {
        host: host.clone(),
        session: 1,
        client: "Test Agent".into(),
        grants: grants.clone(),
        progress: Arc::new(|_| Box::pin(async {})),
        bound: None,
    };
    let (result, consent) = super::tools::gateway::call(&ctx, "scoped", "echo", json!({ "text": "x" }).as_object().cloned()).await;
    assert_eq!((result.unwrap().is_error, consent), (Some(false), Some(super::tools::Consent::AllowedForSession)));
    let grants = grants.lock_safe();
    assert_eq!(super::confirm::gateway_scope("scoped"), "mcp:scoped");
    assert!(grants.covers("scoped.echo", "mcp:scoped", false));
    assert!(!grants.covers("scoped.echo", "mcp:other", false) && !grants.covers("scoped.echo", "engine:docker", false));
    drop(grants);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_call_log_names_server_and_tool_and_never_holds_a_secret() {
    let (host, _launch, dir) = with_gateway("log", "logged", &[("echo", ToolLevel::Allow), ("fail", ToolLevel::Allow)]);
    let (client, stop) = connect_session(host.clone(), "gateway-log", ClientCapabilities::default(), true).await;
    let (failed, text) = call(&client, "logged.echo", json!({ "text": gateway_tests::SECRET })).await;
    assert!(!failed && !text.contains(gateway_tests::SECRET), "{text}");
    assert!(call(&client, "logged.fail", json!({})).await.0);
    assert!(call(&client, "logged.wipe", json!({})).await.0, "asked, and denied");

    let log: Vec<crate::telemetry::Call> = crate::telemetry::since(0).into_iter().filter(|c| c.operation.starts_with("MCP · logged.")).collect();
    let seen: Vec<(&str, Option<&str>)> = log.iter().map(|c| (c.operation.as_str(), c.status.as_deref())).collect();
    assert_eq!(
        seen,
        [
            ("MCP · logged.echo", Some("Allowed by your policy")),
            ("MCP · logged.fail", Some("Allowed by your policy")),
            ("MCP · logged.wipe", Some("Denied by you"))
        ]
    );
    assert_eq!(log[1].error.as_deref(), Some("it broke"));
    for c in &log {
        let text = serde_json::to_string(c).unwrap();
        assert!(!text.contains(gateway_tests::SECRET), "{text}");
    }
    assert!(log[0].detail.contains("Test Agent · logged.echo"), "{}", log[0].detail);

    assert_eq!(
        recorded_calls(&dir, "logged"),
        [
            ("logged.echo".to_string(), true, Some("Allowed by your policy".to_string())),
            ("logged.fail".to_string(), false, Some("Allowed by your policy".to_string())),
            ("logged.wipe".to_string(), false, Some("Denied by you".to_string())),
        ],
        "the server's flight record has each call, without its arguments"
    );
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The gateway's budget (docs/performance.md): under 20 ms of its own per call. This is an agent's
/// call to an allowed tool of a running server through the session, the tool's level and the
/// gateway, to a server that answers at once, so the time is all Quayside's.
#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_call_adds_under_20_ms() {
    let (host, _launch, dir) = with_gateway("overhead", "fast", &[("echo", ToolLevel::Allow)]);
    let (client, stop) = connect_session(host, "gateway-overhead", ClientCapabilities::default(), true).await;
    assert!(!call(&client, "fast.echo", json!({ "text": "start" })).await.0, "the first call starts it");
    let mut times = Vec::new();
    for i in 0..200 {
        let began = std::time::Instant::now();
        let (failed, _) = call(&client, "fast.echo", json!({ "text": format!("call {i}") })).await;
        times.push(began.elapsed());
        assert!(!failed);
    }
    times.sort();
    let (median, p95) = (times[times.len() / 2], times[times.len() * 95 / 100]);
    println!("A gateway call through Quayside: median {median:?}, p95 {p95:?}");
    assert!(median < std::time::Duration::from_millis(20), "median {median:?}");
    stop.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}
