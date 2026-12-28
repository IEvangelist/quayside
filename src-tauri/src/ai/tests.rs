//! The assist pipeline end to end: settings → plan → redacted request → the Copilot runtime → a
//! provider → streamed answer, against a small OpenAI-compatible server on loopback. These need the
//! runtime; a development build has it in the SDK's cache, and they say so and pass when it isn't.

use std::sync::{Arc, Mutex as StdMutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::engine::model::EngineKind;
use context::{FindingFacts, JobFacts};
use provider::{LocalPreset, WireApi};

/// What the mock server was asked.
#[derive(Default, Clone)]
struct Seen {
    paths: Vec<String>,
    bodies: Vec<serde_json::Value>,
    auth: Vec<Option<String>>,
    api_key: Vec<Option<String>>,
}

/// One chat completion the mock streams back.
#[derive(Clone)]
enum Reply {
    Words(Vec<String>),
    /// A call to one of Quayside's tools, with its arguments as JSON.
    Tool(&'static str, &'static str),
}

/// An OpenAI-compatible server that streams `words` as a chat completion.
async fn mock(words: Vec<String>) -> (String, Arc<StdMutex<Seen>>) {
    mock_replies(vec![Reply::Words(words)]).await
}

/// A server that answers each chat completion with the next reply, repeating the last.
async fn mock_replies(replies: Vec<Reply>) -> (String, Arc<StdMutex<Seen>>) {
    let turn = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port());
    let seen = Arc::new(StdMutex::new(Seen::default()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (log, replies, turn) = (log.clone(), replies.clone(), turn.clone());
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buf = vec![0u8; 65536];
                let (head, body) = loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        if data.len() >= end + 4 + len {
                            break (text[..end].to_string(), text[end + 4..].to_string());
                        }
                    }
                };
                let path = head.lines().next().unwrap_or_default().split_whitespace().nth(1).unwrap_or_default().to_string();
                let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
                let (auth, api_key) = (header("authorization"), header("api-key"));
                {
                    let mut seen = log.lock().unwrap();
                    seen.paths.push(path.clone());
                    seen.bodies.push(serde_json::from_str(&body).unwrap_or(serde_json::Value::Null));
                    seen.auth.push(auth);
                    seen.api_key.push(api_key);
                }
                if path.ends_with("/models") {
                    let body = r#"{"object":"list","data":[{"id":"mock-model","object":"model"},{"id":"other","object":"model"}]}"#;
                    let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                    return;
                }
                let n = turn.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let reply = replies[n.min(replies.len() - 1)].clone();
                let mut sse = String::new();
                let finish = match reply {
                    Reply::Words(words) => {
                        for w in &words {
                            let chunk = serde_json::json!({"id":"c1","object":"chat.completion.chunk","created":1,"model":"mock-model","choices":[{"index":0,"delta":{"role":"assistant","content":w},"finish_reason":null}]});
                            sse.push_str(&format!("data: {chunk}\n\n"));
                        }
                        "stop"
                    }
                    Reply::Tool(name, args) => {
                        let call = serde_json::json!({"index":0,"id":format!("call_{n}"),"type":"function","function":{"name":name,"arguments":args}});
                        let chunk = serde_json::json!({"id":"c1","object":"chat.completion.chunk","created":1,"model":"mock-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[call]},"finish_reason":null}]});
                        sse.push_str(&format!("data: {chunk}\n\n"));
                        "tool_calls"
                    }
                };
                let end = serde_json::json!({"id":"c1","object":"chat.completion.chunk","created":1,"model":"mock-model","choices":[{"index":0,"delta":{},"finish_reason":finish}],"usage":{"prompt_tokens":10,"completion_tokens":6,"total_tokens":16}});
                sse.push_str(&format!("data: {end}\n\ndata: [DONE]\n\n"));
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n{sse}").as_bytes()).await;
            });
        }
    });
    (base, seen)
}

pub(super) fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-ai-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn local_ai(dir: &Path, base: &str) -> Ai {
    let ai = Ai::new(dir.to_path_buf());
    *ai.0.settings.lock_safe() = AiSettings {
        provider: ProviderKind::Local,
        local_preset: LocalPreset::Other,
        local_endpoint: base.to_string(),
        local_model: "mock-model".into(),
        wire_api: WireApi::Completions,
        ..AiSettings::default()
    };
    ai
}

pub(super) fn no_runtime(dir: &Path) -> bool {
    if runtime::locate(dir).is_none() {
        eprintln!("skipped: the Copilot runtime {} isn't on this machine (a build with the SDK puts it in its cache)", runtime::RUNTIME_VERSION);
        return true;
    }
    false
}

async fn prepare(ai: &Ai, built: Built, fix: Option<FixSource>) -> Prepared {
    Prepared { id: "t".into(), engine: EngineKind::Wslc, plan: ai.plan().unwrap(), built, fix, refine: None }
}

/// The app for these tests: no engine at all, so tools that need one say so.
pub(super) struct NoEngine;

impl crate::mcp::tools::Host for NoEngine {
    fn active(&self) -> Option<EngineKind> {
        None
    }
    fn backend(&self) -> EngineResult<crate::engine::Backend> {
        Err(EngineError::NoEngine)
    }
    fn data_dir(&self) -> PathBuf {
        std::env::temp_dir().join("quayside-ai-tests")
    }
    fn start_job(&self, _id: &str) -> EngineResult<CancellationToken> {
        Ok(CancellationToken::new())
    }
    fn finish_job(&self, _id: &str) {}
    fn job_live(&self, _id: &str) -> bool {
        false
    }
    fn job(&self, _event: crate::mcp::tools::JobEvent) {}
    fn ask(&self, _session: u64, _prompt: crate::mcp::confirm::Prompt) -> (crate::mcp::confirm::Prompt, tokio::sync::oneshot::Receiver<crate::mcp::confirm::Decision>) {
        unreachable!("the assistant asks in its panel")
    }
    fn withdraw(&self, _id: u64) {}
    fn app_action(&self, _engine: EngineKind, _op: &crate::apps::AppOp, _stage: crate::mcp::tools::AppStage) {}
}

type Events = Arc<StdMutex<Vec<AssistEvent>>>;

fn collect() -> (agent::Emit, Events) {
    let events: Events = Arc::default();
    let sink = events.clone();
    (Arc::new(move |e| sink.lock().unwrap().push(e)), events)
}

/// A first turn, as the panel runs it; the session ends after unless kept.
async fn ask(ai: &Ai, prepared: &Prepared, token: &CancellationToken, emit: agent::Emit) -> EngineResult<String> {
    let runner = agent::Runner::new(Arc::new(NoEngine));
    let (session, text) = run_assist(ai, prepared, &runner, token, &emit).await?;
    let _ = session.disconnect().await;
    text
}

#[tokio::test(flavor = "multi_thread")]
async fn explains_a_failure_through_a_local_openai_compatible_model() {
    let dir = temp("e2e-failure");
    if no_runtime(&dir) {
        return;
    }
    let (base, seen) = mock(["The image ", "is built for ", "**arm64**."].map(String::from).to_vec()).await;
    let ai = local_ai(&dir, &base);
    let job = JobFacts {
        kind: "task".into(),
        title: "Up shop".into(),
        error: "exec /docker-entrypoint.sh: exec format error".into(),
        output: vec!["Starting web".into(), "export GITHUB_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123".into()],
        ..Default::default()
    };
    let built = context::failure(EngineKind::Wslc, &job, None);
    let prepared = prepare(&ai, built.clone(), None).await;
    let (emit, events) = collect();
    let text = ask(&ai, &prepared, &CancellationToken::new(), emit).await.unwrap();
    let events = events.lock().unwrap().clone();
    let deltas: Vec<String> = events.iter().filter_map(|e| if let AssistEvent::Delta { text } = e { Some(text.clone()) } else { None }).collect();
    let statuses: Vec<String> = events.iter().filter_map(|e| if let AssistEvent::Status { text } = e { Some(text.clone()) } else { None }).collect();
    assert_eq!(text, "The image is built for **arm64**.");
    assert_eq!(deltas.concat(), text, "the answer streams as it arrives");
    assert!(statuses.iter().any(|s| s.contains("mock-model")));

    let seen = seen.lock().unwrap().clone();
    let at = seen.paths.iter().position(|p| p == "/v1/chat/completions").expect("a chat completion was requested");
    let body = &seen.bodies[at];
    assert_eq!(body["model"], "mock-model");
    let offered: Vec<&str> = body["tools"].as_array().map(|a| a.iter().filter_map(|t| t["function"]["name"].as_str()).collect()).unwrap_or_default();
    assert!(offered.contains(&"get_logs") && offered.contains(&"edit_app_file"), "Quayside's tools are offered: {offered:?}");
    assert!(!offered.iter().any(|t| ["bash", "powershell", "view", "edit", "create"].contains(t)), "and no built-in tools: {offered:?}");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], built.system, "the system prompt goes as previewed");
    let user = messages[1]["content"].as_str().unwrap();
    assert!(user.ends_with(&built.prompt), "the facts go as previewed");
    assert!(!user.contains("ghp_abcdefghijklmnopqrstuvwxyz0123") && user.contains("GITHUB_TOKEN=[redacted]"));
    assert_eq!(seen.auth[at], None, "local models get no key");
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn suggests_a_fix_as_a_diff_that_only_applies_to_the_file_it_saw() {
    let dir = temp("e2e-fix");
    if no_runtime(&dir) {
        return;
    }
    let project = dir.join("shop");
    std::fs::create_dir_all(&project).unwrap();
    let file = project.join("compose.yaml");
    let source = "services:\r\n  web:\r\n    image: nginx\r\n    # the public port\r\n    ports:\r\n      - \"8080:80\"\r\n    environment:\r\n      - API_KEY=abc123\r\n";
    std::fs::write(&file, source).unwrap();
    let answer = "Port 8080 is taken, so publish web on 8081.\n\n<<<<<<< FIND\n      - \"8080:80\"\n=======\n      - \"8081:80\"\n>>>>>>> REPLACE\n";
    let (base, _) = mock(answer.split_inclusive('\n').map(String::from).collect()).await;
    let ai = local_ai(&dir, &base);
    let finding = FindingFacts { id: "preflight:port:8080".into(), kind: "port".into(), severity: "problem".into(), containers: vec!["web".into()], title: "Port 8080 is in use".into(), ..Default::default() };
    let built = context::suggest_fix(EngineKind::Wslc, &finding, "compose.yaml", source);
    assert!(!built.prompt.contains("abc123"));
    let fix_source = FixSource { file: file.clone(), source: source.into(), finding: finding.id.clone() };
    let prepared = prepare(&ai, built, Some(fix_source)).await;
    let text = ask(&ai, &prepared, &CancellationToken::new(), Arc::new(|_| {})).await.unwrap();
    let (prose, edits) = fix::split_answer(&text);
    assert_eq!(prose, "Port 8080 is taken, so publish web on 8081.");

    let state = AppState::new(dir.join("settings.json"));
    let proposal = propose_fix(&state, EngineKind::Wslc, prepared.fix.as_ref().unwrap(), &edits).await;
    assert!(proposal.can_apply, "{:?}", proposal.note);
    assert_eq!(proposal.resolves, None, "no engine here, so no claim either way");
    assert!(proposal.diff.iter().any(|l| l.kind == fix::DiffKind::Remove && l.text.contains("8080")));
    assert!(proposal.diff.iter().any(|l| l.kind == fix::DiffKind::Add && l.text.contains("8081")));
    assert!(proposal.patched.contains("API_KEY=abc123") && proposal.patched.contains("# the public port"), "nothing else changes");

    std::fs::write(&file, source.replace("nginx", "nginx:1.27")).unwrap();
    assert!(ai_fix_apply(proposal.file.clone(), proposal.hash.clone(), proposal.patched.clone(), Default::default()).unwrap_err().to_string().contains("changed"));
    std::fs::write(&file, source).unwrap();
    ai_fix_apply(proposal.file, proposal.hash, proposal.patched, Default::default()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source.replace("8080:80", "8081:80"));
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_assistant_investigates_with_quaysides_tools_then_answers() {
    let dir = temp("e2e-tools");
    if no_runtime(&dir) {
        return;
    }
    let (base, seen) = mock_replies(vec![Reply::Tool("get_logs", r#"{"container":"api","tail":50}"#), Reply::Words(vec!["The engine isn't running.".into()])]).await;
    let ai = local_ai(&dir, &base);
    let built = context::failure(EngineKind::Wslc, &JobFacts { kind: "task".into(), title: "Up shop".into(), error: "boom".into(), ..Default::default() }, None);
    let prepared = prepare(&ai, built, None).await;
    let (emit, events) = collect();
    let runner = agent::Runner::new(Arc::new(NoEngine));
    let (session, text) = run_assist(&ai, &prepared, &runner, &CancellationToken::new(), &emit).await.unwrap();
    assert_eq!(text.unwrap(), "The engine isn't running.");
    let steps: Vec<agent::Step> = events.lock().unwrap().iter().filter_map(|e| if let AssistEvent::Step { step } = e { Some(step.clone()) } else { None }).collect();
    assert_eq!(steps.len(), 2, "started, then finished: {steps:?}");
    assert_eq!((steps[0].status, steps[0].title.as_str()), (agent::StepStatus::Running, "Reading logs from api"));
    assert_eq!(steps[1].status, agent::StepStatus::Failed, "no engine here");
    let snapshot = seen.lock().unwrap().clone();
    let chats: Vec<&serde_json::Value> = snapshot.paths.iter().zip(&snapshot.bodies).filter(|(p, _)| p.ends_with("/chat/completions")).map(|(_, b)| b).collect();
    let followed = chats.last().unwrap()["messages"].to_string();
    assert!(followed.contains("Select a container engine"), "the tool's result went back to the model: {followed}");

    // A follow-up continues the same session, with the earlier turns in its context.
    let follow = run_turn(&prepared.plan, &session, "And how do I start it?", &runner, &CancellationToken::new(), &emit).await.unwrap();
    assert_eq!(follow, "The engine isn't running.");
    let seen = seen.lock().unwrap().clone();
    let last = seen.bodies.iter().rev().find(|b| b.get("messages").is_some()).unwrap()["messages"].to_string();
    assert!(last.contains("And how do I start it?") && last.contains("Up shop"), "{last}");
    let _ = session.disconnect().await;
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn byok_sends_the_key_only_to_the_endpoint_and_lists_its_models() {
    let (base, seen) = mock(vec!["ok".into()]).await;
    let models = endpoint_models(&base, Some("sk-test-key")).await.unwrap();
    assert_eq!(models, ["mock-model", "other"]);
    assert_eq!(seen.lock().unwrap().auth.last().cloned().flatten().as_deref(), Some("Bearer sk-test-key"));
    let unreachable = endpoint_models("http://127.0.0.1:9/v1", None).await.unwrap_err();
    assert!(unreachable.contains("Nothing answered"), "{unreachable}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_connection_fails_when_the_chosen_model_isnt_listed() {
    let dir = temp("missing-model");
    let (base, _) = mock(Vec::new()).await;
    let ai = local_ai(&dir, &base);
    assert!(connection_test(&ai.settings(), None).await.ok);
    ai.0.settings.lock_safe().local_model = "qwen2.5:0.5b".into();
    let test = connection_test(&ai.settings(), None).await;
    assert!(!test.ok && test.message.ends_with("answered with 2 models, but not qwen2.5:0.5b."), "{}", test.message);
    assert_eq!(test.models, ["mock-model", "other"]);
    let _ = std::fs::remove_dir_all(&dir);

    let foundry = AiSettings { local_preset: LocalPreset::FoundryLocal, local_model: "qwen2.5-0.5b".into(), ..ai.settings() };
    let catalog = vec!["qwen2.5-0.5b-instruct-generic-cpu:4".to_string(), "Phi-4-mini-instruct-generic-cpu:5".into()];
    let downloaded = vec![FoundryModel { alias: "qwen2.5-0.5b".into(), id: "qwen2.5-0.5b-instruct-generic-cpu:4".into() }];
    let test = connection_result(&foundry, "http://127.0.0.1:5273/v1", catalog, Some(downloaded));
    assert!(!test.ok && test.message.ends_with("takes a model's id rather than its alias: choose qwen2.5-0.5b-instruct-generic-cpu:4."), "{}", test.message);
    assert_eq!(test.models, ["qwen2.5-0.5b-instruct-generic-cpu:4"], "only what's downloaded");

    let azure = AiSettings { provider: ProviderKind::OpenAi, endpoint_model: "my-deployment".into(), ..AiSettings::default() };
    assert!(connection_result(&azure, "https://shop.openai.azure.com/openai/v1", vec!["gpt-4.1".into()], None).ok, "Azure deployments aren't in its model list");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_stops_before_anything_is_sent() {
    let dir = temp("cancel");
    let (base, seen) = mock(vec!["late".into()]).await;
    let ai = local_ai(&dir, &base);
    let built = context::failure(EngineKind::Wslc, &JobFacts { title: "Pull x".into(), error: "boom".into(), ..Default::default() }, None);
    let prepared = prepare(&ai, built, None).await;
    let token = CancellationToken::new();
    token.cancel();
    let result = ask(&ai, &prepared, &token, Arc::new(|_| {})).await;
    assert!(matches!(result, Err(EngineError::Cancelled) | Err(EngineError::InvalidInput(_))), "{result:?}");
    assert!(seen.lock().unwrap().paths.is_empty());
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Azure OpenAI and Foundry: a classic deployment URL becomes the v1 API, whose model list takes the
/// key in `api-key` and needs no api-version. The host resolves to the mock on loopback.
#[tokio::test(flavor = "multi_thread")]
async fn azure_endpoints_list_models_on_the_v1_path_with_their_key_header() {
    let (base, seen) = mock(Vec::new()).await;
    let port = reqwest::Url::parse(&base).unwrap().port().unwrap();
    let host = "shop-ai.openai.azure.com";
    let pasted = format!("http://{host}:{port}/openai/deployments/gpt-4o/chat/completions?api-version=2024-10-21");
    let azure = provider::normalize_endpoint(&pasted, false).unwrap();
    assert_eq!(azure, format!("http://{host}:{port}/openai/v1"));
    let client = reqwest::Client::builder().resolve(host, std::net::SocketAddr::from(([127, 0, 0, 1], port))).build().unwrap();
    assert_eq!(list_models(&client, &azure, Some("azure-key")).await.unwrap(), ["mock-model", "other"]);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.paths, ["/openai/v1/models"], "the v1 path, without an api-version");
    assert_eq!((seen.api_key[0].as_deref(), seen.auth[0].as_deref()), (Some("azure-key"), None), "Azure takes the key as api-key");
}

/// An endpoint on an `/openai/v1` path (Azure OpenAI and Foundry's shape) gets its chat
/// completions there, with the key as a bearer token and no query; the answer carries the tokens
/// the server reported for each call, and no cost, since only Copilot reports one.
#[tokio::test(flavor = "multi_thread")]
async fn an_openai_v1_endpoint_gets_the_key_and_reports_usage_per_answer() {
    let dir = temp("e2e-v1");
    if no_runtime(&dir) {
        return;
    }
    let (base, seen) = mock_replies(vec![Reply::Tool("get_logs", r#"{"container":"api","tail":20}"#), Reply::Words(vec!["Done.".into()])]).await;
    let ai = Ai::new(dir.clone());
    let settings = AiSettings { provider: ProviderKind::OpenAi, endpoint: base.replace("/v1", "/openai/v1"), endpoint_model: "mock-model".into(), ..AiSettings::default() };
    let plan = provider::plan(&settings, Some("sk-test-key".into()), None).unwrap();
    let built = context::failure(EngineKind::Wslc, &JobFacts { kind: "task".into(), title: "Up shop".into(), error: "boom".into(), ..Default::default() }, None);
    let prepared = Prepared { id: "t".into(), engine: EngineKind::Wslc, plan, built, fix: None, refine: None };
    let runner = agent::Runner::new(Arc::new(NoEngine));
    let (emit, _) = collect();
    let (session, text) = run_assist(&ai, &prepared, &runner, &CancellationToken::new(), &emit).await.unwrap();
    assert_eq!(text.unwrap(), "Done.");
    let _ = session.disconnect().await;
    let seen = seen.lock().unwrap().clone();
    let chats: Vec<usize> = seen.paths.iter().enumerate().filter(|(_, p)| p.ends_with("/chat/completions")).map(|(i, _)| i).collect();
    assert_eq!(chats.len(), 2, "{:?}", seen.paths);
    for at in chats {
        assert_eq!(seen.paths[at], "/openai/v1/chat/completions");
        assert_eq!(seen.auth[at].as_deref(), Some("Bearer sk-test-key"));
    }
    assert_eq!(runner.usage(), Some(usage::Usage { input_tokens: 20, output_tokens: 12, credits: None }), "both calls count");
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// What Test Connection and an assist say when nothing listens where the local model should be.
#[tokio::test(flavor = "multi_thread")]
async fn a_local_model_that_isnt_running_says_so() {
    let dir = temp("e2e-down");
    let ai = local_ai(&dir, "http://127.0.0.1:9/v1");
    let test = connection_test(&ai.settings(), None).await;
    assert!(!test.ok && test.message.contains("Nothing answered at http://127.0.0.1:9/v1"), "{}", test.message);
    let prepared = prepare(&ai, context::failure(EngineKind::Wslc, &JobFacts { title: "Up shop".into(), error: "boom".into(), ..Default::default() }, None), None).await;
    let started = Instant::now();
    let error = ask(&ai, &prepared, &CancellationToken::new(), Arc::new(|_| {})).await.unwrap_err();
    assert!(error.to_string().contains("couldn't reach 127.0.0.1:9"), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(10), "at once, not after the runtime's retries: {:?}", started.elapsed());
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn model_errors_say_what_to_do() {
    let settings = AiSettings { provider: ProviderKind::Local, local_model: "gemma3:1b".into(), ..AiSettings::default() };
    let plan = provider::plan(&settings, None, None).unwrap();
    let said = |raw: &str| match model_error(&plan, raw) {
        EngineError::Command { message, .. } => message,
        other => panic!("{other:?}"),
    };
    assert_eq!(said("400 registry.ollama.ai/library/gemma3:1b does not support tools"), "gemma3:1b can't call tools, and assists investigate with Quayside's tools. Choose a model that supports tool calling on the AI page.");
    assert!(said(r#"400 "auto" tool choice requires --enable-auto-tool-choice and --tool-call-parser to be set"#).contains("can't call tools"), "vLLM");
    assert_eq!(said(r#"404 model "gemma3:1b" not found, try pulling it first"#), "gemma3:1b isn't available from Ollama on this PC. Get it with `ollama pull gemma3:1b`, or choose another model on the AI page.");
    assert!(said("Connection error.").contains("couldn't reach Ollama on this PC"));
    assert_eq!(said("something else"), "Ollama on this PC couldn't answer.");
}

#[test]
fn an_old_runtime_goes_after_an_update_but_never_while_a_turn_runs() {
    let dir = temp("prune");
    let old = runtime::fake_install(&dir, "1.0.100");
    runtime::fake_install(&dir, runtime::RUNTIME_VERSION);
    let ai = Ai::new(dir.clone());
    {
        let _turn = ai.working();
        assert!(!ai.prune_runtimes(), "not while a turn runs");
        assert!(old.exists());
    }
    assert!(ai.prune_runtimes());
    assert!(!old.exists(), "the old runtime is gone once nothing runs");
    assert_eq!(runtime::locate(&dir).map(|(_, s)| s), Some("quayside"), "and the new one stays");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_runtime_waits_for_running_turns_before_stopping_when_idle() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = temp("idle");
    let ai = Ai::new(dir.clone());
    assert!(idle_due(IDLE, 0) && !idle_due(IDLE - Duration::from_secs(1), 0));
    {
        let _first = ai.working();
        let _second = ai.working();
        assert_eq!(ai.0.running.load(SeqCst), 2);
        assert!(!idle_due(IDLE * 10, 2), "a turn that outlasts IDLE (tools and approvals pause its clocks) keeps the runtime");
    }
    assert_eq!(ai.0.running.load(SeqCst), 0, "finished turns stop counting");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_an_answer_keeps_its_session_for_follow_ups() {
    assert!(opens_conversation(&Ok("It ran out of memory.".into())));
    assert!(!opens_conversation(&Err(EngineError::Cancelled)), "a stopped first turn has no id in the panel, so it isn't kept");
    assert!(!opens_conversation(&Err(EngineError::Timeout(240))));
}

#[test]
fn settings_persist_without_secrets_and_ai_starts_off() {
    let dir = temp("settings");
    let ai = Ai::new(dir.clone());
    assert_eq!(ai.view().settings.provider, ProviderKind::Off);
    assert!(matches!(ai.plan(), Err(EngineError::InvalidInput(_))), "no plan while off");
    let settings = AiSettings { provider: ProviderKind::OpenAi, endpoint: "https://api.example.com/v1".into(), endpoint_model: "gpt-x".into(), ..AiSettings::default() };
    persist::write_json(&dir.join("ai.json"), &settings).unwrap();
    let saved = std::fs::read_to_string(dir.join("ai.json")).unwrap();
    assert!(!saved.contains("sk-") && !saved.to_ascii_lowercase().contains("key\""), "{saved}");
    assert_eq!(Ai::new(dir.clone()).settings(), settings, "settings come back as saved");

    // A file from before the preview turned off by default: migrated once, and saved that way.
    std::fs::write(dir.join("ai.json"), r#"{"provider":"copilot","preview":true}"#).unwrap();
    let migrated = Ai::new(dir.clone()).settings();
    assert_eq!((migrated.provider, migrated.preview, migrated.version), (ProviderKind::Copilot, false, provider::SETTINGS_VERSION));
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("ai.json")).unwrap()).unwrap();
    assert_eq!((saved["version"].as_u64(), saved["preview"].as_bool()), (Some(1), Some(false)), "saved that way");
    let chosen = AiSettings { preview: true, ..migrated };
    persist::write_json(&dir.join("ai.json"), &chosen).unwrap();
    assert!(Ai::new(dir.clone()).settings().preview, "turning it back on sticks");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_saved_by_0_1_2_and_0_2_0_still_load() {
    use crate::persist::fixtures;
    // 0.1.2 saved no version: everything comes through but the preview, which migrating turns off once.
    let dir = fixtures::state_dir(&[("v0.1.2/ai.json", "ai.json")]);
    let old = Ai::new(dir.clone()).settings();
    fixtures::assert_none_quarantined(&dir);
    let expected = AiSettings {
        version: provider::SETTINGS_VERSION,
        provider: ProviderKind::OpenAi,
        preview: false,
        copilot_model: String::new(),
        github_auth: provider::GitHubAuth::Token,
        endpoint: "https://shop.openai.azure.com/openai/v1".into(),
        endpoint_model: "gpt-4.1".into(),
        wire_api: WireApi::Responses,
        local_preset: LocalPreset::FoundryLocal,
        local_endpoint: String::new(),
        local_model: "phi-4-mini".into(),
        dictation: provider::Dictation::Auto,
        background_diagnosis: false,
    };
    assert_eq!(old, expected);
    assert_eq!(Ai::new(dir.clone()).settings(), expected, "saved migrated");
    let _ = std::fs::remove_dir_all(&dir);

    let dir = fixtures::state_dir(&[("v0.2.0/ai.json", "ai.json")]);
    let current = Ai::new(dir.clone()).settings();
    fixtures::assert_none_quarantined(&dir);
    assert_eq!((current.version, current.provider, current.preview, current.copilot_model.as_str()), (1, ProviderKind::Copilot, true, "gpt-5"), "a chosen preview is kept");
    assert!(!current.background_diagnosis, "background diagnosis starts off for files saved before it existed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_keep_background_diagnosis_off_until_turned_on() {
    let dir = temp("settings-background");
    assert!(!Ai::new(dir.clone()).settings().background_diagnosis, "off by default");
    std::fs::write(dir.join("ai.json"), r#"{"version":1,"provider":"copilot"}"#).unwrap();
    let before = std::fs::read_to_string(dir.join("ai.json")).unwrap();
    let loaded = Ai::new(dir.clone()).settings();
    assert!(!loaded.background_diagnosis, "a file without it reads as off");
    assert_eq!(std::fs::read_to_string(dir.join("ai.json")).unwrap(), before, "and isn't rewritten for it");
    let on = AiSettings { background_diagnosis: true, ..loaded };
    persist::write_json(&dir.join("ai.json"), &on).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("ai.json")).unwrap()).unwrap();
    assert_eq!(saved["backgroundDiagnosis"], serde_json::json!(true));
    assert!(Ai::new(dir.clone()).settings().background_diagnosis, "turning it on sticks");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first-use download for real: fetched from GitHub, verified, unpacked, and started.
/// Run with `cargo test runtime_download -- --ignored --nocapture` (about 120 MB).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads the Copilot runtime from GitHub"]
async fn runtime_download() {
    let dir = temp("runtime-download");
    let mut lines = Vec::new();
    runtime::install(&dir, &CancellationToken::new(), &mut |l| lines.push(l)).await.unwrap();
    println!("{}", lines.join("\n"));
    let (exe, source) = runtime::locate(&dir).unwrap();
    assert_eq!(source, "quayside");
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let client = Client::start(provider::client_options(&Credential::None, exe, dir.join("home"))).await.unwrap();
    client.ping(Some("quayside")).await.unwrap();
    let _ = client.stop().await;
    runtime::remove(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Copilot for real, signed in the way Quayside finds it on this PC (Copilot CLI or GitHub CLI).
/// Run with `cargo test copilot_live -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "calls GitHub Copilot with this PC's GitHub sign-in"]
async fn copilot_live() {
    let dir = temp("copilot-live");
    if no_runtime(&dir) {
        return;
    }
    let ai = Ai::new(dir.clone());
    *ai.0.settings.lock_safe() = AiSettings { provider: ProviderKind::Copilot, copilot_model: std::env::var("QUAYSIDE_AI_MODEL").unwrap_or_default(), ..AiSettings::default() };
    let plan = ai.plan().unwrap();
    let client = ai.client(&plan).await.unwrap();
    let status = client.get_auth_status().await.unwrap();
    println!("signed in: {} as {:?} via {:?}", status.is_authenticated, status.login, auth_source(status.auth_type.as_deref()));
    let job = JobFacts { kind: "pull".into(), title: "Pull ghcr.io/acme/private:1.0".into(), error: "unauthorized: authentication required".into(), ..Default::default() };
    let prepared = prepare(&ai, context::failure(EngineKind::Wslc, &job, None), None).await;
    let started = Instant::now();
    let first: Arc<StdMutex<Option<Duration>>> = Arc::default();
    let seen_first = first.clone();
    let runner = agent::Runner::new(Arc::new(NoEngine));
    let emit: agent::Emit = Arc::new(move |e| {
        let mut first = seen_first.lock().unwrap();
        if matches!(e, AssistEvent::Delta { .. }) && first.is_none() {
            *first = Some(started.elapsed());
        }
    });
    let (session, text) = run_assist(&ai, &prepared, &runner, &CancellationToken::new(), &emit).await.unwrap();
    let _ = session.disconnect().await;
    let text = text.unwrap();
    let first = *first.lock().unwrap();
    println!("first words after {first:?}, done after {:?}, {:?}:\n{text}", started.elapsed(), runner.usage());
    assert!(!text.trim().is_empty());
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A real local model, the way the AI page and an assist use it: Test Connection, the model list,
/// then a Diagnose-style assist with Quayside's tools (no engine behind them, so they say so).
/// Ollama by default (`QUAYSIDE_LOCAL_ENDPOINT` for another address, `QUAYSIDE_LOCAL_PRESET=foundry`
/// for Foundry Local), with `QUAYSIDE_LOCAL_MODEL` (default qwen2.5:0.5b). With nothing running
/// there it prints what the user would read instead. Run with
/// `cargo test local_model_live -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a model server on this PC"]
async fn local_model_live() {
    let dir = temp("local-live");
    if no_runtime(&dir) {
        return;
    }
    let ai = Ai::new(dir.clone());
    let preset = if std::env::var("QUAYSIDE_LOCAL_PRESET").is_ok_and(|p| p.eq_ignore_ascii_case("foundry")) { LocalPreset::FoundryLocal } else { LocalPreset::Ollama };
    *ai.0.settings.lock_safe() = AiSettings {
        provider: ProviderKind::Local,
        local_preset: preset,
        local_endpoint: std::env::var("QUAYSIDE_LOCAL_ENDPOINT").unwrap_or_default(),
        local_model: std::env::var("QUAYSIDE_LOCAL_MODEL").unwrap_or_else(|_| "qwen2.5:0.5b".into()),
        ..AiSettings::default()
    };
    let test = connection_test(&ai.settings(), None).await;
    println!("Test Connection: ok={} {}\nmodels: {:?}", test.ok, test.message, test.models);

    let job = JobFacts {
        kind: "task".into(),
        title: "Up shop".into(),
        error: "container shop-api-1 exited with code 137".into(),
        output: vec!["api  | Listening on :8080".into(), "api  | Killed".into()],
        ..Default::default()
    };
    let prepared = prepare(&ai, context::failure(EngineKind::Wslc, &job, None), None).await;
    let runner = agent::Runner::new(Arc::new(NoEngine));
    let (emit, events) = collect();
    let started = Instant::now();
    let outcome = run_assist(&ai, &prepared, &runner, &CancellationToken::new(), &emit).await;
    let elapsed = started.elapsed();
    for e in events.lock().unwrap().iter() {
        match e {
            AssistEvent::Step { step } => println!("step {:?}: {} ({})", step.status, step.title, step.tool),
            AssistEvent::Note { text } if !text.is_empty() => println!("note: {text}"),
            AssistEvent::Limit { text } | AssistEvent::Status { text } => println!("status: {text}"),
            _ => {}
        }
    }
    match outcome.and_then(|(session, text)| text.map(|t| (session, t))) {
        Ok((session, text)) => {
            println!("answer after {elapsed:?}, {:?}:\n{text}", runner.usage());
            let _ = session.disconnect().await;
            assert!(test.ok, "an answer means the server is up");
        }
        Err(e) => {
            println!("error after {elapsed:?}: {e}\n{e:?}");
            assert!(!test.ok || matches!(e, EngineError::Command { .. }), "{e:?}");
        }
    }
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn an_organization_can_turn_ai_off_or_limit_its_providers() {
    assert_eq!(managed(&crate::policy::Policy::default()), None);
    let off = crate::policy::from_value("policy.json", serde_json::json!({ "ai": { "off": true, "allowedProviders": ["copilot"] } }));
    assert_eq!(managed(&off), Some(AiManaged { allowed: Vec::new(), source: "policy.json".into() }), "off wins over a list");
    let local = crate::policy::from_value("policy.json", serde_json::json!({ "ai": { "allowedProviders": ["local"] } }));
    assert_eq!(managed(&local).map(|m| m.allowed), Some(vec!["local".to_string()]));
    assert!(local.ai_refusal(provider_id(ProviderKind::Copilot)).is_some());
    assert_eq!(local.ai_refusal(provider_id(ProviderKind::Local)), None);
    assert_eq!(provider_id(ProviderKind::OpenAi), "openAi");
}
