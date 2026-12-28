//! The save point tools: list a volume's save points, take one of a volume or an app, and restore
//! one. Taking asks first; restoring always asks, names what it replaces and which containers stop,
//! and keeps a save point of what's there now, so the restore can be undone too.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Job, Spec, Stop, ask, still_active};
use crate::{
    engine::cli::operand,
    savepoints::{self, Hold},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListArgs {
    volume: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TakeArgs {
    volume: Option<String>,
    app: Option<String>,
    hold: Option<Hold>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RestoreArgs {
    save_point: String,
}

fn when(ms: u64) -> String {
    savepoints::rfc3339(ms)
}

pub(super) async fn list(ctx: &Ctx, a: ListArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend()?;
    let volume = a.volume.as_deref().map(|v| operand(v, "volume")).transpose()?;
    let view = savepoints::list(&backend, &ctx.host.data_dir(), volume.as_deref()).await?;
    let items: Vec<Value> = view
        .save_points
        .iter()
        .take(super::MAX_ITEMS)
        .map(|p| {
            json!({
                "id": p.id,
                "volume": p.volume,
                "taken": when(p.created_ms),
                "why": p.trigger.before(),
                "bytes": p.size_bytes,
                "group": p.group,
                "note": p.note,
            })
        })
        .collect();
    Ok(json!({
        "engine": backend.kind,
        "save_points": items,
        "all_save_points_bytes": view.used_bytes,
        "automatic": view.settings.automatic,
    }))
}

pub(super) async fn take(ctx: &Ctx, spec: &Spec, a: TakeArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let hold = a.hold.unwrap_or(Hold::Running);
    let how = match hold {
        Hold::Running => "while its containers keep running",
        Hold::Paused => "with its containers paused while it copies",
        Hold::Stopped => "with its containers stopped while it copies, then started again",
    };
    let (target, detail) = match (a.volume.as_deref(), a.app.as_deref()) {
        (Some(volume), None) => {
            let volume = operand(volume, "volume")?;
            (format!("the volume {volume}"), format!("Copies {volume} into a hidden volume on {on} {how}. The copy uses disk space until it's deleted."))
        }
        (None, Some(app)) => {
            let app = operand(app, "app")?;
            (
                format!("{app}'s volumes"),
                format!(
                    "Copies every named volume {app}'s containers mount into hidden volumes on {on} {how}. The copies use disk space until they're deleted."
                ),
            )
        }
        _ => return Err(Stop::Invalid("Name one volume or one app.".into())),
    };
    ask(ctx, spec, engine, format!("Take a save point of {target}?"), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Take a save point of {target}"), format!("Took a save point of {target}"))?;
    let mut log = job.logger();
    let dir = ctx.host.data_dir();
    let result = match (a.volume, a.app) {
        (Some(volume), _) => savepoints::take_manual(&backend, &dir, &volume, hold, None, &job.token, &mut log)
            .await
            .map(|p| savepoints::Taken { taken: vec![p], skipped: Vec::new() }),
        (_, Some(app)) => savepoints::take_app(&backend, &dir, &app, hold, &job.token, &mut log).await,
        _ => unreachable!("checked above"),
    };
    job.finish(&result);
    let taken = result?;
    let mut text = taken.summary().unwrap_or_else(|| "No save point was taken.".into());
    for skip in &taken.skipped {
        text.push_str(&format!(" Skipped {}: {}", skip.volume, skip.reason));
    }
    Ok(text)
}

pub(super) async fn restore(ctx: &Ctx, spec: &Spec, a: RestoreArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let backend = ctx.host.backend()?;
    let (engine, on) = (backend.kind, backend.kind.display_name());
    let id = operand(&a.save_point, "save point")?;
    let target = if savepoints::is_save_point(&id) { savepoints::Target::One { id } } else { savepoints::Target::Group { group: id } };
    let dir = ctx.host.data_dir();
    let plan = savepoints::plan(&backend, &dir, &target).await?;
    let volumes: Vec<&str> = plan.save_points.iter().map(|p| p.volume.as_str()).collect();
    let taken = plan.save_points.first().map(|p| when(p.created_ms)).unwrap_or_default();
    let stops = if plan.stops.is_empty() { String::new() } else { format!(" {} stop while it's copied and start again after.", plan.stops.join(", ")) };
    let detail = format!(
        "Replaces everything in {} on {on} with the save point taken {taken}. Quayside keeps a save point of what's there now first, so this can be undone.{stops}",
        volumes.join(", ")
    );
    ask(ctx, spec, engine, format!("Restore {} to its save point?", volumes.join(", ")), detail, consent).await?;
    let backend = still_active(ctx, engine)?;
    let job = Job::start(ctx, engine, "task", format!("Restore {}", volumes.join(", ")), format!("Restored {}", volumes.join(", ")))?;
    let mut log = job.logger();
    let result = savepoints::restore(&backend, &dir, &target, true, &job.token, &mut log).await;
    job.finish(&result);
    let restored = result?;
    let kept = restored.kept.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ");
    Ok(format!("Restored {} on {on}. What was there before is in the save point {kept}.", restored.volumes.join(", ")))
}
