//! The commands behind Settings > Network.

use std::{path::Path, sync::Arc};

use serde::Serialize;
use tauri::{State, ipc::Channel};

use super::{
    Config,
    certs::{self, CertInfo},
    inspect::{self, Inspection},
    probe::{self, TestReport},
    route::{self, Note, host_port},
    settings::{Locks, Mode, NetworkSettings},
    system,
};
use crate::{
    engine::error::{EngineError, EngineResult},
    state::AppState,
};

/// Where the system's settings come from, and what this platform can do with them.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemView {
    /// "Windows proxy settings", "macOS network settings" or "your desktop's proxy settings".
    pub source: &'static str,
    /// Whether auto-config scripts work here; when they don't, `pac_reason` says why.
    pub pac: bool,
    pub pac_reason: Option<&'static str>,
    /// Proxy variables set in Quayside's environment, which System mode follows.
    pub variables: Vec<&'static str>,
}

/// How one of the usual addresses connects.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteView {
    pub id: &'static str,
    pub label: &'static str,
    pub host: String,
    /// `proxy.contoso.com:8080`, or nothing when it connects directly.
    pub proxy: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStatus {
    pub settings: NetworkSettings,
    pub locks: Locks,
    pub system: SystemView,
    /// A password for the proxy sign-in is in the credential store.
    pub signed_in: bool,
    pub credential_store: bool,
    pub routes: Vec<RouteView>,
    pub notes: Vec<Note>,
    pub certificates: Vec<CertInfo>,
    /// The bundle the tools get as `SSL_CERT_FILE`.
    pub bundle: Option<String>,
    pub tools: Vec<&'static str>,
}

const VARIABLES: [(&str, &str); 4] = [("HTTP_PROXY", "http_proxy"), ("HTTPS_PROXY", "https_proxy"), ("ALL_PROXY", "all_proxy"), ("NO_PROXY", "no_proxy")];

fn io(e: impl std::fmt::Display) -> EngineError {
    EngineError::Io(e.to_string())
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> EngineResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(io)
}

async fn status(data_dir: &Path) -> EngineResult<NetworkStatus> {
    let config = super::config();
    let dir = data_dir.to_path_buf();
    let certificates = blocking(move || certs::trusted(&dir, &super::policy_certs()).into_iter().map(|c| c.info).collect()).await?;
    let routes = super::routes(config.clone())
        .await
        .into_iter()
        .map(|(id, label, url, route)| RouteView { id, label, host: url.host_str().unwrap_or_default().to_string(), proxy: route.proxy().map(host_port) })
        .collect();
    Ok(NetworkStatus {
        settings: config.settings.clone(),
        locks: config.locks,
        system: SystemView {
            source: system::describe(),
            pac: system::PAC_SUPPORTED,
            pac_reason: (!system::PAC_SUPPORTED).then_some(system::PAC_UNSUPPORTED),
            variables: VARIABLES
                .iter()
                .filter(|(upper, lower)| [upper, lower].iter().any(|n| std::env::var_os(n).is_some_and(|v| !v.is_empty())))
                .map(|(upper, _)| *upper)
                .collect(),
        },
        signed_in: config.credentials().is_some(),
        credential_store: crate::ai::secrets::SUPPORTED,
        routes,
        notes: route::notes(),
        certificates,
        bundle: config.bundle.as_ref().map(|p| p.display().to_string()),
        tools: super::tools::TOOLS.to_vec(),
    })
}

/// Finds the proxies for the usual addresses again in the background, after a change.
fn warm_soon() {
    let _ = std::thread::Builder::new().name("network-warm".into()).spawn(super::warm);
}

#[crate::telemetry::command]
pub async fn network_status(state: State<'_, AppState>) -> EngineResult<NetworkStatus> {
    status(&state.data_dir()).await
}

/// Saves the proxy settings. The user name isn't changed here: the proxy sign-in sets it.
#[crate::telemetry::command]
pub async fn network_save(state: State<'_, AppState>, settings: NetworkSettings) -> EngineResult<NetworkStatus> {
    let data_dir = state.data_dir();
    let current = super::config();
    let mut next = settings.validated().map_err(EngineError::InvalidInput)?;
    next.username = current.settings.username.clone();
    // The container switches have their own command (`engine::proxy::network_containers_save`).
    next.container_proxy = current.settings.container_proxy;
    next.container_certificates = current.settings.container_certificates;
    super::settings::managed().check(&current.settings, &next).map_err(EngineError::InvalidInput)?;
    let mode = next.mode;
    let dir = data_dir.clone();
    let result = blocking(move || {
        next.save(&dir)?;
        super::reload(&dir, None);
        Ok::<_, std::io::Error>(())
    })
    .await?
    .map_err(|e| io(format!("Couldn't save the network settings: {e}")));
    crate::telemetry::outcome("network.saved", "Network settings saved", &[("quayside.network.mode", mode.label().into())], &result);
    result?;
    warm_soon();
    status(&data_dir).await
}

/// Saves a user name and password for proxies that ask for one. The password goes to the
/// credential store, never to `network.json`.
#[crate::telemetry::command]
pub async fn network_sign_in(state: State<'_, AppState>, username: String, password: String) -> EngineResult<NetworkStatus> {
    let username = username.trim().to_string();
    if username.is_empty() || username.len() > 256 || username.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Enter the user name the proxy expects.".into()));
    }
    if password.is_empty() || password.len() > 1024 {
        return Err(EngineError::InvalidInput("Enter the password.".into()));
    }
    if !crate::ai::secrets::SUPPORTED {
        return Err(EngineError::Unsupported("Quayside can't keep passwords on this system yet.".into()));
    }
    let data_dir = state.data_dir();
    let dir = data_dir.clone();
    let result = blocking(move || {
        let mut saved = NetworkSettings::load(&dir).unwrap_or_else(|| super::config().settings.clone());
        saved.username = username;
        saved.save(&dir)?;
        super::set_password(&dir, Some(&password))?;
        Ok::<_, std::io::Error>(())
    })
    .await?
    .map_err(|e| io(format!("Couldn't save the proxy sign-in: {e}")));
    crate::telemetry::outcome("network.signed-in", "Proxy sign-in saved", &[], &result);
    result?;
    warm_soon();
    status(&data_dir).await
}

#[crate::telemetry::command]
pub async fn network_sign_out(state: State<'_, AppState>) -> EngineResult<NetworkStatus> {
    let data_dir = state.data_dir();
    let dir = data_dir.clone();
    blocking(move || {
        if let Some(mut saved) = NetworkSettings::load(&dir) {
            saved.username.clear();
            saved.save(&dir)?;
        }
        super::set_password(&dir, None).map(drop)
    })
    .await?
    .map_err(|e| io(format!("Couldn't forget the proxy sign-in: {e}")))?;
    status(&data_dir).await
}

/// Tests the settings in effect, or `settings` before they're saved, sending the report as it
/// fills in. Cancel with `job_cancel`.
#[crate::telemetry::command]
pub async fn network_test(
    state: State<'_, AppState>,
    settings: Option<NetworkSettings>,
    job_id: String,
    on_report: Channel<TestReport>,
) -> EngineResult<TestReport> {
    let current = super::config();
    let (config, draft) = match settings {
        Some(settings) => {
            let mut draft = settings.validated().map_err(EngineError::InvalidInput)?;
            draft.username = current.settings.username.clone();
            draft.container_proxy = current.settings.container_proxy;
            draft.container_certificates = current.settings.container_certificates;
            let managed = super::settings::managed();
            let effective = managed.apply(Some(&draft));
            let differs = effective != current.settings;
            let config = Config::new(effective, current.password.clone(), managed.locks(), current.roots.clone(), current.bundle.clone(), &super::env_var);
            (Arc::new(config), differs)
        }
        None => (current, false),
    };
    let token = state.start_job(&job_id)?;
    let send = move |report: &TestReport| {
        let _ = on_report.send(report.clone());
    };
    let result = tokio::select! {
        report = probe::run(config, draft, &send) => Ok(report),
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    result
}

/// Whether the network inspects HTTPS, from the last ten minutes or checked now with `refresh`.
#[crate::telemetry::command]
pub async fn network_inspect(refresh: bool) -> EngineResult<Inspection> {
    Ok(inspect::current(refresh).await)
}

/// Adds the certificates in a PEM or DER file the user picked.
#[crate::telemetry::command]
pub async fn network_cert_add(state: State<'_, AppState>, path: String) -> EngineResult<NetworkStatus> {
    let data_dir = state.data_dir();
    let path = std::path::PathBuf::from(path.trim());
    if !path.is_absolute() {
        return Err(EngineError::InvalidInput("Choose a certificate file.".into()));
    }
    let bytes = blocking(move || {
        let meta = std::fs::metadata(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err("Choose a certificate file, not a folder.".to_string());
        }
        if meta.len() > 1 << 20 {
            return Err("That file is bigger than 1 MB, which is too big for a certificate.".to_string());
        }
        std::fs::read(&path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))
    })
    .await?
    .map_err(EngineError::InvalidInput)?;
    add(&data_dir, bytes, "file").await
}

/// Adds the certificate the last HTTPS inspection check found.
#[crate::telemetry::command]
pub async fn network_cert_trust(state: State<'_, AppState>, fingerprint: String) -> EngineResult<NetworkStatus> {
    let der = inspect::offered(fingerprint.trim())
        .ok_or_else(|| EngineError::InvalidInput("Check again: that certificate is no longer the one your network shows.".into()))?;
    add(&state.data_dir(), der, "inspection").await
}

pub(crate) async fn add(data_dir: &Path, bytes: Vec<u8>, from: &'static str) -> EngineResult<NetworkStatus> {
    let dir = data_dir.to_path_buf();
    let result = blocking(move || {
        let policy = super::policy_certs();
        let ders: Vec<Vec<u8>> = certs::parse_file(&bytes)?.into_iter().filter(|der| !policy.iter().any(|c| c.der == *der)).collect();
        if ders.is_empty() {
            return Err("Your organization already adds that certificate.".to_string());
        }
        let added = certs::add(&dir, ders)?;
        refresh_certs(&dir);
        Ok::<_, String>(added)
    })
    .await?;
    crate::telemetry::outcome("network.certificate-added", "Certificate added", &[("quayside.network.source", from.into())], &result);
    let added = result.map_err(EngineError::InvalidInput)?;
    if added.is_empty() {
        return Err(EngineError::InvalidInput("That certificate is already added.".into()));
    }
    status(data_dir).await
}

#[crate::telemetry::command]
pub async fn network_cert_remove(state: State<'_, AppState>, fingerprint: String) -> EngineResult<NetworkStatus> {
    let fingerprint = fingerprint.trim().to_ascii_lowercase();
    if super::policy_certs().iter().any(|c| c.info.fingerprint == fingerprint) {
        return Err(EngineError::InvalidInput("Your organization adds this certificate, so it can't be removed here.".into()));
    }
    let data_dir = state.data_dir();
    let dir = data_dir.clone();
    blocking(move || {
        certs::remove(&dir, &fingerprint)?;
        refresh_certs(&dir);
        Ok::<_, String>(())
    })
    .await?
    .map_err(EngineError::InvalidInput)?;
    status(&data_dir).await
}

/// Rewrites the tools' bundle and puts the added certificates, and the organization's, in effect.
fn refresh_certs(data_dir: &Path) {
    let added = certs::trusted(data_dir, &super::policy_certs());
    let bundle = certs::write_bundle(data_dir, &added);
    super::reload_with(data_dir, super::config().password.clone(), bundle, added);
}

/// The Diagnostics lines for the network: how the usual addresses connect, and whether something
/// inspects HTTPS.
pub async fn diagnostics() -> (String, Vec<String>, Inspection) {
    let config = super::config();
    let routes = super::routes(config.clone()).await;
    let mode = match config.settings.mode {
        Mode::System if config.env.is_some() => "System, from the proxy variables",
        Mode::System => system::describe(),
        Mode::Manual => "Manual",
        Mode::Pac => "Auto-config script",
        Mode::Off => "No proxy",
    };
    let lines = routes.iter().map(|(_, label, _, route)| format!("{label} {}", route.describe())).collect::<Vec<_>>().join(" · ");
    let notes = route::notes().into_iter().map(|n| n.text).collect();
    (format!("{mode} · {lines}"), notes, inspect::current(false).await)
}
