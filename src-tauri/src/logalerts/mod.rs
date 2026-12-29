//! Log alert rules (`log-alerts` in Settings > Labs): a query and a threshold on a container, an
//! app, a Podman pod, a dev container or a Kubernetes app, checked against its logs in the
//! background. A rule fires when at least N lines match within M minutes, or when none has for M
//! minutes, and Quayside tells the window (a notification, and an OS one when it's in the
//! background), raises an insight and, when the rule has one, calls its webhook.
//!
//! Rules run only on what they name: Quayside follows the logs of each running container an
//! enabled rule covers on the active engine (`runner`), and each container of a Kubernetes app's
//! pods in the context the Apps page shows (`kube`), and no others. Nothing runs while the flag is
//! off; rules stay saved (`log-alerts.json`, the webhook's address in the credential store) and
//! run again when it's back on. The query is the Logs tab's (`crate::logquery`), so a rule can be
//! tried on the logs open in front of you first (`log_alert_preview`).

mod kube;
mod runner;
pub mod webhook;

#[cfg(test)]
mod tests;

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

pub(crate) use runner::Reader;
pub use runner::{on_connected, on_engine_event, recent, shut_down};

use crate::{
    engine::{
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    features::FeatureId,
    locks::LockExt,
    logquery::{self, saved::Scope},
    state::AppState,
};

pub const FILE: &str = "log-alerts.json";
/// Sent to the window when a rule, or what it follows, changes; it reads the list again.
pub const EVENT_CHANGED: &str = "log-alerts://changed";
/// Sent to the window with the firing, for its notification.
pub const EVENT_FIRED: &str = "log-alerts://fired";
pub const MAX_RULES: usize = 100;
const MAX_NAME: usize = 80;
const MAX_MINUTES: u32 = 24 * 60;
const MAX_COUNT: u32 = 10_000;
const VERSION: u32 = 1;

/// When a rule fires.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum When {
    /// At least `count` matching lines within `minutes`.
    AtLeast { count: u32, minutes: u32 },
    /// No matching line for `minutes` while what it follows runs.
    None { minutes: u32 },
}

impl When {
    pub fn minutes(self) -> u32 {
        match self {
            When::AtLeast { minutes, .. } | When::None { minutes } => minutes,
        }
    }
}

/// A rule's webhook. The address is in the credential store; only its host is kept here.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Webhook {
    pub host: String,
    /// Send the matching lines, with secrets masked.
    pub lines: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub scope: Scope,
    pub query: String,
    pub when: When,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub created_ms: i64,
}

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Store {
    pub version: u32,
    pub rules: Vec<Rule>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FiringKind {
    AtLeast,
    None,
}

/// A rule firing.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Firing {
    pub rule: String,
    pub rule_name: String,
    pub at: i64,
    /// The engine it fired on; none for a rule on a Kubernetes app, which watches a cluster.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineKind>,
    /// The Kubernetes context, for a rule on a Kubernetes app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    pub scope: Scope,
    /// The container whose line tipped it over, or the one that went quiet. None for a quiet app,
    /// pod or dev container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    /// The pod that container is in, on a Kubernetes cluster.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod: Option<String>,
    pub kind: FiringKind,
    pub matches: u32,
    pub minutes: u32,
    pub query: String,
    /// The last few matching lines, secrets masked.
    pub lines: Vec<String>,
    /// What changed around then, from the change timeline while it records.
    pub changes: Vec<String>,
}

/// What a rule is doing now.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// What it follows: running containers by name, or `pod/container` on a Kubernetes cluster.
    pub following: Vec<String>,
    /// When it fired, newest first.
    pub fired: Vec<Firing>,
    /// How its webhook's last call went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook: Option<webhook::Delivery>,
    /// Why it can't follow what it watches now, such as a cluster it can't reach.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The Kubernetes context a rule on a Kubernetes app follows it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    #[serde(flatten)]
    pub rule: Rule,
    pub status: Status,
}

/// Every rule, and whether rules run now.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlertsView {
    pub on: bool,
    /// Why they don't, while they don't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    pub rules: Vec<RuleView>,
}

/// What changes about a rule's webhook when it's saved.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum WebhookChange {
    /// No webhook; one it had is forgotten.
    None,
    /// Keep the saved address, with this choice about lines.
    Keep {
        lines: bool,
    },
    Set {
        url: String,
        lines: bool,
    },
}

/// A rule as the editor sends it.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    /// Set when editing a saved rule.
    pub id: Option<String>,
    pub name: String,
    pub scope: Scope,
    pub query: String,
    pub when: When,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub webhook: WebhookChange,
}

pub fn enabled() -> bool {
    crate::features::enabled(FeatureId::LogAlerts)
}

/// The Kubernetes context the Apps page shows changed: rules on Kubernetes apps follow them there.
pub fn kube_changed() {
    runner::kube_changed();
}

fn refuse() -> EngineResult<()> {
    if enabled() { Ok(()) } else { Err(EngineError::Unsupported(crate::features::refusal(FeatureId::LogAlerts))) }
}

/// Serializes read-modify-write of the rules file.
static WRITE: Mutex<()> = Mutex::new(());

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Store {
    let mut store: Store = crate::persist::load_json(&path(data_dir)).unwrap_or_default();
    for rule in &mut store.rules {
        if let Scope::DevContainer { folder, config, .. } = &rule.scope {
            rule.scope = dev_container(folder.clone(), config.clone());
        }
    }
    store
}

/// A dev container's scope, its name and key worked out from its folder and devcontainer.json.
fn dev_container(folder: String, config: Option<String>) -> Scope {
    Scope::DevContainer {
        name: crate::devcontainers::name_for(&folder, config.as_deref()),
        key: crate::devcontainers::key(&folder, config.as_deref()),
        folder,
        config,
    }
}

fn save(data_dir: &Path, store: &Store) -> EngineResult<()> {
    crate::persist::write_json(&path(data_dir), store).map_err(|e| EngineError::Io(format!("Quayside couldn't save the alert rules: {e}")))
}

/// Where a rule's webhook address is kept in the credential store.
fn secret_name(id: &str) -> String {
    format!("log-alerts/webhook/{id}")
}

fn new_id() -> EngineResult<String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A draft as a rule, checked: a name, a scope, a query that reads (without a time range, since the
/// rule has its own window) and a threshold in range.
pub fn checked(draft: &Draft, id: String, created_ms: i64) -> EngineResult<Rule> {
    let bad = |m: String| EngineError::InvalidInput(m);
    let name: String = draft.name.trim().chars().filter(|c| !c.is_control()).collect();
    if name.is_empty() {
        return Err(bad("Name the rule.".into()));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(format!("A rule's name can be up to {MAX_NAME} characters.")));
    }
    let scope = match draft.scope.checked()? {
        Scope::App { name } if name.starts_with("k8s/") => {
            let Some((ns, app)) = crate::kube::parse_app_id(&name) else {
                return Err(bad("A Kubernetes app is named k8s/<namespace>/<name>.".into()));
            };
            operand(ns, "namespace")?;
            operand(app, "app name")?;
            Scope::App { name }
        }
        // Named as the Apps list names it, from its folder rather than from what the window sent.
        Scope::DevContainer { folder, config, .. } => dev_container(folder, config),
        scope => scope,
    };
    let query = draft.query.trim().to_string();
    match logquery::eval::compile(&query, logquery::now_ms()) {
        Ok(None) => return Err(bad("Write the query the rule looks for.".into())),
        Ok(Some(q)) if q.has_time() => return Err(bad("A rule counts within its own minutes, so leave @ times out of its query.".into())),
        Ok(Some(_)) => {}
        Err(e) => return Err(bad(format!("The query doesn't read: {e}"))),
    }
    match draft.when {
        When::AtLeast { count, .. } if !(1..=MAX_COUNT).contains(&count) => return Err(bad(format!("A rule counts from 1 to {MAX_COUNT} lines."))),
        when if !(1..=MAX_MINUTES).contains(&when.minutes()) => return Err(bad("A rule's window is from 1 minute to 24 hours (1,440 minutes).".into())),
        _ => {}
    }
    Ok(Rule { id, name, scope, query, when: draft.when, webhook: None, enabled: draft.enabled, created_ms })
}

/// Every rule with what it's doing.
pub fn view(data_dir: &Path) -> AlertsView {
    let on = enabled();
    let rules = load(data_dir).rules;
    let status = runner::statuses();
    AlertsView {
        on,
        refusal: (!on).then(|| crate::features::refusal(FeatureId::LogAlerts)),
        rules: rules
            .into_iter()
            .map(|rule| {
                let status = status.get(&rule.id).cloned().unwrap_or_default();
                RuleView { rule, status }
            })
            .collect(),
    }
}

/// Saves a rule from the editor, and its webhook's address in the credential store.
pub async fn save_draft(data_dir: &Path, draft: Draft) -> EngineResult<Rule> {
    let url = match &draft.webhook {
        WebhookChange::Set { url, .. } => Some(webhook::check(url)?),
        _ => None,
    };
    let (rule, previous) = {
        let _write = WRITE.lock_safe();
        let mut store = load(data_dir);
        store.version = VERSION;
        let previous = draft.id.as_ref().and_then(|id| store.rules.iter().find(|r| &r.id == id).cloned());
        if draft.id.is_some() && previous.is_none() {
            return Err(EngineError::InvalidInput("That rule is gone. It may have been removed in another window.".into()));
        }
        if previous.is_none() && store.rules.len() >= MAX_RULES {
            return Err(EngineError::InvalidInput(format!("Quayside keeps up to {MAX_RULES} alert rules. Remove one first.")));
        }
        let id = match &previous {
            Some(p) => p.id.clone(),
            None => new_id()?,
        };
        let mut rule = checked(&draft, id, previous.as_ref().map_or_else(logquery::now_ms, |p| p.created_ms))?;
        rule.webhook = match &draft.webhook {
            WebhookChange::None => None,
            WebhookChange::Keep { lines } => match previous.as_ref().and_then(|p| p.webhook.clone()) {
                Some(w) => Some(Webhook { lines: *lines, ..w }),
                None => return Err(EngineError::InvalidInput("This rule has no webhook to keep. Add its address.".into())),
            },
            WebhookChange::Set { lines, .. } => Some(Webhook { host: url.as_ref().map(webhook::host).unwrap_or_default(), lines: *lines }),
        };
        match store.rules.iter_mut().find(|r| r.id == rule.id) {
            Some(slot) => *slot = rule.clone(),
            None => store.rules.push(rule.clone()),
        }
        save(data_dir, &store)?;
        (rule, previous)
    };
    let name = secret_name(&rule.id);
    let had = previous.as_ref().is_some_and(|p| p.webhook.is_some());
    let secret = match (&draft.webhook, url) {
        (WebhookChange::Set { .. }, Some(url)) => Some(Some(url.to_string())),
        (WebhookChange::None, _) if had => Some(None),
        _ => None,
    };
    if let Some(secret) = secret {
        let stored = tokio::task::spawn_blocking(move || match secret {
            Some(url) => crate::ai::secrets::set_named(&name, &url),
            None => crate::ai::secrets::delete_named(&name),
        })
        .await;
        if let Ok(Err(e)) | Err(e) = stored.map_err(std::io::Error::other) {
            return Err(EngineError::Io(format!("Quayside saved the rule but couldn't keep the webhook's address in the credential store: {e}")));
        }
    }
    runner::rules_changed(load(data_dir).rules);
    Ok(rule)
}

pub async fn remove(data_dir: &Path, id: &str) -> EngineResult<()> {
    let removed = {
        let _write = WRITE.lock_safe();
        let mut store = load(data_dir);
        let Some(at) = store.rules.iter().position(|r| r.id == id) else { return Ok(()) };
        let removed = store.rules.remove(at);
        save(data_dir, &store)?;
        runner::rules_changed(store.rules);
        removed
    };
    if removed.webhook.is_some() {
        let name = secret_name(&removed.id);
        let _ = tokio::task::spawn_blocking(move || crate::ai::secrets::delete_named(&name)).await;
    }
    Ok(())
}

pub fn toggle(data_dir: &Path, id: &str, on: bool) -> EngineResult<()> {
    let _write = WRITE.lock_safe();
    let mut store = load(data_dir);
    let Some(rule) = store.rules.iter_mut().find(|r| r.id == id) else {
        return Err(EngineError::InvalidInput("That rule is gone. It may have been removed in another window.".into()));
    };
    rule.enabled = on;
    save(data_dir, &store)?;
    runner::rules_changed(store.rules);
    Ok(())
}

/// The saved address of a rule's webhook.
async fn saved_url(id: &str) -> EngineResult<reqwest::Url> {
    let name = secret_name(id);
    let read = tokio::task::spawn_blocking(move || crate::ai::secrets::get_named(&name)).await;
    match read {
        Ok(Ok(Some(url))) => webhook::check(&url),
        Ok(Ok(None)) => Err(EngineError::InvalidInput("Quayside doesn't have this webhook's address any more. Add it again.".into())),
        Ok(Err(e)) => Err(EngineError::Io(format!("Quayside couldn't read the webhook's address from the credential store: {e}"))),
        Err(e) => Err(EngineError::Io(e.to_string())),
    }
}

/// Where Quayside keeps rules, and the window to tell. Rules load now and start once the flag is
/// on and an engine connects; turning the flag off stops them.
pub fn init(app: &AppHandle, data_dir: &Path) {
    runner::init(app.clone(), load(data_dir).rules);
    let mut changes = crate::features::subscribe();
    tauri::async_runtime::spawn(async move {
        let mut was = enabled();
        while changes.changed().await.is_ok() {
            let on = enabled();
            if on == was {
                continue;
            }
            was = on;
            if on { runner::soon() } else { runner::stop_all() }
        }
    });
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub fn log_alerts_list(state: State<'_, AppState>) -> AlertsView {
    view(&state.data_dir())
}

#[crate::telemetry::command]
pub async fn log_alert_save(state: State<'_, AppState>, draft: Draft) -> EngineResult<AlertsView> {
    refuse()?;
    let dir = state.data_dir();
    let rule = save_draft(&dir, draft).await?;
    crate::telemetry::event(crate::telemetry::Level::Info, "log_alerts.saved", format!("Saved the alert rule {}", rule.name), &[]);
    Ok(view(&dir))
}

#[crate::telemetry::command]
pub async fn log_alert_remove(state: State<'_, AppState>, id: String) -> EngineResult<AlertsView> {
    refuse()?;
    let dir = state.data_dir();
    remove(&dir, &id).await?;
    Ok(view(&dir))
}

#[crate::telemetry::command]
pub fn log_alert_toggle(state: State<'_, AppState>, id: String, enabled: bool) -> EngineResult<AlertsView> {
    refuse()?;
    let dir = state.data_dir();
    toggle(&dir, &id, enabled)?;
    Ok(view(&dir))
}

/// Calls a webhook once with a test body: the address typed in the editor, or a saved rule's.
#[crate::telemetry::command]
pub async fn log_alert_test(state: State<'_, AppState>, draft: Draft) -> EngineResult<webhook::Delivery> {
    refuse()?;
    let (url, lines) = match &draft.webhook {
        WebhookChange::Set { url, lines } => (webhook::check(url)?, *lines),
        WebhookChange::Keep { lines } => {
            let id = draft.id.clone().ok_or_else(|| EngineError::InvalidInput("Add the webhook's address.".into()))?;
            let known = load(&state.data_dir()).rules.iter().any(|r| r.id == id && r.webhook.is_some());
            if !known {
                return Err(EngineError::InvalidInput("This rule has no webhook yet. Add its address.".into()));
            }
            (saved_url(&id).await?, *lines)
        }
        WebhookChange::None => return Err(EngineError::InvalidInput("Add the webhook's address.".into())),
    };
    let rule = Rule {
        id: draft.id.clone().unwrap_or_default(),
        name: if draft.name.trim().is_empty() { "This rule".into() } else { draft.name.trim().chars().take(MAX_NAME).collect() },
        scope: draft.scope.clone(),
        query: draft.query.trim().to_string(),
        when: draft.when,
        webhook: None,
        enabled: true,
        created_ms: 0,
    };
    Ok(webhook::send(&url, &webhook::test_payload(&rule, lines)).await)
}

/// How often a rule would have fired on the lines a Logs tab holds.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// When it would have fired, oldest first, at most 20.
    pub firings: Vec<i64>,
    /// How many times in all.
    pub count: u32,
    /// Matching lines, and the span of time the lines cover.
    pub matches: u32,
    pub from: Option<i64>,
    pub to: Option<i64>,
}

#[crate::telemetry::command]
pub async fn log_alert_preview(view: String, query: String, when: When) -> EngineResult<Preview> {
    refuse()?;
    let compiled = match logquery::eval::compile(&query, logquery::now_ms()) {
        Ok(Some(q)) => q,
        Ok(None) => return Ok(Preview::default()),
        Err(e) => return Err(EngineError::InvalidInput(e.message)),
    };
    let view = logquery::views::open(&view)?;
    tokio::task::spawn_blocking(move || {
        let v = view.lock_safe();
        let mut times: Vec<i64> = Vec::new();
        let (mut from, mut to) = (i64::MAX, i64::MIN);
        for (entry, source) in v.entries() {
            let Some(t) = entry.time else { continue };
            from = from.min(t);
            to = to.max(t);
            if compiled.matches(&entry.view(source)) {
                times.push(t);
            }
        }
        times.sort_unstable();
        let span = (from <= to).then_some((from, to));
        runner::dry_run(when, &times, span)
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))
}
