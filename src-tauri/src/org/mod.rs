//! What an organization's policy controls beyond settings: the registries Quayside may use
//! (`allow`), the signatures images need before they start (`signed`), the summary Quayside sends
//! to the organization's collector (`report`, Labs flag `org-reporting`), where tools download
//! from (`mirror`), offline bundles of tools, databases and images (`bundle`), and the templates IT
//! deploys the policy with (`it`). Settings > Organization shows all of it (`org_status`).

pub mod allow;
pub mod bundle;
pub mod dockerapi;
pub mod it;
pub mod mirror;
pub mod report;
pub mod signed;
#[cfg(test)]
pub(crate) mod testing;

use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};

use crate::{
    engine::{
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    layers::updates::trust,
    state::AppState,
};

/// Starts what runs in the background: the report schedule, and fetching cosign ahead of the
/// first start when the policy requires signatures and Quayside has none yet.
pub fn init(app: &AppHandle, data_dir: &Path) {
    report::init(app, data_dir);
    if signed::requirement(&crate::policy::current()).is_some() && trust::cosign(data_dir).is_none() {
        let dir = data_dir.to_path_buf();
        tauri::async_runtime::spawn(async move {
            let token = tokio_util::sync::CancellationToken::new();
            if let Err(e) = crate::dockertools::download_cosign(&dir, &token, &mut |_| {}).await {
                crate::telemetry::warn(
                    "organization",
                    "cosign",
                    &format!("Quayside couldn't fetch cosign, which your organization's policy needs to check signatures: {e}"),
                );
            }
        });
    }
}

/// What `registries.requireSigned` asks, as Settings shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SignedStatus {
    /// Any signature cosign can check keyless.
    pub any: bool,
    /// The signers it names, keys by fingerprint.
    pub signers: Vec<String>,
    pub source: String,
}

/// Everything Settings > Organization shows.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub managed: bool,
    pub allowlist: allow::Allowlist,
    pub signed: Option<SignedStatus>,
    /// Images verified for the policy lately, newest first.
    pub verified: Vec<signed::Verified>,
    pub cosign: trust::CosignStatus,
    pub reporting: report::Status,
    /// `tools.mirror`, masked as View Policy masks it.
    pub mirror: Option<String>,
    /// `bundles.publicKey`: the key offline bundles must be signed with, by its fingerprint.
    pub bundle_key: Option<String>,
    pub bundle: Option<bundle::Installed>,
    /// The scanners that scan with a bundle's databases instead of updating their own: Trivy, Grype.
    pub offline_databases: Vec<String>,
}

pub fn status(data_dir: &Path) -> Status {
    let policy = crate::policy::current();
    let view = policy.view();
    let signed = signed::requirement(&policy).map(|(requirement, source, _)| SignedStatus {
        any: requirement == signed::Requirement::Any,
        signers: match policy.value(signed::KEY) {
            Some((Value::Array(items), _)) => items.iter().filter_map(Value::as_str).map(signed::shown).collect(),
            _ => Vec::new(),
        },
        source,
    });
    Status {
        managed: view.managed || allow::intune().is_some(),
        allowlist: (*allow::current()).clone(),
        signed,
        verified: signed::recent(data_dir).into_iter().take(20).collect(),
        cosign: trust::status(data_dir),
        reporting: report::status(data_dir),
        mirror: view.entries.iter().find(|e| e.key == mirror::KEY).and_then(|e| e.value.as_str().map(str::to_string)),
        bundle_key: view.entries.iter().find(|e| e.key == bundle::signing::KEY).and_then(|e| e.value.as_str().map(str::to_string)),
        bundle: bundle::installed(data_dir),
        offline_databases: {
            let db = bundle::databases_in(data_dir);
            [("Trivy", db.trivy.is_some()), ("Grype", db.grype.is_some())].into_iter().filter(|(_, on)| *on).map(|(name, _)| name.to_string()).collect()
        },
    }
}

#[crate::telemetry::command]
pub fn org_status(state: State<'_, AppState>) -> Status {
    status(&state.data_dir())
}

/// Whether Quayside may fetch an image, and why not.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub reference: String,
    pub allowed: bool,
    pub refusal: Option<allow::Refusal>,
    /// `registry/repository`, as the policy reads it.
    pub origin: Option<String>,
    /// Containers from it start only once cosign verifies its signature.
    pub needs_signature: bool,
}

pub fn check(engine: Option<EngineKind>, reference: &str) -> EngineResult<Check> {
    let reference = reference.trim();
    if reference.is_empty() || reference.len() > 512 || reference.chars().any(char::is_control) {
        return Err(EngineError::InvalidInput("Enter an image reference, such as mcr.microsoft.com/dotnet/aspnet:9.0.".into()));
    }
    let refusal = allow::current().check(engine, reference).err();
    Ok(Check {
        reference: reference.to_string(),
        allowed: refusal.is_none(),
        refusal,
        origin: allow::origin(reference).map(|o| o.named()),
        needs_signature: signed::requirement(&crate::policy::current()).is_some(),
    })
}

#[crate::telemetry::command]
pub fn org_check_image(engine: Option<EngineKind>, reference: String) -> EngineResult<Check> {
    check(engine, &reference)
}

/// Every report kept, newest first, each with the body exactly as it went.
#[crate::telemetry::command]
pub fn org_reports(state: State<'_, AppState>) -> Vec<report::Record> {
    report::records(&state.data_dir())
}

/// Sends a report now, as the schedule would.
#[crate::telemetry::command]
pub async fn org_report_send(app: AppHandle, state: State<'_, AppState>) -> EngineResult<report::Record> {
    let record = report::send_now(&app, &state.data_dir(), report::Trigger::You).await;
    crate::telemetry::outcome("org.report", "Send a report to your organization", &[], &record);
    record
}

/// The report as it would go now, without sending it.
#[crate::telemetry::command]
pub async fn org_report_preview(app: AppHandle, state: State<'_, AppState>) -> EngineResult<Box<serde_json::value::RawValue>> {
    report::preview(&app, &state.data_dir()).await
}

/// Writes the templates IT deploys a policy with into `folder`: Group Policy's ADMX and ADML, a
/// macOS configuration profile, a Linux policy file and the MSI's properties.
#[crate::telemetry::command]
pub async fn org_templates_export(folder: String) -> EngineResult<Vec<String>> {
    let folder = std::path::PathBuf::from(folder.trim());
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(EngineError::InvalidInput("Choose a folder to write the templates to.".into()));
    }
    let written = tokio::task::spawn_blocking(move || it::write_all(&folder)).await.map_err(|e| EngineError::Io(e.to_string()))??;
    crate::telemetry::event(crate::telemetry::Level::Info, "org.templates", format_args!("Wrote {} policy templates", written.len()), &[]);
    Ok(written)
}
