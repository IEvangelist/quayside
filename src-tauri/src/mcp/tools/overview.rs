//! The overview tools: every engine at once, and finding containers and images on all of them
//! (`crate::overview`), for an agent asking "what runs where?" or "which engine has postgres?".
//! They only read, and start no engine: a stopped or resting one is named with why it wasn't read.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ctx, Stop};
use crate::{
    engine::model::ContainerState,
    overview::{self, Glance, Listed, Reach, Tagged},
};

/// The most characters `find_on_engines` searches for.
const MAX_TEXT: usize = 100;
/// The most containers `find_on_engines` lists from one engine.
const MAX_PER_ENGINE: usize = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FindArgs {
    text: String,
}

/// Each engine with its glance, or why there's none, glanced at all at once.
async fn glance_all(ctx: &Ctx, with_images: bool) -> Vec<(Listed, Result<Glance, String>, Option<Result<Vec<Tagged>, String>>)> {
    let active = ctx.host.backend().ok();
    let data = ctx.host.data_dir();
    let listed = overview::every(active.as_ref()).await;
    let mut reads = tokio::task::JoinSet::new();
    for (i, engine) in listed.iter().enumerate() {
        let Some(target) = engine.target.clone() else { continue };
        let (active, data) = (active.clone(), data.clone());
        reads.spawn(crate::telemetry::propagate(async move {
            let glance = overview::glance(active.as_ref(), &data, &target).await.map_err(|e| e.detail().map_or_else(|| e.to_string(), str::to_string));
            let images = match (&glance, with_images) {
                (Ok(g), true) if g.reach == Reach::Answered => {
                    Some(overview::images(active.as_ref(), &data, &target).await.map_err(|e| e.detail().map_or_else(|| e.to_string(), str::to_string)))
                }
                _ => None,
            };
            (i, glance, images)
        }));
    }
    let mut results: Vec<_> = reads.join_all().await;
    results.sort_by_key(|(i, ..)| *i);
    let mut read = results.into_iter().peekable();
    listed
        .into_iter()
        .enumerate()
        .map(|(i, engine)| match read.next_if(|(at, ..)| *at == i) {
            Some((_, glance, images)) => (engine, glance, images),
            None => {
                let why = engine.why.clone().unwrap_or_default();
                (engine, Err(why), None)
            }
        })
        .collect()
}

/// Why an engine wasn't read: its own reason, or why the glance didn't ask it.
fn not_read(glance: &Result<Glance, String>) -> Option<String> {
    match glance {
        Err(why) => Some(why.clone()),
        Ok(g) if g.reach != Reach::Answered => g.why.clone(),
        Ok(_) => None,
    }
}

pub(super) async fn glance(ctx: &Ctx) -> Result<Value, Stop> {
    let now = crate::engine::build::now_ms();
    let engines: Vec<Value> = glance_all(ctx, false)
        .await
        .into_iter()
        .map(|(engine, glance, _)| {
            let mut row = json!({ "name": engine.name, "kind": engine.kind, "host": engine.host, "in_use": engine.in_use });
            match (&glance, not_read(&glance)) {
                (Ok(g), None) => {
                    let apps: std::collections::BTreeSet<&str> = g.containers.iter().filter_map(|c| c.app.as_deref()).collect();
                    row["state"] = json!("running");
                    row["containers"] = json!({ "running": g.running, "total": g.total });
                    row["apps"] = json!(apps);
                    row["cpu_percent"] = json!(g.cpu_percent.map(|c| (c * 10.0).round() / 10.0));
                    row["memory_bytes"] = json!(g.memory_bytes);
                    row["disk"] = json!(g.disk.as_ref().map(|d| json!({ "bytes": d.bytes, "of": d.source, "what": d.detail })));
                    row["last_change"] = json!(g.last.as_ref().map(|c| overview::change_text(c, now)));
                    if let Some(problem) = &g.problem {
                        row["problem"] = json!(problem);
                    }
                }
                (Ok(g), Some(why)) => {
                    row["state"] = json!(if g.reach == Reach::Resting { "resting" } else { "stopped" });
                    row["why"] = json!(why);
                }
                (Err(_), Some(why)) => {
                    row["state"] = json!(if engine.target.is_some() { "not answering" } else { "not running" });
                    row["why"] = json!(why);
                }
                (Err(_), None) => {}
            }
            row
        })
        .collect();
    Ok(json!({ "engines": engines, "note": "CPU adds up each running container's stats: 100 is one CPU." }))
}

/// The text to find, checked: some characters of a name, nothing that hides in a prompt.
fn text(args: &FindArgs) -> Result<String, Stop> {
    let text = args.text.trim();
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        return Err(Stop::Invalid(format!("text is part of a name, 1 to {MAX_TEXT} characters.")));
    }
    if text.chars().any(|c| c.is_control()) {
        return Err(Stop::Invalid("text can't hold control characters.".into()));
    }
    Ok(text.to_lowercase())
}

pub(super) async fn find(ctx: &Ctx, args: FindArgs) -> Result<Value, Stop> {
    let wanted = text(&args)?;
    let has = |field: &str| field.to_lowercase().contains(&wanted);
    let mut containers = Vec::new();
    let mut images: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
    let mut skipped = Vec::new();
    for (engine, glance, tagged) in glance_all(ctx, true).await {
        if let Some(why) = not_read(&glance) {
            skipped.push(json!({ "engine": engine.name, "why": why }));
            continue;
        }
        let Ok(g) = glance else { continue };
        let mut found: Vec<_> = g.containers.iter().filter(|c| has(&c.name) || has(&c.image) || c.app.as_deref().is_some_and(has)).collect();
        found.sort_by(|a, b| (b.state == ContainerState::Running).cmp(&(a.state == ContainerState::Running)).then_with(|| a.name.cmp(&b.name)));
        let omitted = found.len().saturating_sub(MAX_PER_ENGINE);
        for c in found.into_iter().take(MAX_PER_ENGINE) {
            containers.push(json!({ "engine": engine.name, "name": c.name, "image": c.image, "state": c.state, "app": c.app }));
        }
        if omitted > 0 {
            containers.push(json!({ "engine": engine.name, "omitted": omitted }));
        }
        match tagged {
            Some(Ok(list)) => {
                for t in list.into_iter().filter(|t| has(&t.reference)) {
                    images.entry(t.reference).or_default().push(engine.name.clone());
                }
            }
            Some(Err(why)) => skipped.push(json!({ "engine": engine.name, "why": format!("Its images couldn't be read: {why}") })),
            None => {}
        }
    }
    let images: Vec<Value> = images.into_iter().map(|(image, on)| json!({ "image": image, "on": on })).collect();
    Ok(json!({ "text": args.text.trim(), "containers": containers, "images": images, "not_searched": skipped }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_takes_part_of_a_name() {
        let args = |text: &str| FindArgs { text: text.into() };
        assert_eq!(text(&args("  Postgres ")).ok(), Some("postgres".into()));
        assert!(matches!(text(&args("   ")), Err(Stop::Invalid(_))));
        assert!(matches!(text(&args(&"a".repeat(MAX_TEXT + 1))), Err(Stop::Invalid(_))));
        assert!(text(&args(&"é".repeat(MAX_TEXT))).is_ok(), "counted in characters, not bytes");
        assert!(matches!(text(&args("post\u{1b}[2Jgres")), Err(Stop::Invalid(_))), "nothing that hides in a prompt");
        assert!(serde_json::from_value::<FindArgs>(json!({ "text": "x", "all": true })).is_err());
    }

    #[test]
    fn an_engine_not_read_says_why() {
        let glance = |reach, why: Option<&str>| Glance {
            reach,
            why: why.map(str::to_string),
            at_ms: 0,
            took_ms: 0,
            containers: Vec::new(),
            running: 0,
            total: 0,
            cpu_percent: None,
            memory_bytes: None,
            disk: None,
            measuring: false,
            last: None,
            problem: None,
        };
        assert_eq!(not_read(&Ok(glance(Reach::Answered, None))), None);
        assert_eq!(
            not_read(&Ok(glance(Reach::Stopped, Some("Its WSL distro, Ubuntu-24.04, is stopped.")))).as_deref(),
            Some("Its WSL distro, Ubuntu-24.04, is stopped.")
        );
        assert_eq!(not_read(&Err("build-box didn't answer.".into())).as_deref(), Some("build-box didn't answer."));
    }
}
