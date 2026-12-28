//! Local models against stand-in servers on 127.0.0.1 that answer with each provider's recorded
//! responses (`tests/fixtures/models`): Ollama's are from Ollama 0.40.26 itself, the others are the
//! shapes each provider documents.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{fit::FitLamp, *};
use crate::{
    endpoints::{Protocol, owners::Owner},
    engine::model::LayerPhase,
};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models")
}

fn fixture(path: &str) -> String {
    std::fs::read_to_string(fixtures().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// One answer: a status, a content type and a body.
#[derive(Clone)]
struct Answer(u16, &'static str, String);

fn ok_json(path: &str) -> Answer {
    Answer(200, "application/json", fixture(path))
}

/// What a stand-in was asked, in order: method, path and body.
type Asked = Arc<Mutex<Vec<(String, String, Value)>>>;

/// A server on 127.0.0.1 that answers `METHOD /path` from `routes` and 404s the rest.
async fn stand_in(routes: Vec<(&'static str, &'static str, Answer)>) -> (String, Asked) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let asked: Asked = Arc::default();
    let log = asked.clone();
    let routes: Arc<BTreeMap<(String, String), Answer>> = Arc::new(routes.into_iter().map(|(m, p, a)| ((m.to_string(), p.to_string()), a)).collect());
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (log, routes) = (log.clone(), routes.clone());
            tokio::spawn(async move {
                let mut data = Vec::new();
                let mut buf = vec![0u8; 16384];
                let (head, body) = loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if data.len() >= end + 4 + len {
                            break (text[..end].to_string(), text[end + 4..].to_string());
                        }
                    }
                };
                let mut first = head.lines().next().unwrap_or_default().split_whitespace();
                let (method, path) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
                log.lock().unwrap().push((method.clone(), path.clone(), serde_json::from_str(&body).unwrap_or(Value::Null)));
                let Answer(status, kind, body) =
                    routes.get(&(method, path)).cloned().unwrap_or(Answer(404, "application/json", r#"{"error":"not found"}"#.into()));
                let reply = format!("HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(reply.as_bytes()).await;
            });
        }
    });
    (address, asked)
}

/// An address nothing listens on.
async fn nobody() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    drop(listener);
    address
}

/// Targets where every provider is absent except those given.
async fn targets(given: &[(Provider, &str)]) -> Targets {
    let mut addresses = BTreeMap::new();
    for p in Provider::ALL.into_iter().filter(|p| p.port().is_some()) {
        let address = match given.iter().find(|(g, _)| *g == p) {
            Some((_, a)) => a.to_string(),
            None => nobody().await,
        };
        addresses.insert(p, vec![address]);
    }
    Targets { addresses, foundry: foundry::Lookup::NotInstalled, gpu: Some(GpuBudget::default()), listeners: Some(Vec::new()) }
}

fn ollama_routes() -> Vec<(&'static str, &'static str, Answer)> {
    vec![
        ("GET", "/api/version", ok_json("ollama-0.40.26/version.json")),
        ("GET", "/api/tags", ok_json("ollama-0.40.26/tags.json")),
        ("GET", "/api/ps", ok_json("ollama-0.40.26/ps.json")),
        ("POST", "/api/show", ok_json("ollama-0.40.26/show-smollm.json")),
    ]
}

#[tokio::test]
async fn a_scan_reads_ollama_from_its_own_answers() {
    let (ollama, asked) = stand_in(ollama_routes()).await;
    let view = scan_now(&targets(&[(Provider::Ollama, &ollama)]).await).await;
    let server = view.server(Provider::Ollama).unwrap();
    assert_eq!((&server.state, server.version.as_deref(), server.api.clone()), (&ServerState::Running, Some("0.40.26"), format!("{ollama}/v1")));
    let ids: Vec<&str> = server.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["all-minilm:22m", "smollm:135m"]);
    let smollm = &server.models[1];
    assert_eq!((smollm.family.as_deref(), smollm.parameters.as_deref(), smollm.quantization.as_deref()), (Some("llama"), Some("134.52M"), Some("Q4_0")));
    assert_eq!((smollm.size_bytes, smollm.context_length, smollm.kind, smollm.tools), (Some(91_739_413), Some(2048), ModelKind::Chat, Some(false)));
    let loaded = smollm.loaded.as_ref().unwrap();
    assert_eq!((loaded.bytes, loaded.gpu_bytes, loaded.context), (Some(154_769_816), Some(0), Some(2048)));
    assert_eq!((smollm.fit.lamp, smollm.fit.measured), (FitLamp::Cpu, true), "loaded in a container without a GPU: all on the CPU");
    let minilm = &server.models[0];
    assert_eq!((minilm.kind, minilm.context_length, minilm.loaded.is_none()), (ModelKind::Embedding, Some(512), true));
    assert_eq!(minilm.fit.lamp, FitLamp::Cpu, "no GPU of its own here");
    // /api/show is asked at most once per model digest, and never again. Other tests scan the same
    // recording, so the first scan may find both digests known already.
    let shows = |a: &Asked| a.lock().unwrap().iter().filter(|(_, p, _)| p == "/api/show").count();
    let first = shows(&asked);
    assert!(first <= 2, "{first}");
    assert!(DETAILS.lock().unwrap().len() >= 2);
    scan_now(&targets(&[(Provider::Ollama, &ollama)]).await).await;
    assert_eq!(shows(&asked), first, "details are kept by digest");
    for p in [Provider::ModelRunner, Provider::LmStudio, Provider::FoundryLocal, Provider::AiLab, Provider::LlamaCpp] {
        assert_eq!(view.server(p).unwrap().state, ServerState::NotFound, "{p:?}");
    }
}

#[tokio::test]
async fn with_every_server_absent_a_scan_ends_in_under_a_second() {
    // The OS's own listeners, as a real scan reads them. On Windows, where a refused connection is
    // retried, a port nobody listens on gets the short ping, so a scan takes less than one `PING`.
    let targets = Targets { listeners: None, ..targets(&[]).await };
    let mut took = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let view = scan_now(&targets).await;
        took.push(started.elapsed());
        assert!(view.servers.iter().all(|s| s.state == ServerState::NotFound && s.models.is_empty()));
        assert_eq!(view.servers.len(), Provider::ALL.len());
    }
    took.sort();
    eprintln!("a scan with every server absent took {:?}, the median of {took:?}", took[1]);
    let budget = if cfg!(windows) { Duration::from_millis(600) } else { Duration::from_secs(1) };
    assert!(took[1] < budget, "{took:?}");
}

#[tokio::test]
async fn a_server_the_os_doesnt_list_is_still_found_with_the_short_ping() {
    // WSL's mirrored networking answers on loopback with no listener in Windows' list.
    let (ollama, _) = stand_in(ollama_routes()).await;
    let port = port_of(&ollama).unwrap();
    let found = first_answer(std::slice::from_ref(&ollama), "/api/version", &BTreeSet::from([port])).await;
    assert_eq!(found.map(|(address, status, _)| (address, status)), Some((ollama, 200)));
}

#[tokio::test]
async fn a_server_listening_beyond_loopback_without_a_key_gets_a_warning() {
    let (ollama, _) = stand_in(ollama_routes()).await;
    let port = reqwest::Url::parse(&ollama).unwrap().port().unwrap();
    let owner =
        |address: &str| Owner { port, protocol: Protocol::Tcp, address: address.into(), pid: Some(4120), process: Some("ollama.exe".into()), role: None };
    let mut t = targets(&[(Provider::Ollama, &ollama)]).await;
    t.listeners = Some(vec![owner("0.0.0.0"), owner("::")]);
    let server = scan_now(&t).await.server(Provider::Ollama).cloned().unwrap();
    let exposure = server.exposure.expect("a warning");
    assert_eq!(exposure.listens, [format!("0.0.0.0:{port}"), format!("[::]:{port}")]);
    assert!(exposure.fix.contains("OLLAMA_HOST") && exposure.snippet.is_some(), "{exposure:?}");
    assert_eq!(server.process.as_deref(), Some("ollama.exe"));
    t.listeners = Some(vec![owner("127.0.0.1"), owner("::1")]);
    assert!(scan_now(&t).await.server(Provider::Ollama).unwrap().exposure.is_none(), "loopback only is fine");
    for (address, beyond) in [
        ("0.0.0.0", true),
        ("*", true),
        ("192.168.1.20", true),
        ("127.0.0.1", false),
        ("[::1]", false),
        ("::1", false),
        ("localhost", false),
        ("fe80::1%3", true),
    ] {
        assert_eq!(beyond_loopback(address), beyond, "{address}");
    }
}

#[tokio::test]
async fn model_runner_lists_its_models_and_their_sizes() {
    let (runner, _) = stand_in(vec![("GET", "/models", ok_json("model-runner/models.json"))]).await;
    let view = scan_now(&targets(&[(Provider::ModelRunner, &runner)]).await).await;
    let server = view.server(Provider::ModelRunner).unwrap();
    assert_eq!((server.api.clone(), server.manages), (format!("{runner}/engines/v1"), true));
    let smollm = server.models.iter().find(|m| m.id == "ai/smollm2:latest").unwrap();
    assert_eq!((smollm.parameters.as_deref(), smollm.quantization.as_deref(), smollm.size_bytes), (Some("361.82M"), Some("IQ2_XXS/Q4_K_M"), Some(268_802_457)));
    let minilm = server.models.iter().find(|m| m.id == "ai/all-minilm:latest").unwrap();
    assert_eq!((minilm.kind, minilm.family.as_deref()), (ModelKind::Embedding, Some("bert")));
}

#[tokio::test]
async fn lm_studio_says_more_through_its_own_api_and_less_before_0_4() {
    let (v1, _) =
        stand_in(vec![("GET", "/v1/models", ok_json("lm-studio/v1-openai-models.json")), ("GET", "/api/v1/models", ok_json("lm-studio/v1-models.json"))]).await;
    let view = scan_now(&targets(&[(Provider::LmStudio, &v1)]).await).await;
    let models = &view.server(Provider::LmStudio).unwrap().models;
    let qwen = models.iter().find(|m| m.id == "qwen/qwen3-4b-2507").unwrap();
    assert_eq!(
        (qwen.tools, qwen.size_bytes, qwen.context_length, qwen.loaded.as_ref().and_then(|l| l.context)),
        (Some(true), Some(2_497_280_256), Some(262_144), Some(4096))
    );
    assert_eq!(qwen.fit.context, Some(4096), "the context it's loaded with");
    let embed = models.iter().find(|m| m.id.starts_with("text-embedding")).unwrap();
    assert_eq!(embed.kind, ModelKind::Embedding);

    let (v0, _) =
        stand_in(vec![("GET", "/v1/models", ok_json("lm-studio/v1-openai-models.json")), ("GET", "/api/v0/models", ok_json("lm-studio/v0-models.json"))]).await;
    let view = scan_now(&targets(&[(Provider::LmStudio, &v0)]).await).await;
    let models = &view.server(Provider::LmStudio).unwrap().models;
    assert_eq!(models.len(), 3);
    assert!(models.iter().any(|m| m.id == "meta-llama-3.1-8b-instruct" && m.loaded.is_some() && m.quantization.as_deref() == Some("Q4_K_M")));
    assert!(models.iter().any(|m| m.id == "text-embedding-nomic-embed-text-v1.5" && m.kind == ModelKind::Embedding));

    let (names, _) = stand_in(vec![("GET", "/v1/models", ok_json("lm-studio/v1-openai-models.json"))]).await;
    let view = scan_now(&targets(&[(Provider::LmStudio, &names)]).await).await;
    let server = view.server(Provider::LmStudio).unwrap();
    assert_eq!((server.models.len(), server.note.is_some()), (2, true), "names only, and a note saying why");

    let (locked, _) = stand_in(vec![("GET", "/v1/models", Answer(401, "application/json", r#"{"error":"Missing API token"}"#.into()))]).await;
    let view = scan_now(&targets(&[(Provider::LmStudio, &locked)]).await).await;
    let server = view.server(Provider::LmStudio).unwrap();
    assert_eq!((&server.state, server.models.len()), (&ServerState::NeedsKey, 0));
}

#[tokio::test]
async fn llama_cpp_is_told_from_another_server_on_its_port() {
    let (llama, _) = stand_in(vec![("GET", "/props", ok_json("llama-cpp/props.json")), ("GET", "/v1/models", ok_json("llama-cpp/v1-models.json"))]).await;
    let view = scan_now(&targets(&[(Provider::LlamaCpp, &llama)]).await).await;
    let server = view.server(Provider::LlamaCpp).unwrap();
    assert_eq!((&server.state, server.version.as_deref()), (&ServerState::Running, Some("b6201-0d1d1a5f")));
    let model = &server.models[0];
    assert_eq!(
        (model.id.as_str(), model.parameters.as_deref(), model.size_bytes, model.context_length),
        ("Qwen2.5-0.5B-Instruct-Q4_K_M.gguf", Some("494M"), Some(397_805_568), Some(32768))
    );
    assert_eq!(model.loaded.as_ref().and_then(|l| l.context), Some(4096));

    let (vite, _) = stand_in(vec![("GET", "/props", Answer(200, "text/html", fixture("llama-cpp/not-llama.html")))]).await;
    let view = scan_now(&targets(&[(Provider::LlamaCpp, &vite)]).await).await;
    assert_eq!(view.server(Provider::LlamaCpp).unwrap().state, ServerState::NotFound, "a dev server on 8080 isn't llama.cpp");
}

#[tokio::test]
async fn podman_ai_lab_reads_like_ollama() {
    let (lab, asked) = stand_in(vec![
        ("GET", "/api/version", ok_json("ai-lab/version.json")),
        ("GET", "/api/tags", ok_json("ai-lab/tags.json")),
        ("GET", "/api/ps", ok_json("ai-lab/ps.json")),
    ])
    .await;
    let view = scan_now(&targets(&[(Provider::AiLab, &lab)]).await).await;
    let server = view.server(Provider::AiLab).unwrap();
    assert_eq!((server.version.as_deref(), server.models.len(), server.manages), (Some("1.9.0"), 1, false));
    assert_eq!(server.models[0].id, "ibm-granite/granite-4.0-micro-GGUF");
    assert!(!asked.lock().unwrap().iter().any(|(_, p, _)| p == "/api/show"), "AI Lab answers /api/show with nothing");
}

#[tokio::test]
async fn foundry_local_is_found_through_its_cli_and_read_over_http() {
    assert_eq!(foundry::parse_status(&fixture("foundry-local/status.txt")), foundry::Lookup::At("http://127.0.0.1:5273".into()));
    assert_eq!(foundry::parse_status(&fixture("foundry-local/status-stopped.txt")), foundry::Lookup::NotRunning);
    assert_eq!(foundry::parse_status("running on http://10.0.0.5:5273"), foundry::Lookup::NotRunning, "only an address on this computer");
    let (address, _) = stand_in(vec![
        ("GET", "/openai/models", ok_json("foundry-local/openai-models.json")),
        ("GET", "/openai/loadedmodels", ok_json("foundry-local/loadedmodels.json")),
        ("GET", "/foundry/list", ok_json("foundry-local/foundry-list.json")),
    ])
    .await;
    let mut t = targets(&[]).await;
    t.foundry = foundry::Lookup::At(address.clone());
    let view = scan_now(&t).await;
    let server = view.server(Provider::FoundryLocal).unwrap();
    assert_eq!((&server.state, server.address.as_str()), (&ServerState::Running, address.as_str()));
    let phi = server.models.iter().find(|m| m.id == "Phi-4-mini-instruct-generic-cpu:5").unwrap();
    assert_eq!((phi.size_bytes, phi.tools, phi.loaded.is_some()), (Some(4915 << 20), Some(true), false));
    let qwen = server.models.iter().find(|m| m.id.starts_with("qwen2.5")).unwrap();
    assert_eq!((qwen.tools, qwen.loaded.is_some()), (Some(false), true));
    t.foundry = foundry::Lookup::Checking;
    assert_eq!(scan_now(&t).await.server(Provider::FoundryLocal).unwrap().state, ServerState::Checking);
}

#[test]
fn an_ollama_pull_reports_each_layer_until_it_succeeds() {
    let mut progress = PullProgress::default();
    let mut reported = 0;
    for line in fixture("ollama-0.40.26/pull-smollm.ndjson").lines() {
        if ollama::apply(&mut progress, line).unwrap() {
            reported += 1;
        }
    }
    assert!(reported > 20, "{reported}");
    assert_eq!(progress.message.as_deref(), Some("Pulled"));
    assert_eq!(progress.layers.len(), 5, "the weights, template, license, parameters and config");
    assert!(progress.layers.iter().all(|l| l.phase == LayerPhase::Done));
    let weights = progress.layers.iter().find(|l| l.id.starts_with("eb2c714d40d4")).unwrap();
    assert_eq!((weights.total_bytes, weights.current_bytes), (Some(91_727_296), Some(91_727_296)));

    let mut missing = PullProgress::default();
    let error = fixture("ollama-0.40.26/pull-missing.ndjson").lines().map(|l| ollama::apply(&mut missing, l)).find_map(Result::err).unwrap();
    assert!(error.to_string().contains("library has no model by that name"), "{error}");
}

#[test]
fn a_model_runner_pull_reports_its_layers_and_errors() {
    let mut progress = PullProgress::default();
    for line in fixture("model-runner/create.ndjson").lines() {
        runner::apply(&mut progress, line).unwrap();
    }
    assert_eq!((progress.layers.len(), progress.message.as_deref()), (2, Some("Pulled")));
    assert!(progress.layers.iter().all(|l| l.phase == LayerPhase::Done && l.current_bytes == l.total_bytes));
    let mut failing = PullProgress::default();
    let error = fixture("model-runner/create-missing.ndjson").lines().map(|l| runner::apply(&mut failing, l)).find_map(Result::err).unwrap();
    assert!(error.to_string().starts_with("Docker Model Runner couldn't pull it: pulling ai/nope:latest"), "{error}");
}

#[tokio::test]
async fn pulls_stream_progress_and_end_with_the_last_report() {
    let (ollama, asked) = stand_in(vec![("POST", "/api/pull", Answer(200, "application/x-ndjson", fixture("ollama-0.40.26/pull-smollm.ndjson")))]).await;
    let mut reports: Vec<(PullProgress, bool)> = Vec::new();
    ollama::pull(&ollama, "smollm:135m", &mut |p, last| reports.push((p.clone(), last))).await.unwrap();
    assert_eq!(asked.lock().unwrap()[0].2, json!({ "model": "smollm:135m", "stream": true }));
    let (last, forced) = reports.last().unwrap();
    assert!(*forced && last.message.as_deref() == Some("Pulled"));

    let (missing, _) = stand_in(vec![("POST", "/api/pull", Answer(200, "application/x-ndjson", fixture("ollama-0.40.26/pull-missing.ndjson")))]).await;
    let error = ollama::pull(&missing, "no-such-model-xyz:1b", &mut |_, _| {}).await.unwrap_err();
    assert!(error.to_string().contains("library has no model"), "{error}");

    let (runner, asked) = stand_in(vec![("POST", "/models/create", Answer(200, "application/json", fixture("model-runner/create.ndjson")))]).await;
    runner::pull(&runner, "ai/smollm2", &mut |_, _| {}).await.unwrap();
    assert_eq!(asked.lock().unwrap()[0].2, json!({ "from": "ai/smollm2" }));
}

#[test]
fn ollamas_chat_says_how_fast_it_answered() {
    let mut chat = ollama::Chat::default();
    let mut text = String::new();
    for (i, line) in fixture("ollama-0.40.26/chat-smollm.ndjson").lines().enumerate() {
        if let Some(t) = chat.take(line, 1000 + i as u32 * 10).unwrap() {
            text.push_str(&t);
        }
    }
    let result = chat.result.unwrap();
    assert!(result.reply.starts_with("The container image"), "{}", result.reply);
    assert_eq!(text.trim(), result.reply);
    assert_eq!((result.tokens, result.load_ms, result.first_token_ms, result.cut_short), (Some(64), Some(788), Some(1000), true));
    let rate = result.tokens_per_second.unwrap();
    assert!((rate - 64.0 / 11.601_159).abs() < 0.01, "{rate}");
}

#[test]
fn an_openai_stream_reads_usage_and_the_servers_own_timings() {
    let mut stream = openai::Stream::default();
    for (i, line) in fixture("ollama-0.40.26/v1-chat-smollm.sse").lines().enumerate() {
        stream.take(line, 500 + i as u32).unwrap();
    }
    assert!(stream.done);
    let result = stream.result(5008);
    assert_eq!((result.tokens, result.cut_short, result.first_token_ms), (Some(64), true, Some(500)));
    assert!((result.tokens_per_second.unwrap() - 12.944_983).abs() < 0.001, "the server's predicted_per_second");
    // Without usage or timings, chunks are counted over the time between the first and the last.
    let mut bare = openai::Stream::default();
    for (ms, word) in [(100, "a"), (200, "b"), (300, "c")] {
        bare.take(&format!(r#"data: {{"choices":[{{"delta":{{"content":"{word}"}}}}]}}"#), ms).unwrap();
    }
    let result = bare.result(400);
    assert_eq!((result.tokens, result.tokens_per_second), (Some(3), Some(10.0)));
}

#[tokio::test]
async fn test_refuses_an_embedding_model_and_names_a_missing_one() {
    let (ollama, _) = stand_in(vec![("POST", "/api/chat", Answer(400, "application/json", fixture("ollama-0.40.26/chat-minilm.json")))]).await;
    let error = ollama::chat(&ollama, "all-minilm:22m", &mut |_| {}).await.unwrap_err();
    assert!(error.to_string().contains("embedding model"), "{error}");
    let (missing, _) = stand_in(vec![("POST", "/api/chat", Answer(404, "application/json", fixture("ollama-0.40.26/chat-missing.json")))]).await;
    assert!(ollama::chat(&missing, "nope:1b", &mut |_| {}).await.unwrap_err().to_string().contains("Pull it first"));
    let (openai, asked) =
        stand_in(vec![("POST", "/v1/chat/completions", Answer(200, "text/event-stream", fixture("ollama-0.40.26/v1-chat-smollm.sse")))]).await;
    let mut shown = String::new();
    let result = openai::chat(&format!("{openai}/v1"), "smollm:135m", &mut |t| shown.push_str(t)).await.unwrap();
    assert_eq!((result.tokens, result.prompt.as_str()), (Some(64), PROMPT));
    assert_eq!(shown.trim(), result.reply);
    let body = asked.lock().unwrap()[0].2.clone();
    assert_eq!(
        (body["max_tokens"].as_u64(), body["stream"].as_bool(), body["messages"][0]["content"].as_str()),
        (Some(MAX_TOKENS as u64), Some(true), Some(PROMPT))
    );
}

#[tokio::test]
async fn remove_goes_to_the_server_that_keeps_the_model() {
    let (ollama, asked) = stand_in(vec![("DELETE", "/api/delete", Answer(200, "application/json", String::new()))]).await;
    ollama::remove(&ollama, "smollm:135m").await.unwrap();
    assert_eq!(asked.lock().unwrap()[0].2, json!({ "model": "smollm:135m" }));
    let (gone, _) = stand_in(vec![("DELETE", "/api/delete", Answer(404, "application/json", fixture("ollama-0.40.26/delete-missing.json")))]).await;
    assert!(ollama::remove(&gone, "all-minilm:22m").await.unwrap_err().to_string().contains("doesn't have all-minilm:22m"));
    let (runner, asked) = stand_in(vec![("DELETE", "/models/ai/smollm2:latest", Answer(200, "application/json", String::new()))]).await;
    runner::remove(&runner, "ai/smollm2:latest").await.unwrap();
    assert_eq!(asked.lock().unwrap()[0].1, "/models/ai/smollm2:latest");
}

#[test]
fn addresses_and_names_from_the_window_are_checked() {
    assert_eq!(loopback_address("http://127.0.0.1:11434").unwrap(), "http://127.0.0.1:11434");
    assert_eq!(loopback_address("http://localhost:1234/").unwrap(), "http://127.0.0.1:1234");
    assert_eq!(loopback_address("http://[::1]:8080").unwrap(), "http://[::1]:8080");
    for bad in [
        "https://127.0.0.1:11434",
        "http://192.168.1.5:11434",
        "http://example.com:80",
        "http://127.0.0.1",
        "http://127.0.0.1:11434/api",
        "http://u:p@127.0.0.1:1",
        "file:///etc",
        "127.0.0.1:11434",
    ] {
        assert!(loopback_address(bad).is_err(), "{bad}");
    }
    for good in [
        "llama3.2:1b",
        "ai/smollm2:360M-Q4_K_M",
        "hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M",
        "Phi-4-mini-instruct-generic-cpu:5",
        "qwen/qwen3-4b-2507",
    ] {
        assert_eq!(model_name(good).unwrap(), good);
    }
    for bad in ["", "--rm", "/etc/passwd", "../x", "a b", "a;b", "x\ny", ".hidden", "ai//x"] {
        assert!(model_name(bad).is_err(), "{bad:?}");
    }
    assert_eq!(Provider::parse("Model-Runner"), Some(Provider::ModelRunner));
    assert_eq!(Provider::parse("docker"), None);
}

#[test]
fn ollama_host_points_the_scan_at_another_port_on_this_computer() {
    for (value, port) in [
        ("127.0.0.1:11435", Some(11435)),
        ("http://localhost:9999/", Some(9999)),
        ("0.0.0.0:11434", Some(11434)),
        (":11500", Some(11500)),
        ("192.168.1.5:11434", None),
        ("ollama.lan:11434", None),
        ("nonsense", None),
    ] {
        assert_eq!(ollama_port(value), port, "{value}");
    }
    assert_eq!(
        candidates(Provider::Ollama, Some("127.0.0.1:11435")),
        ["http://127.0.0.1:11435", "http://[::1]:11435", "http://127.0.0.1:11434", "http://[::1]:11434"]
    );
    assert_eq!(candidates(Provider::LmStudio, Some("127.0.0.1:11435")), ["http://127.0.0.1:1234", "http://[::1]:1234"]);
}

#[test]
fn the_ollama_clis_progress_bars_become_a_few_lines() {
    let mut cli = ollama::CliPull::new();
    let lines: Vec<String> = fixture("ollama-0.40.26/exec-pull.txt").lines().flat_map(|l| cli.lines(l)).collect();
    assert_eq!(lines.first().map(String::as_str), Some("pulling 797b70c4edf8: 2% of 45 MB"));
    assert!(lines.len() <= 10, "{lines:#?}");
    for step in ["verifying sha256 digest", "writing manifest", "success"] {
        assert_eq!(lines.iter().filter(|l| *l == step).count(), 1, "{step} once in {lines:#?}");
    }
    assert_eq!(compose::ollama_list(&fixture("ollama-0.40.26/list.txt")), ["all-minilm:22m".to_string(), "smollm:135m".to_string()].into_iter().collect());
}

#[test]
fn model_runner_status_and_lists_read_as_docker_compose_reads_them() {
    let off = runner::status(&fixture("model-runner/status-desktop-off.json")).unwrap();
    assert!(!off.running);
    let on = runner::status(&format!("Note: something first\n{}", fixture("model-runner/status-engine.json"))).unwrap();
    assert_eq!((on.running, on.endpoint.as_str()), (true, "http://172.17.0.1:12434/v1/"));
    let tags = runner::tags(&fixture("model-runner/ls.json"));
    assert!(tags.contains(&"docker.io/ai/smollm2:360M-Q4_K_M".to_string()) && tags.contains(&"docker.io/ai/all-minilm:latest".to_string()), "{tags:?}");
    assert!(tags.contains(&"huggingface.co/bartowski/smollm2-135m-instruct-gguf:Q4_K_M".to_string()), "{tags:?}");
    for (given, normalized) in [
        ("ai/smollm2", "docker.io/ai/smollm2:latest"),
        ("ai/smollm2:360M-Q4_K_M", "docker.io/ai/smollm2:360M-Q4_K_M"),
        ("docker.io/ai/smollm2:latest", "docker.io/ai/smollm2:latest"),
        ("smollm2", "docker.io/library/smollm2:latest"),
        ("hf.co/Org/Model-GGUF:Q4_K_M", "huggingface.co/org/model-gguf:Q4_K_M"),
        ("huggingface.co/Org/Model-GGUF", "huggingface.co/org/model-gguf:latest"),
        ("registry.example.com:5000/team/model:v2", "registry.example.com:5000/team/model:v2"),
        ("ai/x@sha256:abc", "docker.io/ai/x@sha256:abc"),
    ] {
        assert_eq!(runner::normalize(given), normalized, "{given}");
    }
}

#[test]
fn batches_hold_text_for_100_ms() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = sent.clone();
    let mut batch = Batcher::new(move |t: String| log.lock().unwrap().push(t));
    batch.push("a");
    batch.push("b");
    assert!(sent.lock().unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(110));
    batch.push("c");
    batch.push("d");
    batch.flush();
    assert_eq!(*sent.lock().unwrap(), ["abc", "d"]);
}
