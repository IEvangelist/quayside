//! The commands behind Settings > Registries > Mirrors.

use serde::Serialize;
use tauri::{State, ipc::Channel};

use super::{
    Mirror, SavedRegistry, Upstream, Usage,
    engines::{self, EngineMirrors},
    probe::{self, MirrorHealth, MirrorReport},
};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
        proxy::commands::backend,
    },
    state::AppState,
};

/// One mirror, with what Quayside's reads found there since it started.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorView {
    #[serde(flatten)]
    pub mirror: Mirror,
    pub usage: Usage,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamView {
    pub upstream: String,
    pub label: String,
    pub mirrors: Vec<MirrorView>,
    pub locked: bool,
    pub source: Option<String>,
}

/// What the organization's policy does to the list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyView {
    /// The registries it names can't change here; otherwise it's where Quayside starts.
    pub locked: bool,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorsView {
    pub registries: Vec<UpstreamView>,
    pub policy: Option<PolicyView>,
}

fn upstream_view(u: Upstream) -> UpstreamView {
    UpstreamView {
        mirrors: u.mirrors.into_iter().map(|m| MirrorView { usage: super::usage(&m), mirror: m }).collect(),
        upstream: u.upstream,
        label: u.label,
        locked: u.locked,
        source: u.source,
    }
}

/// The list as it applies now. Reads nothing over the network.
pub fn view() -> MirrorsView {
    let policy = super::managed(&crate::policy::current()).map(|m| PolicyView { locked: m.locked, source: m.source });
    MirrorsView { registries: super::effective().into_iter().map(upstream_view).collect(), policy }
}

fn io(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

#[crate::telemetry::command]
pub async fn registry_mirrors_get() -> EngineResult<MirrorsView> {
    Ok(view())
}

/// Saves the whole list, in order. Registries the organization locks have to come back as they are.
#[crate::telemetry::command]
pub async fn registry_mirrors_save(state: State<'_, AppState>, registries: Vec<SavedRegistry>) -> EngineResult<MirrorsView> {
    if registries.len() > super::MAX_REGISTRIES * 2 || registries.iter().any(|r| r.mirrors.len() > super::MAX_MIRRORS * 2) {
        return Err(EngineError::InvalidInput("That's more mirrors than Quayside keeps.".into()));
    }
    let dir = state.data_dir();
    let count = registries.iter().map(|r| r.mirrors.len()).sum::<usize>();
    let result = tokio::task::spawn_blocking(move || super::save(&dir, &super::Saved { registries })).await.map_err(io)?;
    crate::telemetry::outcome("registry.mirrors-saved", "Registry mirrors saved", &[("quayside.mirrors", count.to_string())], &result);
    result.map_err(EngineError::InvalidInput)?;
    Ok(view())
}

/// Every mirror's health, kept for ten minutes unless `refresh`.
#[crate::telemetry::command]
pub async fn registry_mirrors_health(refresh: bool) -> EngineResult<Vec<MirrorHealth>> {
    Ok(probe::health(&super::effective(), refresh).await)
}

/// Tests one mirror of `upstream`, saved or not, sending the report as it fills in. Cancel with
/// `job_cancel`.
#[crate::telemetry::command]
pub async fn registry_mirror_test(
    state: State<'_, AppState>,
    upstream: String,
    url: String,
    job_id: String,
    on_report: Channel<MirrorReport>,
) -> EngineResult<MirrorReport> {
    let upstream = super::parse_upstream(&upstream).map_err(EngineError::InvalidInput)?;
    let mirror = super::parse_mirror(&url).map_err(EngineError::InvalidInput)?;
    let target = super::effective().into_iter().find(|u| u.upstream == upstream).unwrap_or_else(|| Upstream {
        label: super::label(&upstream),
        upstream: upstream.clone(),
        mirrors: Vec::new(),
        locked: false,
        source: None,
    });
    let token = state.start_job(&job_id)?;
    let send = move |report: &MirrorReport| {
        let _ = on_report.send(report.clone());
    };
    let result = tokio::select! {
        report = probe::test(&mirror, &target, &send) => Ok(report),
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    if let Ok(report) = &result {
        let verdict = report.verdict.as_ref().map(|v| format!("{:?}", v.status)).unwrap_or_default();
        crate::telemetry::event(
            crate::telemetry::Level::Info,
            "registry.mirror-tested",
            format_args!("Tested the mirror {} for {upstream}: {verdict}", mirror.host),
            &[("quayside.mirror", mirror.host.clone())],
        );
    }
    result
}

/// Trusts the certificate the last Test found the mirror presents, alongside the system's.
#[crate::telemetry::command]
pub async fn registry_mirror_trust(state: State<'_, AppState>, fingerprint: String) -> EngineResult<MirrorsView> {
    let der = probe::offered(fingerprint.trim())
        .ok_or_else(|| EngineError::InvalidInput("Test the mirror again: that certificate is no longer the one it shows.".into()))?;
    crate::http::commands::add(&state.data_dir(), der, "mirror").await?;
    Ok(view())
}

/// One engine's mirrors, for its row in Settings > Registries. Kept for a minute unless `refresh`;
/// Settings asks when it opens, and nothing polls.
#[crate::telemetry::command]
pub async fn registry_mirrors_engine_status(state: State<'_, AppState>, engine: EngineKind, refresh: bool) -> EngineResult<EngineMirrors> {
    if !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("{} doesn't run on this computer.", engine.display_name())));
    }
    match engine {
        EngineKind::Wslc => return Ok(engines::wslc_state()),
        EngineKind::Apple => return Ok(engines::apple_state()),
        EngineKind::WindowsContainers => return Ok(engines::windows_state()),
        EngineKind::Docker | EngineKind::Podman => {}
    }
    Ok(match backend(&state, engine, refresh).await {
        Ok(backend) => engines::status(&backend, refresh).await,
        Err(reason) => EngineMirrors::stopped(engine, &reason),
    })
}

/// Writes Quayside's mirrors into an engine, after its preview, and has it read them. Running
/// containers keep running. `restart` is there for the shared Apply dialog; mirrors never need one.
#[crate::telemetry::command]
pub async fn registry_mirrors_engine_apply(state: State<'_, AppState>, engine: EngineKind, restart: bool) -> EngineResult<EngineMirrors> {
    let _ = restart;
    if !matches!(engine, EngineKind::Docker | EngineKind::Podman) || !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("Quayside can't set {}'s mirrors.", engine.display_name())));
    }
    let backend = backend(&state, engine, false).await.map_err(|detail| EngineError::NotReady { engine: engine.display_name().into(), detail })?;
    engines::apply(&backend).await
}
