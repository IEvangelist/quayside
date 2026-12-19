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
}

/// An OpenAI-compatible server that streams `words` as a chat completion.
async fn mock(words: Vec<String>) -> (String, Arc<StdMutex<Seen>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port());
    let seen = Arc::new(StdMutex::new(Seen::default()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (log, words) = (log.clone(), words.clone());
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
                let auth = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("authorization")).map(|(_, v)| v.trim().to_string()));
                {
                    let mut seen = log.lock().unwrap();
                    seen.paths.push(path.clone());
                    seen.bodies.push(serde_json::from_str(&body).unwrap_or(serde_json::Value::Null));
                    seen.auth.push(auth);
                }
                if path.ends_with("/models") {
                    let body = r#"{"object":"list","data":[{"id":"mock-model","object":"model"},{"id":"other","object":"model"}]}"#;
                    let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                    return;
                }
                let mut sse = String::new();
                for w in &words {
                    let chunk = serde_json::json!({"id":"c1","object":"chat.completion.chunk","created":1,"model":"mock-model","choices":[{"index":0,"delta":{"role":"assistant","content":w},"finish_reason":null}]});
                    sse.push_str(&format!("data: {chunk}\n\n"));
                }
                sse.push_str("data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"mock-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":6,\"total_tokens\":16}}\n\ndata: [DONE]\n\n");
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n{sse}").as_bytes()).await;
            });
        }
    });
    (base, seen)
}

fn temp(name: &str) -> PathBuf {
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

fn no_runtime(dir: &Path) -> bool {
    if runtime::locate(dir).is_none() {
        eprintln!("skipped: the Copilot runtime {} isn't on this machine (a build with the SDK puts it in its cache)", runtime::RUNTIME_VERSION);
        return true;
    }
    false
}

async fn prepare(ai: &Ai, built: Built, fix: Option<FixSource>) -> Prepared {
    Prepared { id: "t".into(), engine: EngineKind::Wslc, plan: ai.plan().unwrap(), built, fix }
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
    let mut deltas = Vec::new();
    let mut statuses = Vec::new();
    let text = run_assist(&ai, &prepared, &CancellationToken::new(), &mut |e| match e {
        AssistEvent::Delta { text } => deltas.push(text),
        AssistEvent::Status { text } => statuses.push(text),
    })
    .await
    .unwrap();
    assert_eq!(text, "The image is built for **arm64**.");
    assert_eq!(deltas.concat(), text, "the answer streams as it arrives");
    assert!(statuses.iter().any(|s| s.contains("mock-model")));

    let seen = seen.lock().unwrap().clone();
    let at = seen.paths.iter().position(|p| p == "/v1/chat/completions").expect("a chat completion was requested");
    let body = &seen.bodies[at];
    assert_eq!(body["model"], "mock-model");
    assert!(body.get("tools").is_none_or(|t| t.as_array().is_some_and(|a| a.is_empty())), "no tools are offered: {body}");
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
    let text = run_assist(&ai, &prepared, &CancellationToken::new(), &mut |_| {}).await.unwrap();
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
    assert!(ai_fix_apply(proposal.file.clone(), proposal.hash.clone(), proposal.patched.clone()).unwrap_err().to_string().contains("changed"));
    std::fs::write(&file, source).unwrap();
    ai_fix_apply(proposal.file, proposal.hash, proposal.patched).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source.replace("8080:80", "8081:80"));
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
async fn cancelling_stops_before_anything_is_sent() {
    let dir = temp("cancel");
    let (base, seen) = mock(vec!["late".into()]).await;
    let ai = local_ai(&dir, &base);
    let built = context::failure(EngineKind::Wslc, &JobFacts { title: "Pull x".into(), error: "boom".into(), ..Default::default() }, None);
    let prepared = prepare(&ai, built, None).await;
    let token = CancellationToken::new();
    token.cancel();
    let result = run_assist(&ai, &prepared, &token, &mut |_| {}).await;
    assert!(matches!(result, Err(EngineError::Cancelled) | Err(EngineError::InvalidInput(_))), "{result:?}");
    assert!(seen.lock().unwrap().paths.is_empty());
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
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
    let mut first = None;
    let text = run_assist(&ai, &prepared, &CancellationToken::new(), &mut |e| {
        if matches!(e, AssistEvent::Delta { .. }) && first.is_none() {
            first = Some(started.elapsed());
        }
    })
    .await
    .unwrap();
    println!("first words after {first:?}, done after {:?}:\n{text}", started.elapsed());
    assert!(!text.trim().is_empty());
    ai.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}
