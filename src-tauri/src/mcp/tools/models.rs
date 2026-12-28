//! The models tools (Labs flag `local-models`): the model servers on this computer and their
//! models, for an agent wiring an app to a local model, and a pull into Ollama or Docker Model
//! Runner once the user allows it. Removing a model, testing one and using one for Quayside's AI
//! stay with the user, on the Models page.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, JobEvent, Spec, Stop, ask_with};
use crate::{
    engine::model::{EngineKind, PullProgress},
    models::{self, Provider, ServerState},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PullArgs {
    model: String,
    server: String,
}

/// The servers that answer and their models, compactly: what an agent needs to point an app at one.
pub(super) async fn list(_ctx: &Ctx) -> Result<Value, Stop> {
    let view = models::scan(false).await;
    let servers: Vec<Value> = view
        .servers
        .iter()
        .filter(|s| s.state != ServerState::NotFound)
        .map(|s| {
            let models: Vec<Value> = s
                .models
                .iter()
                .map(|m| {
                    json!({
                        "id": m.id,
                        "kind": m.kind,
                        "parameters": m.parameters,
                        "quantization": m.quantization,
                        "size_bytes": m.size_bytes,
                        "context_length": m.context_length,
                        "tools": m.tools,
                        "loaded": m.loaded.is_some(),
                        "gpu_fit": m.fit.lamp,
                    })
                })
                .collect();
            json!({
                "server": s.provider.id(),
                "name": s.name,
                "state": s.state,
                "openai_base_url": s.api,
                "version": s.version,
                "models": models,
                "open_to_network": s.exposure.as_ref().map(|e| e.listens.clone()),
                "note": s.note,
            })
        })
        .collect();
    let missing: Vec<&str> = view.servers.iter().filter(|s| s.state == ServerState::NotFound).map(|s| s.provider.id()).collect();
    Ok(json!({ "servers": servers, "not_running": missing, "gpu": view.gpu }))
}

pub(super) async fn pull(ctx: &Ctx, spec: &Spec, a: PullArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let model = models::model_name(&a.model).map_err(|e| Stop::Invalid(e.to_string()))?;
    let provider = Provider::parse(&a.server)
        .filter(|p| p.manages())
        .ok_or_else(|| Stop::Invalid("server is ollama or model-runner: Quayside pulls into those two.".into()))?;
    let view = models::scan(false).await;
    let server = view
        .server(provider)
        .filter(|s| s.running())
        .cloned()
        .ok_or_else(|| Stop::Invalid(format!("{} isn't running on this computer. list_models says which servers are.", provider.name())))?;
    if server.models.iter().any(|m| m.id == model) {
        return Ok(format!("{} already has {model}.", server.name));
    }
    let engine = ctx.host.active().unwrap_or(EngineKind::Docker);
    let detail = format!("{} downloads {model} to this computer and keeps it with its other models, which can take a few gigabytes.", server.name);
    ask_with(ctx, spec, engine, &format!("models:{}", provider.id()), format!("Pull {model} into {}?", server.name), detail, None, consent).await?;
    let job = Job::start(ctx, engine, "pull", format!("Pull {model} into {}", server.name), format!("Pulled {model} into {}", server.name))?;
    let mut sent: Option<Instant> = None;
    let mut report = |progress: &PullProgress, force: bool| {
        if force || sent.is_none_or(|at| at.elapsed() >= Duration::from_millis(150)) {
            sent = Some(Instant::now());
            job.host.job(JobEvent::Progress { job_id: job.id.clone(), progress: progress.clone() });
        }
    };
    let result = tokio::select! {
        r = models::pull(&server, &model, &mut report) => r,
        () = job.token.cancelled() => Err(crate::engine::error::EngineError::Cancelled),
    };
    models::forget();
    job.finish(&result);
    result?;
    Ok(format!("Pulled {model} into {}. Apps reach it at {} as model {model}.", server.name, server.api))
}
