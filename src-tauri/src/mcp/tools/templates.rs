//! The templates tools. Agents can list the catalog and what's been launched, and launch a
//! template after the user allows it, always on 127.0.0.1. They never see a secret: passwords stay
//! in the credential store and connection strings come back masked. They can't accept a license or
//! type a token for the user either; a template that needs either launches from Quayside first.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, JobEvent, Spec, Stop, ask, still_active};
use crate::{
    engine::model::Support,
    templates::{
        catalog::{self, Template},
        launch::{self, Event, Request, StepStatus},
        plan::{self, Taken},
        records::{self, Keyring},
        views,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LaunchArgs {
    template: String,
    name: Option<String>,
    keep_data: Option<bool>,
}

/// What stops an agent from launching `t` itself, if anything does.
fn needs_the_user(t: &Template, accepted: bool) -> Option<String> {
    if t.accept.is_some() && !accepted {
        return Some(format!(
            "{} has a license only the user can accept. Ask them to launch it once from Quayside's Templates page, where it shows the license.",
            t.name
        ));
    }
    t.values.iter().find(|v| v.input.is_some()).map(|v| {
        format!("{} needs the user's {}, which they type into Quayside. Ask them to launch it from the Templates page.", t.name, v.label.to_lowercase())
    })
}

pub(super) async fn list(ctx: &Ctx) -> Result<Value, Stop> {
    let c = catalog::catalog()?;
    let engine = ctx.host.active();
    let arch = catalog::host_arch();
    let saved = records::load(&ctx.host.data_dir());
    let category = |id: &str| c.categories.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default();
    let templates: Vec<Value> = c
        .templates
        .iter()
        .map(|t| {
            let mut item = json!({ "id": t.id, "name": t.name, "category": category(&t.category), "summary": t.summary });
            if let Some(engine) = engine
                && let Support::Unsupported { reason } = catalog::support(t, engine, arch)
            {
                item["unavailable"] = json!(reason);
            } else if let Some(why) = needs_the_user(t, saved.accepted.contains_key(&t.id)) {
                item["launch_from_quayside"] = json!(why);
            }
            item
        })
        .collect();
    let launched: Vec<Value> = saved
        .launches
        .iter()
        .filter(|l| Some(l.engine) == engine)
        .map(|l| {
            let view = views::launch_view(l, None);
            json!({
                "name": l.name,
                "template": l.template,
                "kind": l.kind,
                "ports": launch::ports_text(&l.ports, &l.bind),
                "connections": view.connections.iter().map(|c| json!({ "label": c.label, "value": c.value })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(
        json!({ "engine": engine, "templates": templates, "launched": launched, "note": "Secrets are masked. The user can copy them from Quayside's Templates page." }),
    )
}

/// One line for the Activity panel per step that finishes.
fn step_line(titles: &BTreeMap<String, String>, event: &Event) -> Option<String> {
    let Event::Step { id, status, summary, elapsed_ms } = event else { return None };
    let title = titles.get(id).cloned().unwrap_or_else(|| id.clone());
    let time = elapsed_ms.map(|ms| format!(" ({:.1} s)", ms as f64 / 1000.0)).unwrap_or_default();
    let more = summary.as_deref().map(|s| format!(": {s}")).unwrap_or_default();
    match status {
        StepStatus::Running => None,
        StepStatus::Done => Some(format!("{title}{time}{more}")),
        StepStatus::Skipped => Some(format!("{title}: skipped{more}")),
        StepStatus::Warn => Some(format!("{title}{time}{more}")),
        StepStatus::Failed => Some(format!("{title} failed{time}")),
    }
}

pub(super) async fn launch_template(ctx: &Ctx, spec: &Spec, a: LaunchArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let t = catalog::find(a.template.trim())?;
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    if let Support::Unsupported { reason } = catalog::support(t, engine, catalog::host_arch()) {
        return Err(Stop::Invalid(reason));
    }
    let data_dir = ctx.host.data_dir();
    let accepted = records::load(&data_dir).accepted.get(&t.id).copied();
    if let Some(why) = needs_the_user(t, accepted.is_some()) {
        return Err(Stop::Invalid(why));
    }
    let taken = Taken::read(&backend, &data_dir).await?;
    let name = match a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => {
            if let Some(problem) = taken.name_problem(t, name) {
                return Err(Stop::Invalid(problem));
            }
            name.to_string()
        }
        None => taken.suggest(t),
    };
    let ports = plan::pick_ports(t, &BTreeMap::new(), &taken, &plan::port_free).map_err(Stop::Invalid)?;
    let keep_data = a.keep_data.unwrap_or(true);
    let what = if t.is_stack() { format!("the app {name}") } else { format!("the container {name}") };
    let images: Vec<String> = t.images().iter().map(|i| catalog::display_image(i)).collect();
    let mut lines = vec![
        format!("Creates and starts {what} on {on} from {}, downloading what {on} doesn't have.", images.join(" and ")),
        format!("Ports, reachable from this PC only: {}", launch::ports_text(&ports, plan::LOOPBACK)),
    ];
    let volumes = plan::volume_names(t, &name);
    if t.is_stack() || (keep_data && !volumes.is_empty()) {
        lines.push(format!("Keeps its data in {}.", volumes.join(", ")));
    }
    if t.values.iter().any(|v| v.secret) {
        lines.push("Makes its passwords now and keeps them in your credential store. The agent sees them masked.".into());
    }
    if accepted.is_some() {
        let names: Vec<&str> = t.licenses.iter().map(|l| l.name.as_str()).collect();
        lines.push(format!("You accepted the {} in Quayside before.", names.join(" and ")));
    }
    ask(ctx, spec, engine, format!("Launch {} as {name}?", t.name), lines.join("\n"), consent).await?;
    let backend = still_active(ctx, engine)?;

    let job = Job::start(ctx, engine, "task", format!("Launch {name}"), format!("Launched {name}"))?;
    let mut request = Request::new(&t.id, &name);
    request.ports = ports.iter().map(|p| (p.id.clone(), p.host)).collect();
    request.keep_data = keep_data;
    request.accept_licenses = accepted.is_some();
    let mut titles: BTreeMap<String, String> = BTreeMap::new();
    let mut log = job.logger();
    let (host, job_id) = (job.host.clone(), job.id.clone());
    let mut events = |event: Event| {
        match &event {
            Event::Steps { steps } => titles.extend(steps.iter().map(|s| (s.id.clone(), s.title.clone()))),
            Event::Pull { progress, .. } => host.job(JobEvent::Progress { job_id: job_id.clone(), progress: progress.clone() }),
            Event::Log { line } => log(line.clone()),
            Event::Step { .. } => {}
        }
        if let Some(line) = step_line(&titles, &event) {
            log(line);
        }
    };
    let cx = launch::Context { backend: &backend, data_dir: &data_dir, secrets: &Keyring, token: &job.token, port_free: &plan::port_free };
    let result = launch::launch(&cx, &request, &mut events).await;
    job.finish(&result);
    let outcome = result?;
    let view = views::launch_view(&outcome.launch, Some(outcome.ready));
    let state = if outcome.ready { "and it's ready" } else { "and it's running, but didn't say it was ready in time; get_logs shows how it's getting on" };
    let mut text = format!("Launched {} as {name} on {on}, {state}.\nPorts: {}", t.name, launch::ports_text(&outcome.launch.ports, &outcome.launch.bind));
    for c in &view.connections {
        text.push_str(&format!("\n{}: {}", c.label, c.value));
    }
    if view.connections.iter().any(|c| c.secret) {
        text.push_str("\nPasswords are masked. The user can copy each connection string from Quayside's Templates page; show_in_quayside with page templates and this name opens it.");
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_cant_accept_licenses_or_type_tokens() {
        let sql = catalog::find("sqlserver").unwrap();
        assert!(needs_the_user(sql, false).unwrap().contains("license"));
        assert_eq!(needs_the_user(sql, true), None, "once the user accepted it in Quayside");
        let localstack = catalog::find("localstack").unwrap();
        assert!(needs_the_user(localstack, true).unwrap().contains("auth token"));
        assert_eq!(needs_the_user(catalog::find("postgres").unwrap(), false), None);
    }

    #[test]
    fn every_template_pulls_from_a_registry_agents_may_use_without_asking_again() {
        for t in &catalog::catalog().unwrap().templates {
            for image in t.images() {
                let unpinned = image.split('@').next().unwrap_or_default();
                let registry = crate::layers::remote::parse_reference(unpinned).unwrap().registry;
                assert!(super::super::PUBLIC_REGISTRIES.contains(&registry.as_str()), "{}: {registry}", t.id);
            }
        }
    }

    #[test]
    fn steps_read_as_activity_lines() {
        let titles = BTreeMap::from([("pull".to_string(), "Download postgres:18.7-alpine".to_string())]);
        let done = Event::Step { id: "pull".into(), status: StepStatus::Done, summary: None, elapsed_ms: Some(8200) };
        assert_eq!(step_line(&titles, &done).as_deref(), Some("Download postgres:18.7-alpine (8.2 s)"));
        let skipped = Event::Step { id: "pull".into(), status: StepStatus::Skipped, summary: Some("Already on Docker Engine".into()), elapsed_ms: None };
        assert_eq!(step_line(&titles, &skipped).as_deref(), Some("Download postgres:18.7-alpine: skipped: Already on Docker Engine"));
        assert_eq!(step_line(&titles, &Event::Step { id: "pull".into(), status: StepStatus::Running, summary: None, elapsed_ms: None }), None);
    }
}
