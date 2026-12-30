//! Live tests for local models on each engine: Ollama in a container, from a small build of it
//! (alpine/ollama, 49 MB), with the smallest chat model its library has (smollm:135m, 92 MB). Each
//! test removes the containers, volumes and models it made.
//!
//! ```text
//! cargo test --lib -- --ignored models::live --test-threads=1
//! ```

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{ModelKind, Provider, Targets, compose::OLLAMA_VOLUME, fit::GpuBudget, foundry, ollama, openai, pull, scan_now, test_model};
use crate::{
    engine::{Backend, ObjectType, compose, model::EngineKind},
    live::{self, ALPINE, Made, ensure_image, on_every_engine, run, temp_dir},
};

/// Ollama 0.40.26 without its GPU libraries, for linux/amd64 and linux/arm64.
const OLLAMA: &str = "docker.io/alpine/ollama@sha256:59b084694d642e81c57ede5b21a917c26a49cab4233a84c5c539d38188681acf";
const MODEL: &str = "smollm:135m";

/// A host port for this engine, so one engine's leftovers can't block another's.
fn port(b: &Backend) -> u16 {
    21434
        + match b.kind {
            EngineKind::Wslc => 0,
            EngineKind::Docker => 100,
            EngineKind::Podman => 200,
            EngineKind::Apple => 300,
            EngineKind::WindowsContainers => 400,
        }
}

/// A scan that looks for Ollama at `address` and nowhere else.
fn only_ollama(address: &str) -> Targets {
    let mut targets = Targets { foundry: foundry::Lookup::NotInstalled, gpu: Some(GpuBudget::default()), ..Targets::default() };
    targets.addresses.insert(Provider::Ollama, vec![address.to_string()]);
    targets
}

on_every_engine!(ollama_in_a_container_pulls_answers_and_removes, compose_models_run_on_ollama);

async fn ollama_in_a_container_pulls_answers_and_removes(b: Backend) {
    let engine = b.kind.display_name();
    let name: &str = &live::name();
    let _ = b.remove(ObjectType::Container, name, true).await;
    ensure_image(&b, OLLAMA).await;
    let address = format!("http://127.0.0.1:{}", port(&b));
    run(&b, &["run", "-d", "--name", name, "-p", &format!("127.0.0.1:{}:11434", port(&b)), OLLAMA]).await;
    let targets = only_ollama(&address);

    let started = Instant::now();
    let server = loop {
        let view = scan_now(&targets).await;
        let server = view.server(Provider::Ollama).cloned().unwrap();
        if server.running() {
            eprintln!(
                "{engine}: Ollama {} answered after {:.1} s; the scan took {} ms",
                server.version.as_deref().unwrap_or("?"),
                started.elapsed().as_secs_f64(),
                view.took_ms
            );
            break server;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{engine}: Ollama didn't answer at {address}: {server:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert!(server.version.is_some() && server.models.is_empty(), "{server:?}");
    assert!(server.exposure.is_none(), "published on 127.0.0.1 only: {:?}", server.exposure);

    let pulling = Instant::now();
    let mut last = None;
    pull(&server, MODEL, &mut |progress, _| last = Some(progress.clone())).await.unwrap_or_else(|e| panic!("{engine}: pulling {MODEL}: {e} {:?}", e.detail()));
    let last = last.expect("the pull reported its progress");
    assert!(!last.layers.is_empty(), "{last:?}");
    eprintln!("{engine}: pulled {MODEL} in {:.1} s", pulling.elapsed().as_secs_f64());

    let view = scan_now(&targets).await;
    let listed = view.server(Provider::Ollama).unwrap();
    let model = listed.models.iter().find(|m| m.id == MODEL).cloned().unwrap_or_else(|| panic!("{MODEL} is listed after the pull: {listed:?}"));
    assert_eq!((model.kind, model.context_length, model.quantization.as_deref()), (ModelKind::Chat, Some(2048), Some("Q4_0")));
    assert!(model.size_bytes.is_some_and(|s| (50_000_000..200_000_000).contains(&s)), "{model:?}");

    let mut streamed = String::new();
    let tested = test_model(&server, MODEL, &mut |text| streamed.push_str(text)).await.unwrap();
    assert!(!tested.reply.trim().is_empty() && tested.reply == streamed, "{tested:?}");
    assert!(tested.tokens.is_some_and(|t| t > 0) && tested.tokens_per_second.is_some(), "{tested:?}");
    eprintln!(
        "{engine}: Test answered {} tokens at {:.0} tokens/s, the first after {} ms (loading took {} ms)",
        tested.tokens.unwrap_or_default(),
        tested.tokens_per_second.unwrap_or_default(),
        tested.first_token_ms.unwrap_or_default(),
        tested.load_ms.unwrap_or_default()
    );
    let through_openai = openai::chat(&listed.api, MODEL, &mut |_| {}).await.unwrap();
    assert!(!through_openai.reply.trim().is_empty(), "the OpenAI-style API answers too: {through_openai:?}");

    ollama::remove(&address, MODEL).await.unwrap();
    assert!(scan_now(&targets).await.server(Provider::Ollama).unwrap().models.is_empty());
    let again = ollama::remove(&address, MODEL).await.unwrap_err();
    assert!(again.to_string().contains("doesn't have"), "{again}");
    b.remove(ObjectType::Container, name, true).await.unwrap();
}

/// An app whose compose file declares a model: Quayside adds Ollama to it, pulls the model before
/// the service that uses it starts, and hands that service the address and name. Taking the app
/// down, volumes and all, leaves the models every app shares.
async fn compose_models_run_on_ollama(b: Backend) {
    let engine = b.kind.display_name();
    if super::compose::runner_status(&b).await.is_some() {
        eprintln!("skipped: Docker Model Runner serves models on this engine, so Quayside wouldn't add Ollama");
        return;
    }
    ensure_image(&b, ALPINE).await;
    // The models volume every app shares: one this engine had stays, and one the test makes goes
    // when it ends, however it ends.
    let had_volume = b.volumes().await.unwrap().iter().any(|v| v.name == OLLAMA_VOLUME);
    if !had_volume {
        live::made(Made::Volume(OLLAMA_VOLUME.into()));
    }
    let dir = temp_dir("models");
    let file = dir.join("compose.yaml");
    let app = live::name();
    let text = format!(
        "name: {app}\nservices:\n  ask:\n    image: {ALPINE}\n    command: [\"sleep\", \"3600\"]\n    models:\n      llm:\n        endpoint_var: LLM_URL\n        model_var: LLM_MODEL\nmodels:\n  llm:\n    model: ai/smollm2:135M-Q4_K_M\n    x-ollama-model: {MODEL}\n"
    );
    std::fs::write(&file, text).unwrap();
    let project = compose::load(&file).unwrap();
    let name = project.name.clone();
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let _ = crate::apps::down(&b, &name, Some(&project), true, &token, &mut log).await;

    super::compose::set_image(Some(OLLAMA));
    super::compose::set_on(Some(true));
    let started = Instant::now();
    let mut said = Vec::new();
    let up = crate::apps::up(&b, &project, false, &token, &mut |line| {
        eprintln!("  {line}");
        said.push(line);
    })
    .await;
    super::compose::set_on(None);
    super::compose::set_image(None);
    up.unwrap_or_else(|e| panic!("{engine}: {e} {:?}", e.detail()));
    eprintln!("{engine}: the app and its model were up in {:.1} s", started.elapsed().as_secs_f64());
    assert!(said.iter().any(|l| l.contains(&format!("pulling {MODEL} into Ollama"))), "{said:?}");

    let (ask, ollama) = (format!("{name}-ask-1"), format!("{name}-ollama-1"));
    let env = run(&b, &["exec", &ask, "env"]).await;
    assert!(env.contains("LLM_URL=http://ollama:11434/v1/") && env.contains(&format!("LLM_MODEL={MODEL}")), "{env}");
    let listed = run(&b, &["exec", &ollama, "ollama", "list"]).await;
    assert!(listed.contains(MODEL), "{listed}");
    // The app reaches its model the way its code would: OpenAI's chat API at LLM_URL.
    let body = format!(r#"{{"model":"{MODEL}","messages":[{{"role":"user","content":"Say hi."}}],"max_tokens":8}}"#);
    let reply =
        run(&b, &["exec", &ask, "wget", "-qO-", "--header", "Content-Type: application/json", "--post-data", &body, "http://ollama:11434/v1/chat/completions"])
            .await;
    assert!(reply.contains("\"choices\""), "{reply}");

    crate::apps::down(&b, &name, Some(&project), true, &token, &mut log).await.unwrap();
    assert!(b.containers().await.unwrap().iter().all(|c| c.compose_project.as_deref() != Some(name.as_str())), "the app's containers, Ollama's too, are gone");
    assert!(b.volumes().await.unwrap().iter().any(|v| v.name == OLLAMA_VOLUME), "{OLLAMA_VOLUME} outlives the app");
    if !had_volume {
        b.remove(ObjectType::Volume, OLLAMA_VOLUME, false).await.unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}
