//! Quayside's own actions in the timeline, each credited to whoever asked: Apply Changes and what it
//! did to each service, recreating a container with new settings, image changes, Watch rebuilds,
//! file edits, and start, stop, restart or remove on a whole app.

use std::{collections::BTreeMap, future::Future, path::Path, pin::Pin};

use super::{
    Actor, Change, Detail, Entry, Hashes, ImageChange, Kind, Outcome, Scaled, ServiceChange, SettingChange, Subject,
    attribution::{self, Acting, Expect, Known, Scope, Target},
    compose::{self, Diffed},
    now_ms, recording,
    store::{file_name, short},
    writer,
};
use crate::{
    ai::redact,
    apps::AppAction,
    engine::{
        RunSpec,
        compose::Project,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
};

/// The longest error message an entry keeps.
const MAX_ERROR: usize = 2_000;
/// Names a title lists before "and N more".
const MAX_NAMED: usize = 3;

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

fn error_text(error: &EngineError) -> String {
    clip(&error.to_string(), MAX_ERROR)
}

/// "web", "web and api", "web, api and db", "web, api, db and 2 more".
fn names(list: &[&str]) -> String {
    match list {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] if list.len() <= MAX_NAMED => format!("{} and {last}", rest.join(", ")),
        _ => format!("{} and {} more", list[..MAX_NAMED].join(", "), list.len() - MAX_NAMED),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// What the Compose runner did, filled in as it goes (`apps::converge`).
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Report {
    pub services: Vec<ServiceChange>,
    pub images: Vec<ImageChange>,
    pub scaled: Vec<Scaled>,
    pub kept: usize,
}

impl Report {
    fn push(&mut self, service: &str, container: &str, change: Change, why: Option<&str>) {
        self.services.push(ServiceChange { service: service.into(), container: container.into(), change, why: why.map(str::to_string) });
    }

    pub fn created(&mut self, service: &str, container: &str) {
        self.push(service, container, Change::Created, None);
    }

    pub fn recreated(&mut self, service: &str, container: &str, why: &str) {
        self.push(service, container, Change::Recreated, Some(why));
    }

    pub fn started(&mut self, service: &str, container: &str) {
        self.push(service, container, Change::Started, None);
    }

    pub fn removed(&mut self, service: &str, container: &str, why: &str) {
        self.push(service, container, Change::Removed, Some(why));
    }

    pub fn kept(&mut self) {
        self.kept += 1;
    }

    pub fn image(&mut self, change: ImageChange) {
        self.images.push(change);
    }

    pub fn scaled(&mut self, service: &str, from: usize, to: usize) {
        self.scaled.push(Scaled { service: service.into(), from, to });
    }

    pub fn is_empty(&self) -> bool {
        self.services.is_empty() && self.scaled.is_empty()
    }

    /// The services with this change, each once, in order.
    fn services_with(&self, change: Change) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for s in self.services.iter().filter(|s| s.change == change) {
            if !out.contains(&s.service.as_str()) {
                out.push(&s.service);
            }
        }
        out
    }
}

/// The title of an apply, a recreate or a rebuild.
pub(super) fn summary(kind: Kind, report: &Report, failed: bool, rebuilt: &[String]) -> String {
    let rebuilt: Vec<&str> = rebuilt.iter().map(String::as_str).collect();
    if failed {
        return match kind {
            Kind::Rebuild => format!("Couldn't rebuild {}", names(&rebuilt)),
            Kind::Recreate => format!("Couldn't recreate {}", names(&rebuilt)),
            _ => "Apply Changes failed".into(),
        };
    }
    let recreated = report.services_with(Change::Recreated);
    if kind == Kind::Rebuild {
        return if recreated.is_empty() {
            format!("Rebuilt {}; the image didn't change", names(&rebuilt))
        } else {
            format!("Rebuilt and recreated {}", names(&recreated))
        };
    }
    let mut parts = Vec::new();
    for (change, verb) in [(Change::Recreated, "recreated"), (Change::Created, "created"), (Change::Started, "started")] {
        let list = report.services_with(change);
        if !list.is_empty() {
            parts.push(format!("{verb} {}", names(&list)));
        }
    }
    parts.extend(report.scaled.iter().map(|s| format!("scaled {} to {}", s.service, s.to)));
    if parts.is_empty() { "Nothing needed changing".into() } else { capitalize(&parts.join(", ")) }
}

/// One run of the Compose runner as the timeline sees it: who started it, the engine events it
/// expects, and what it did once it ends.
pub struct Converging {
    on: bool,
    engine: EngineKind,
    app: String,
    scope: Scope,
    cause: String,
    started: i64,
    _acting: Option<Acting>,
}

impl Converging {
    /// Before the runner acts: notices edits to the compose file since Quayside last read it, and
    /// expects new containers for the app (or the services it recreates) from whoever is acting.
    pub fn start(engine: EngineKind, project: &Project, only: Option<&[String]>) -> Converging {
        let scope = attribution::scope().unwrap_or_default();
        let on = recording();
        let app = project.name.clone();
        if !on {
            return Converging { on, engine, app, scope, cause: String::new(), started: 0, _acting: None };
        }
        compose::seen(engine, &project.name, &project.file, &project.source, compose::modified(Path::new(&project.file)));
        let target = match only {
            Some([service]) => Target::service(&project.name, service),
            _ => Target::app(&project.name),
        };
        let acting = attribution::acting(engine, target, Expect::Create, scope.actor.clone());
        let cause = scope.cause.clone().unwrap_or_else(|| acting.cause().to_string());
        Converging { on, engine, app, scope, cause, started: now_ms(), _acting: Some(acting) }
    }

    /// Before the runner removes a container it replaces: the engine's reports of that are this run's.
    pub fn replacing(&self, id: &str, name: &str) {
        if self.on {
            attribution::expect(self.engine, Target::container(id, Some(name)), Expect::Remove, self.scope.actor.clone(), self.cause.clone());
        }
    }

    /// A container the run created: its app and service, for engines whose events leave them out.
    pub fn created(&self, id: &str, name: &str, service: &str, image: &str) {
        if self.on {
            attribution::learn(
                self.engine,
                id,
                Known { name: name.into(), app: Some(self.app.clone()), service: Some(service.into()), image: Some(image.into()) },
            );
        }
    }

    /// Records what the run did: on the app's timeline, and on each container it recreated.
    pub fn finish(self, project: &Project, only: Option<&[String]>, report: Report, error: Option<&EngineError>) {
        if !self.on {
            return;
        }
        attribution::mark_recorded(&self.scope);
        let partial = only.is_some();
        let kind = self.scope.kind.unwrap_or(if partial { Kind::Recreate } else { Kind::Apply });
        let error = error.filter(|e| !matches!(e, EngineError::Cancelled)).map(error_text);
        let rebuilt: Vec<String> = only.map(<[String]>::to_vec).unwrap_or_default();
        let (engine, scope, cause, started) = (self.engine, self.scope.clone(), self.cause.clone(), self.started);
        let (app, file, source) = (project.name.clone(), project.file.clone(), project.source.clone());
        writer::run(move |store| {
            let (diff, hash) =
                if !partial && error.is_none() { compose::applied_in(store, engine, &app, &file, &source, now_ms()) } else { (Diffed::default(), None) };
            let quiet = error.is_none() && report.is_empty() && diff.lines.is_empty() && !diff.masked;
            if quiet && kind != Kind::Rebuild {
                return;
            }
            let title = summary(kind, &report, error.is_some(), &rebuilt);
            for (subject, entry) in
                converged(&ConvergedFacts { kind, app: &app, file: &file, cause: &cause, started, scope: &scope, report: &report, diff, hash, error, title })
            {
                writer::append(engine, vec![subject], entry);
            }
        });
    }
}

pub(super) struct ConvergedFacts<'a> {
    pub kind: Kind,
    pub app: &'a str,
    pub file: &'a str,
    pub cause: &'a str,
    pub started: i64,
    pub scope: &'a Scope,
    pub report: &'a Report,
    pub diff: Diffed,
    pub hash: Option<Hashes>,
    pub error: Option<String>,
    pub title: String,
}

/// The app's entry for a run, then one for each container it recreated, saying why, each with the
/// timeline it goes in.
pub(super) fn converged(f: &ConvergedFacts) -> Vec<(Subject, Entry)> {
    let took = (now_ms() - f.started).max(0) as u64;
    let has_file_facts = !f.diff.lines.is_empty() || f.diff.masked || f.hash.is_some();
    let mut out = vec![(
        Subject::App(f.app.to_string()),
        Entry {
            at: f.started,
            kind: f.kind,
            by: f.scope.actor.clone(),
            title: f.title.clone(),
            id: Some(f.cause.to_string()),
            app: Some(f.app.to_string()),
            outcome: Some(if f.error.is_some() { Outcome::Failed } else { Outcome::Ok }),
            took_ms: Some(took),
            detail: Detail {
                services: f.report.services.clone(),
                images: f.report.images.clone(),
                scaled: f.report.scaled.clone(),
                kept: f.report.kept,
                file: has_file_facts.then(|| f.file.to_string()),
                hash: f.hash.clone(),
                diff: f.diff.lines.clone(),
                diff_cut: f.diff.cut,
                masked: f.diff.masked,
                files: f.scope.files.clone(),
                error: f.error.clone(),
                tool: f.scope.tool.clone(),
                ..Detail::default()
            },
            ..Entry::default()
        },
    )];
    for change in f.report.services.iter().filter(|s| s.change == Change::Recreated) {
        let image = f.report.images.iter().find(|i| i.container.as_deref() == Some(change.container.as_str())).cloned();
        let (kind, title) = match &image {
            Some(_) => (Kind::Image, "Recreated with a new image".to_string()),
            None => (Kind::Recreate, format!("Recreated because {}", change.why.as_deref().unwrap_or("its settings changed"))),
        };
        out.push((
            Subject::Container(change.container.clone()),
            Entry {
                at: f.started,
                kind,
                by: f.scope.actor.clone(),
                title,
                id: Some(f.cause.to_string()),
                app: Some(f.app.to_string()),
                service: Some(change.service.clone()),
                container: Some(change.container.clone()),
                outcome: Some(Outcome::Ok),
                detail: Detail { images: image.into_iter().collect(), files: f.scope.files.clone(), tool: f.scope.tool.clone(), ..Detail::default() },
                ..Entry::default()
            },
        ));
    }
    out
}

/// Runs an action on a whole app (from the window or an agent) as `scope`'s actor, and records it.
/// Apply Changes is recorded by the Compose runner; stop, start, restart and remove are recorded
/// here, with the engine events they set off credited to the same actor.
pub fn app_op<'a, T: Send + 'a>(
    engine: EngineKind,
    name: &str,
    action: AppAction,
    remove_volumes: bool,
    scope: Scope,
    fut: impl Future<Output = EngineResult<T>> + Send + 'a,
) -> Pin<Box<dyn Future<Output = EngineResult<T>> + Send + 'a>> {
    let name = name.to_string();
    Box::pin(async move {
        let expect = match action {
            AppAction::Stop => Some(Expect::Stop),
            AppAction::Start => Some(Expect::Start),
            AppAction::Restart => Some(Expect::Restart),
            AppAction::Down => Some(Expect::Remove),
            AppAction::Up | AppAction::Pull | AppAction::Build => None,
        };
        let acting = expect.map(|e| attribution::acting(engine, Target::app(&name), e, scope.actor.clone()));
        let scope = Scope { cause: acting.as_ref().map(|a| a.cause().to_string()), ..scope };
        let started = now_ms();
        let result = attribution::by(scope.clone(), fut).await;
        if recording()
            && !attribution::was_recorded(&scope)
            && let Some(entry) = app_entry(&name, action, remove_volumes, &scope, started, result.as_ref().err())
        {
            writer::append(engine, vec![Subject::App(name.clone())], entry);
        }
        drop(acting);
        result
    })
}

/// The entry for an action on a whole app; none for pull and build, which don't change what runs,
/// or for an apply the Compose runner recorded.
pub(super) fn app_entry(name: &str, action: AppAction, remove_volumes: bool, scope: &Scope, started: i64, error: Option<&EngineError>) -> Option<Entry> {
    if matches!(error, Some(EngineError::Cancelled)) {
        return None;
    }
    let (done, failed) = match action {
        AppAction::Stop => ("Stopped the app", "Couldn't stop the app"),
        AppAction::Start => ("Started the app", "Couldn't start the app"),
        AppAction::Restart => ("Restarted the app", "Couldn't restart the app"),
        AppAction::Down if remove_volumes => ("Removed the app and its volumes", "Couldn't remove the app"),
        AppAction::Down => ("Removed the app's containers and networks", "Couldn't remove the app"),
        AppAction::Up if error.is_some() => ("", "Apply Changes failed"),
        AppAction::Up | AppAction::Pull | AppAction::Build => return None,
    };
    Some(Entry {
        at: started,
        kind: Kind::Action,
        by: scope.actor.clone(),
        title: if error.is_some() { failed } else { done }.to_string(),
        id: scope.cause.clone(),
        app: Some(name.to_string()),
        outcome: Some(if error.is_some() { Outcome::Failed } else { Outcome::Ok }),
        took_ms: Some((now_ms() - started).max(0) as u64),
        detail: Detail { error: error.map(error_text), tool: scope.tool.clone(), ..Detail::default() },
        ..Entry::default()
    })
}

/// Records a container action that failed, with its error: what someone asked for that didn't happen.
pub fn action_failed(engine: EngineKind, id: &str, name: Option<&str>, verb: &str, error: &EngineError, actor: Actor) {
    if !recording() || matches!(error, EngineError::Cancelled) {
        return;
    }
    let known = attribution::known(engine, id);
    let Some(name) = name.map(str::to_string).or_else(|| known.as_ref().map(|k| k.name.clone())) else { return };
    let app = known.as_ref().and_then(|k| k.app.clone());
    let entry = Entry {
        at: now_ms(),
        kind: Kind::Action,
        by: actor,
        title: format!("Couldn't {verb}"),
        app: app.clone(),
        service: known.and_then(|k| k.service),
        container: Some(name.clone()),
        container_id: Some(short(id).to_string()).filter(|i| !i.is_empty()),
        outcome: Some(Outcome::Failed),
        detail: Detail { error: Some(error_text(error)), ..Detail::default() },
        ..Entry::default()
    };
    writer::append(engine, subjects(&name, app.as_deref()), entry);
}

/// Records a rename as `actor`'s where the engine's events leave it out: WSL Containers renames
/// through its session's daemon, whose events its own stream doesn't carry. Elsewhere the engine's
/// rename event is recorded, credited by `acting`. What Quayside knows of the container goes by its
/// new name from then on, on every engine.
pub fn renamed(engine: EngineKind, id: &str, name: &str, actor: Actor) {
    let known = attribution::known(engine, id);
    if let Some(k) = &known {
        attribution::learn(engine, id, Known { name: name.to_string(), ..k.clone() });
    }
    if engine != EngineKind::Wslc || !recording() {
        return;
    }
    let entry = rename_entry(id, known.as_ref().map(|k| k.name.as_str()), name, known.as_ref(), actor, now_ms());
    writer::append(engine, subjects(name, entry.app.as_deref()), entry);
}

/// A rename as the engine's own event reads: "Renamed from web".
pub(super) fn rename_entry(id: &str, old_name: Option<&str>, name: &str, known: Option<&Known>, actor: Actor, at: i64) -> Entry {
    let old_name = old_name.filter(|old| !old.is_empty() && *old != name);
    Entry {
        at,
        kind: Kind::Rename,
        by: actor,
        title: old_name.map_or_else(|| "Renamed".into(), |old| format!("Renamed from {old}")),
        app: known.and_then(|k| k.app.clone()),
        service: known.and_then(|k| k.service.clone()),
        container: Some(name.to_string()),
        container_id: Some(short(id).to_string()).filter(|i| !i.is_empty()),
        detail: Detail { old_name: old_name.map(str::to_string), ..Detail::default() },
        ..Entry::default()
    }
}

fn subjects(container: &str, app: Option<&str>) -> Vec<Subject> {
    let mut out = vec![Subject::Container(container.to_string())];
    if let Some(app) = app {
        out.push(Subject::App(app.to_string()));
    }
    out
}

/// Records a container recreated with new settings (Edit…), and which settings changed, credited
/// to whoever `acting` is for, from when it began.
pub fn recreated(engine: EngineKind, old_id: &str, previous: &RunSpec, next: &RunSpec, result: &EngineResult<String>, acting: &Acting) {
    if !recording() || matches!(result, Err(EngineError::Cancelled)) {
        return;
    }
    let started = acting.started();
    let known = attribution::known(engine, old_id);
    let name = next.name.clone().or_else(|| previous.name.clone()).or_else(|| known.as_ref().map(|k| k.name.clone()));
    let Some(name) = name.filter(|n| !n.is_empty()) else { return };
    let app = known.as_ref().and_then(|k| k.app.clone());
    let entry = Entry {
        at: started,
        kind: Kind::Recreate,
        by: acting.actor().clone(),
        title: if result.is_ok() { "Recreated with new settings" } else { "Couldn't recreate with new settings" }.into(),
        id: Some(acting.cause().to_string()),
        app: app.clone(),
        service: known.and_then(|k| k.service),
        container: Some(name.clone()),
        container_id: Some(short(result.as_ref().map_or(old_id, String::as_str)).to_string()),
        outcome: Some(if result.is_ok() { Outcome::Ok } else { Outcome::Failed }),
        took_ms: Some((now_ms() - started).max(0) as u64),
        detail: Detail { settings: settings_changed(previous, next), error: result.as_ref().err().map(error_text), ..Detail::default() },
        ..Entry::default()
    };
    writer::append(engine, subjects(&name, app.as_deref()), entry);
}

/// The settings that differ between two run specs, in words. Environment variables and labels say
/// only which keys changed; commands are masked like logs.
pub(super) fn settings_changed(previous: &RunSpec, next: &RunSpec) -> Vec<SettingChange> {
    let mut out = Vec::new();
    let mut setting = |name: &str, from: Option<String>, to: Option<String>| {
        if from != to {
            out.push(SettingChange { setting: name.into(), from, to });
        }
    };
    let joined = |items: Vec<String>| (!items.is_empty()).then(|| items.join(", "));
    let ports = |s: &RunSpec| {
        let mut list: Vec<String> = s
            .ports
            .iter()
            .map(|p| {
                let host = match (&p.host_ip, p.host_port) {
                    (Some(ip), Some(port)) => format!("{ip}:{port}:"),
                    (None, Some(port)) => format!("{port}:"),
                    _ => String::new(),
                };
                format!("{host}{}/{}", p.container_port, p.protocol)
            })
            .collect();
        list.sort();
        joined(list)
    };
    let volumes = |s: &RunSpec| joined(s.volumes.iter().map(|v| format!("{}:{}{}", v.source, v.target, if v.read_only { ":ro" } else { "" })).collect());
    let command = |s: &RunSpec| s.args.as_ref().map(|a| a.join(" ")).or_else(|| s.command.clone()).map(|c| redact::redact(&c).text);
    let text = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
    let flag = |on: bool| on.then(|| "on".to_string());
    let gpus = |g: &crate::engine::gpus::Gpus| {
        use crate::engine::gpus::Gpus;
        match g {
            Gpus::None => None,
            Gpus::All => Some("All".to_string()),
            Gpus::Count(n) => Some(n.to_string()),
            Gpus::Devices(ids) => Some(format!("Devices {}", ids.join(", "))),
        }
    };
    setting("Image", Some(previous.image.clone()), Some(next.image.clone()));
    setting("Ports", ports(previous), ports(next));
    if let Some(keys) = keys_changed(&previous.env, &next.env) {
        setting("Environment", None, Some(keys));
    }
    setting("Volumes", volumes(previous), volumes(next));
    setting("Command", command(previous), command(next));
    setting("Entrypoint", text(&previous.entrypoint).map(|e| redact::redact(&e).text), text(&next.entrypoint).map(|e| redact::redact(&e).text));
    setting("Restart policy", text(&previous.restart), text(&next.restart));
    setting("CPUs", previous.cpus.map(|c| format!("{c}")), next.cpus.map(|c| format!("{c}")));
    setting("Memory", previous.memory_bytes.map(|m| format!("{} MB", m >> 20)), next.memory_bytes.map(|m| format!("{} MB", m >> 20)));
    setting("Network", text(&previous.network), text(&next.network));
    setting("User", text(&previous.user), text(&next.user));
    setting("Working directory", text(&previous.workdir), text(&next.workdir));
    setting("Hostname", text(&previous.hostname), text(&next.hostname));
    setting(
        "Health check",
        previous.health.as_ref().and_then(|h| h.command.clone()).map(|c| redact::redact(&c).text),
        next.health.as_ref().and_then(|h| h.command.clone()).map(|c| redact::redact(&c).text),
    );
    setting("Privileged", flag(previous.privileged), flag(next.privileged));
    setting("Read-only root", flag(previous.read_only), flag(next.read_only));
    setting("GPUs", gpus(&previous.gpus), gpus(&next.gpus));
    setting("Platform", text(&previous.platform), text(&next.platform));
    setting("Runtime", text(&previous.runtime), text(&next.runtime));
    if let Some(keys) = keys_changed(&previous.labels, &next.labels) {
        setting("Labels", None, Some(keys));
    }
    out
}

/// "added API_KEY; removed DEBUG; changed DB_HOST", without the values.
fn keys_changed(previous: &[crate::engine::EnvVar], next: &[crate::engine::EnvVar]) -> Option<String> {
    let before: BTreeMap<&str, &str> = previous.iter().map(|e| (e.key.as_str(), e.value.as_str())).collect();
    let after: BTreeMap<&str, &str> = next.iter().map(|e| (e.key.as_str(), e.value.as_str())).collect();
    let added: Vec<&str> = after.keys().filter(|k| !before.contains_key(*k)).copied().collect();
    let removed: Vec<&str> = before.keys().filter(|k| !after.contains_key(*k)).copied().collect();
    let changed: Vec<&str> = after.iter().filter(|(k, v)| before.get(*k).is_some_and(|b| b != *v)).map(|(k, _)| *k).collect();
    let parts: Vec<String> = [("added", added), ("removed", removed), ("changed", changed)]
        .into_iter()
        .filter(|(_, keys)| !keys.is_empty())
        .map(|(verb, keys)| format!("{verb} {}", keys.join(", ")))
        .collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Records that a container now runs another image: an update, a rollback, a rebuild. `title` says
/// what happened in a few words, such as "Updated to the latest nginx:1.29-alpine" or "Rolled back to
/// the previous image". `change.from` and `change.to` are image IDs or digests Compare can open.
/// Credited to whoever is acting (`by`), you by default.
pub fn image_changed(engine: EngineKind, change: ImageChange, title: &str) {
    if !recording() {
        return;
    }
    let Some(container) = change.container.clone().filter(|c| !c.is_empty()) else { return };
    let scope = attribution::scope().unwrap_or_default();
    let entry = Entry {
        at: now_ms(),
        kind: Kind::Image,
        by: scope.actor.clone(),
        title: clip(title, 200),
        cause: scope.cause.clone(),
        app: change.app.clone(),
        service: change.service.clone(),
        container: Some(container.clone()),
        outcome: Some(Outcome::Ok),
        detail: Detail { images: vec![change.clone()], tool: scope.tool.clone(), ..Detail::default() },
        ..Entry::default()
    };
    writer::append(engine, subjects(&container, change.app.as_deref()), entry);
}

/// Records a rebuild that failed before its container was recreated: by Watch, or by an agent.
pub fn rebuild_failed(engine: EngineKind, app: &str, service: &str, error: &str, scope: Scope) {
    if !recording() || error.is_empty() {
        return;
    }
    let entry = Entry {
        at: now_ms(),
        kind: Kind::Rebuild,
        by: scope.actor,
        title: format!("Couldn't rebuild {service}"),
        app: Some(app.to_string()),
        service: Some(service.to_string()),
        outcome: Some(Outcome::Failed),
        detail: Detail { error: Some(clip(error, MAX_ERROR)), files: scope.files, tool: scope.tool, ..Detail::default() },
        ..Entry::default()
    };
    writer::append(engine, vec![Subject::App(app.to_string())], entry);
}

/// An action on a dev container (`crate::devcontainers`), for [`dev_container_done`].
pub struct DevAction<'a> {
    /// The name its timeline keeps it under: its Compose project, or `devcontainers::timeline_app`.
    pub app: &'a str,
    /// [`Kind::Rebuild`] for a rebuild, [`Kind::Action`] for a stop, start or removal.
    pub kind: Kind,
    pub done: &'a str,
    pub failed: &'a str,
    /// The container it acted on, or the one a rebuild left.
    pub container: Option<&'a str>,
    /// The MCP tool an agent called.
    pub tool: Option<&'a str>,
}

/// Records an action on a dev container under its timeline: a rebuild through the Dev Container CLI,
/// or a stop, start or removal of its containers. It's credited to whoever `acting` is for, from
/// when it began, and the engine events it set off fold under it, as Apply Changes' do.
pub fn dev_container_done(engine: EngineKind, action: DevAction<'_>, acting: &Acting, error: Option<&EngineError>) {
    if !recording() || matches!(error, Some(EngineError::Cancelled)) {
        return;
    }
    let started = acting.started();
    let entry = Entry {
        at: started,
        kind: action.kind,
        by: acting.actor().clone(),
        title: if error.is_some() { action.failed } else { action.done }.to_string(),
        id: Some(acting.cause().to_string()),
        app: Some(action.app.to_string()),
        container: action.container.map(str::to_string),
        outcome: Some(if error.is_some() { Outcome::Failed } else { Outcome::Ok }),
        took_ms: Some((now_ms() - started).max(0) as u64),
        detail: Detail { error: error.map(error_text), tool: action.tool.map(str::to_string), ..Detail::default() },
        ..Entry::default()
    };
    let mut subjects = vec![Subject::App(action.app.to_string())];
    subjects.extend(action.container.map(|c| Subject::Container(c.to_string())));
    writer::append(engine, subjects, entry);
}

/// Records a file Quayside wrote for someone (an agent's edit, the assistant's fix, Add Watch Rules)
/// with its diff, secrets masked. `before` is `None` for a new file and `after` `None` for a deleted
/// one. A compose file's new text also becomes the last seen, so the next read doesn't record it
/// again as a change from outside Quayside.
#[allow(clippy::too_many_arguments)]
pub fn file_edited(engine: EngineKind, app: &str, path: &Path, before: Option<&str>, after: Option<&str>, title: &str, actor: Actor, tool: Option<&str>) {
    if !recording() {
        return;
    }
    let is_compose = compose::is_compose(path);
    let mask = |text: &str| if is_compose { compose::masked_compose(text) } else { redact::redact(text).text };
    let diff = compose::diffed(Some(&before.map(mask).unwrap_or_default()), Some(&after.map(mask).unwrap_or_default()), before != after);
    let file = path.to_string_lossy().into_owned();
    let entry = Entry {
        at: now_ms(),
        kind: Kind::Edit,
        by: actor,
        title: clip(title, 200),
        app: Some(app.to_string()),
        outcome: Some(Outcome::Ok),
        detail: Detail {
            file: Some(file.clone()),
            diff: diff.lines,
            diff_cut: diff.cut,
            masked: diff.masked,
            tool: tool.map(str::to_string),
            ..Detail::default()
        },
        ..Entry::default()
    };
    let (app, written) = (app.to_string(), after.filter(|_| is_compose).map(str::to_string));
    writer::run(move |store| {
        if let Some(text) = &written {
            compose::edited_in(store, engine, &app, &file, text, now_ms());
        }
        writer::append(engine, vec![Subject::App(app)], entry);
    });
}

/// The name of the file an edit's title names.
pub fn edited_title(path: &Path, verb: &str) -> String {
    format!("{verb} {}", file_name(&path.to_string_lossy()))
}
