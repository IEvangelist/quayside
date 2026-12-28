//! Taking, listing, restoring and deleting save points, and the limits the automatic ones keep to.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{
    Skip, Taken, changed, copy, now_ms,
    store::{self, GB, Hold, SavePoint, Settings, Trigger},
};
use crate::{
    engine::{
        Backend, ContainerAction, compose,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, Support},
        volumes::volume_name,
    },
    storage::Drive,
};

pub type Progress<'a> = &'a mut (dyn FnMut(String) + Send);

/// Bytes in SI units, the way the rest of Quayside shows them: `61.3 MB`, `1.2 GB`.
pub fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 || value >= 100.0 { format!("{value:.0} {}", UNITS[unit]) } else { format!("{value:.1} {}", UNITS[unit]) }
}

/// What a disk keeps free after a copy: 5% of it, at least 2 GB and at most 10 GB.
pub fn reserve(total: u64) -> u64 {
    (total / 20).clamp(2 * GB, 10 * GB)
}

/// Why a copy of `bytes` doesn't fit, when it doesn't: on the engine's own disk (free, total), or on
/// the drive that disk lives on (free, total, name).
pub fn room_problem(bytes: u64, engine: Option<(u64, u64)>, host: Option<(u64, u64, &str)>) -> Option<String> {
    let needed = bytes.saturating_add(bytes / 20);
    if let Some((free, total)) = engine {
        let keep = reserve(total);
        if free < needed.saturating_add(keep) {
            return Some(format!(
                "The engine's disk has {} free, and a {} copy would leave less than the {} Quayside keeps free.",
                bytes_text(free),
                bytes_text(bytes),
                bytes_text(keep)
            ));
        }
    }
    if let Some((free, total, root)) = host {
        let keep = reserve(total);
        if free < needed.saturating_add(keep) {
            return Some(format!(
                "{root} has {} free, and a {} copy would leave less than the {} Quayside keeps free.",
                bytes_text(free),
                bytes_text(bytes),
                bytes_text(keep)
            ));
        }
    }
    None
}

fn newest_first(points: &mut [&SavePoint]) {
    points.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.id.cmp(&a.id)));
}

/// The automatic save points to delete so each volume keeps only its newest `keep`.
pub fn beyond_keep(points: &[SavePoint], keep: u32) -> Vec<String> {
    let mut by_volume: BTreeMap<&str, Vec<&SavePoint>> = BTreeMap::new();
    for p in points.iter().filter(|p| p.trigger.automatic()) {
        by_volume.entry(p.volume.as_str()).or_default().push(p);
    }
    let mut out = Vec::new();
    for list in by_volume.values_mut() {
        newest_first(list);
        out.extend(list.iter().skip(keep as usize).map(|p| p.id.clone()));
    }
    out
}

/// The automatic save points to delete, oldest first, so `needed` more bytes fit under `cap`. A
/// volume's newest automatic save point always stays, and ones taken by hand are never touched.
/// `None` when even that doesn't make room.
pub fn make_room(points: &[SavePoint], cap: u64, needed: u64) -> Option<Vec<String>> {
    let used: u64 = points.iter().filter_map(|p| p.size_bytes).sum();
    if used.saturating_add(needed) <= cap {
        return Some(Vec::new());
    }
    let mut newest: BTreeMap<&str, &SavePoint> = BTreeMap::new();
    for p in points.iter().filter(|p| p.trigger.automatic()) {
        let kept = newest.entry(p.volume.as_str()).or_insert(p);
        if p.created_ms > kept.created_ms {
            *kept = p;
        }
    }
    let mut candidates: Vec<&SavePoint> =
        points.iter().filter(|p| p.trigger.automatic() && newest.get(p.volume.as_str()).is_none_or(|n| n.id != p.id)).collect();
    candidates.sort_by_key(|p| p.created_ms);
    let (mut freed, mut out) = (0u64, Vec::new());
    for p in candidates {
        if used - freed + needed <= cap {
            break;
        }
        freed += p.size_bytes.unwrap_or(0);
        out.push(p.id.clone());
    }
    (used - freed + needed <= cap).then_some(out)
}

/// Save points an action took on its own are held to the limits in Settings; ones someone asked for,
/// and the copy kept before a restore or import, only to the room on the disk.
fn limited(trigger: &Trigger) -> bool {
    matches!(trigger, Trigger::ApplyChanges { .. } | Trigger::ImageUpdate { .. } | Trigger::Agent { .. })
}

/// What a save point is taken for and how.
pub struct Take<'a> {
    pub trigger: &'a Trigger,
    pub group: Option<&'a str>,
    pub app: Option<&'a str>,
    pub hold: Hold,
    pub held: &'a [String],
    pub note: Option<&'a str>,
}

fn engine_points(data_dir: &Path, engine: EngineKind) -> Vec<SavePoint> {
    store::load(data_dir).save_points.into_iter().filter(|p| p.engine == engine).collect()
}

/// Deletes save point volumes and forgets them, quietly: for retention, where a failure only means
/// one stays a little longer.
async fn drop_quietly(backend: &Backend, data_dir: &Path, ids: &[String]) {
    let mut gone = Vec::new();
    for id in ids.iter().filter(|id| copy::is_save_point(id)) {
        if copy::remove(backend, id).await.is_ok() {
            gone.push(id.clone());
        }
    }
    if !gone.is_empty() {
        let _ = store::update(data_dir, |s| s.save_points.retain(|p| !(p.engine == backend.kind && gone.contains(&p.id))));
    }
}

/// A free name for a save point of `volume`.
async fn free_name(backend: &Backend, volume: &str, at_ms: u64) -> EngineResult<String> {
    let taken: BTreeSet<String> = copy::all_volumes(backend).await?.into_iter().map(|v| v.name).collect();
    let mut n = 0;
    loop {
        let name = copy::name_for(volume, at_ms, n);
        if !taken.contains(&name) {
            return Ok(name);
        }
        n += 1;
    }
}

/// Copies one volume into a new save point, within the limits that apply to `take.trigger`.
pub async fn take_one(
    backend: &Backend,
    data_dir: &Path,
    volume: &str,
    take: &Take<'_>,
    host: Option<&Drive>,
    token: &CancellationToken,
    progress: Progress<'_>,
) -> EngineResult<SavePoint> {
    let volume = volume_name(volume)?;
    if copy::is_save_point(&volume) {
        return Err(EngineError::InvalidInput("That's a save point already. Restore it, or take a save point of the volume it copies.".into()));
    }
    let labels = copy::labels(backend, &volume).await?.ok_or_else(|| EngineError::InvalidInput(format!("There's no volume named {volume}.")))?;
    copy::helper_image(backend, token, &mut *progress).await?;
    progress(format!("Measuring {volume}"));
    let measured = copy::measure(backend, &volume, token).await?;
    let settings: Settings = store::settings(data_dir);
    if limited(take.trigger) && measured.bytes > settings.max_volume_bytes {
        return Err(EngineError::InvalidInput(format!(
            "{volume} holds {}, more than the {} limit for automatic save points.",
            bytes_text(measured.bytes),
            bytes_text(settings.max_volume_bytes)
        )));
    }
    if let Some(why) = room_problem(measured.bytes, measured.free.zip(measured.total), host.map(|d| (d.free_bytes, d.total_bytes, d.root.as_str()))) {
        return Err(EngineError::InvalidInput(why));
    }
    if limited(take.trigger) {
        let existing = engine_points(data_dir, backend.kind);
        match make_room(&existing, settings.max_total_bytes, measured.bytes) {
            Some(older) => drop_quietly(backend, data_dir, &older).await,
            None => {
                let used: u64 = existing.iter().filter_map(|p| p.size_bytes).sum();
                return Err(EngineError::InvalidInput(format!(
                    "Save points on {} use {} of the {} limit, and the copy needs {}.",
                    backend.kind.display_name(),
                    bytes_text(used),
                    bytes_text(settings.max_total_bytes),
                    bytes_text(measured.bytes)
                )));
            }
        }
    }
    let at = now_ms();
    let name = free_name(backend, &volume, at).await?;
    copy::create(backend, &name, &volume).await?;
    progress(format!("Copying {} from {volume}", bytes_text(measured.bytes)));
    let started = Instant::now();
    let copied = match copy::copy(backend, &volume, &name, measured.bytes, token).await {
        Ok(copied) => copied,
        Err(e) => {
            let _ = copy::remove(backend, &name).await;
            return Err(e);
        }
    };
    let point = SavePoint {
        id: name,
        engine: backend.kind,
        volume: volume.clone(),
        created_ms: at,
        size_bytes: Some(copied.bytes),
        trigger: take.trigger.clone(),
        group: take.group.map(str::to_string),
        app: take.app.map(str::to_string).or_else(|| labels.get("com.docker.compose.project").cloned()),
        hold: take.hold,
        held: take.held.to_vec(),
        labels,
        xattr_files: copied.xattr_files,
        took_ms: started.elapsed().as_millis() as u64,
        restored_ms: None,
        note: take.note.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(200).collect()),
    };
    store::update(data_dir, |s| s.save_points.push(point.clone()))?;
    if point.trigger.automatic() {
        let mine: Vec<SavePoint> = engine_points(data_dir, backend.kind).into_iter().filter(|p| p.volume == volume).collect();
        drop_quietly(backend, data_dir, &beyond_keep(&mine, settings.keep)).await;
    }
    changed(backend.kind);
    Ok(point)
}

/// Automatic save points of `volumes`: what [`super::before`] takes.
pub async fn automatic(backend: &Backend, data_dir: &Path, trigger: &Trigger, volumes: &[String], group: &str, token: &CancellationToken) -> Taken {
    let mut out = Taken::default();
    if !store::settings(data_dir).automatic {
        return out;
    }
    let host = copy::host_drive(backend).await;
    let mut seen = BTreeSet::new();
    for volume in volumes {
        if !seen.insert(volume.as_str()) || copy::is_save_point(volume) || copy::is_anonymous(volume) {
            continue;
        }
        let take = Take { trigger, group: Some(group), app: None, hold: Hold::Stopped, held: &[], note: None };
        match take_one(backend, data_dir, volume, &take, host.as_ref(), token, &mut |_| {}).await {
            Ok(point) => out.taken.push(point),
            Err(e) => out.skipped.push(Skip { volume: volume.clone(), reason: e.to_string() }),
        }
    }
    out
}

// ───────────── Holding containers while a copy runs ─────────────

/// The order to start containers in: an app's by its compose file's dependencies when Quayside
/// can read it, otherwise as listed. Stopping goes the other way.
fn start_order(mut containers: Vec<Container>) -> Vec<Container> {
    let mut order: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &containers {
        let (Some(project), Some(files)) = (&c.compose_project, &c.compose_file) else { continue };
        if order.contains_key(project) {
            continue;
        }
        let first = crate::engine::parse::compose_files(files).into_iter().next().unwrap_or_default();
        let services =
            compose::load(Path::new(&first)).ok().and_then(|p| compose::order(&p).ok().map(|o| o.iter().map(|s| s.name.clone()).collect::<Vec<_>>()));
        order.insert(project.clone(), services.unwrap_or_default());
    }
    containers.sort_by_key(|c| {
        let services = c.compose_project.as_ref().and_then(|p| order.get(p));
        c.compose_service.as_ref().zip(services).and_then(|(s, list)| list.iter().position(|x| x == s)).unwrap_or(usize::MAX)
    });
    containers
}

/// Pauses or stops containers for a copy, and puts them back after.
pub(super) struct Held<'a> {
    backend: &'a Backend,
    hold: Hold,
    /// In the order to start them.
    containers: Vec<Container>,
}

impl<'a> Held<'a> {
    /// Holds the running containers among `containers` as `hold` asks.
    pub(super) async fn take(backend: &'a Backend, hold: Hold, containers: Vec<Container>, progress: Progress<'_>) -> EngineResult<Held<'a>> {
        let running: Vec<Container> = containers.into_iter().filter(|c| c.state == ContainerState::Running).collect();
        let held = Held { backend, hold, containers: if hold == Hold::Running { Vec::new() } else { start_order(running) } };
        if held.hold == Hold::Paused
            && !held.containers.is_empty()
            && let Some(Support::Unsupported { reason }) =
                crate::engine::capabilities(backend.kind).into_iter().find(|c| c.feature == "containers.pause").map(|c| c.support)
        {
            return Err(EngineError::Unsupported(reason));
        }
        for c in held.containers.iter().rev() {
            let (action, verb) = if held.hold == Hold::Paused { (ContainerAction::Pause, "Pausing") } else { (ContainerAction::Stop, "Stopping") };
            progress(format!("{verb} {}", c.name));
            if let Err(e) = backend.container_action(&c.id, action).await {
                held.release(&mut |_| {}).await;
                return Err(e);
            }
        }
        Ok(held)
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.containers.iter().map(|c| c.name.clone()).collect()
    }

    /// Starts or unpauses what it held. Failures are reported, not raised: the copy already ran.
    pub(super) async fn release(&self, progress: Progress<'_>) -> Vec<String> {
        let mut failed = Vec::new();
        for c in &self.containers {
            let (action, verb) = if self.hold == Hold::Paused { (ContainerAction::Unpause, "Resuming") } else { (ContainerAction::Start, "Starting") };
            progress(format!("{verb} {}", c.name));
            if let Err(e) = self.backend.container_action(&c.id, action).await {
                failed.push(format!("{}: {e}", c.name));
            }
        }
        failed
    }
}

/// The containers that mount any of `volumes`.
pub(super) async fn users(backend: &Backend, volumes: &[String]) -> EngineResult<Vec<Container>> {
    backend.containers_using(volumes).await
}

fn restart_note(failed: &[String]) -> String {
    if failed.is_empty() { String::new() } else { format!(" These didn't start again: {}.", failed.join("; ")) }
}

/// A save point someone asked for, with the volume's containers held as `hold` says.
pub async fn take_manual(
    backend: &Backend,
    data_dir: &Path,
    volume: &str,
    hold: Hold,
    note: Option<&str>,
    token: &CancellationToken,
    progress: Progress<'_>,
) -> EngineResult<SavePoint> {
    let volume = volume_name(volume)?;
    let held = Held::take(backend, hold, users(backend, std::slice::from_ref(&volume)).await?, &mut *progress).await?;
    let names = held.names();
    let host = copy::host_drive(backend).await;
    let take = Take { trigger: &Trigger::Manual, group: None, app: None, hold: if names.is_empty() { Hold::Running } else { hold }, held: &names, note };
    let result = take_one(backend, data_dir, &volume, &take, host.as_ref(), token, &mut *progress).await;
    let failed = held.release(&mut *progress).await;
    match result {
        Ok(point) if failed.is_empty() => Ok(point),
        Ok(_) => Err(EngineError::Command {
            message: format!("The save point was taken, but some containers didn't start again.{}", restart_note(&failed)),
            detail: None,
        }),
        Err(e) => Err(e),
    }
}

/// Save points of every named volume an app's containers mount, together, with the app held as
/// `hold` says. What couldn't be copied comes back as skipped.
pub async fn take_app(backend: &Backend, data_dir: &Path, app: &str, hold: Hold, token: &CancellationToken, progress: Progress<'_>) -> EngineResult<Taken> {
    let containers: Vec<Container> = backend.containers().await?.into_iter().filter(|c| c.compose_project.as_deref() == Some(app)).collect();
    if containers.is_empty() {
        return Err(EngineError::InvalidInput(format!("{app} has no containers yet, so it has no volumes to save. Start it first.")));
    }
    let ids: Vec<String> = containers.iter().map(|c| c.id.clone()).collect();
    let volumes = super::volumes_of(backend, &ids).await;
    if volumes.is_empty() {
        return Err(EngineError::InvalidInput(format!("{app}'s containers don't mount any named volumes, so there's nothing to save.")));
    }
    let held = Held::take(backend, hold, containers, &mut *progress).await?;
    let names = held.names();
    let group = super::new_group();
    let host = copy::host_drive(backend).await;
    let mut out = Taken::default();
    for volume in &volumes {
        let take = Take {
            trigger: &Trigger::Manual,
            group: Some(&group),
            app: Some(app),
            hold: if names.is_empty() { Hold::Running } else { hold },
            held: &names,
            note: None,
        };
        match take_one(backend, data_dir, volume, &take, host.as_ref(), token, &mut *progress).await {
            Ok(point) => out.taken.push(point),
            Err(EngineError::Cancelled) => {
                held.release(&mut *progress).await;
                return Err(EngineError::Cancelled);
            }
            Err(e) => out.skipped.push(Skip { volume: volume.clone(), reason: e.to_string() }),
        }
    }
    let failed = held.release(&mut *progress).await;
    if !failed.is_empty() {
        out.skipped.push(Skip { volume: String::new(), reason: format!("Some containers didn't start again.{}", restart_note(&failed)) });
    }
    if out.taken.is_empty() {
        let why = out
            .skipped
            .iter()
            .map(|s| if s.volume.is_empty() { s.reason.clone() } else { format!("{}: {}", s.volume, s.reason) })
            .collect::<Vec<_>>()
            .join("\n");
        return Err(EngineError::Command { message: format!("Quayside couldn't take a save point of {app}."), detail: Some(why) });
    }
    Ok(out)
}

// ───────────── Listing and deleting ─────────────

/// The save points on an engine, newest first, and how much they hold together.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub save_points: Vec<SavePoint>,
    /// Every save point on the engine, whatever the volume asked for.
    pub used_bytes: u64,
    pub count: usize,
    pub settings: Settings,
}

/// What's on the engine, with Quayside's records where it has them. Records of save points that are
/// gone from the engine are forgotten; save points without a record are listed as found.
pub async fn list(backend: &Backend, data_dir: &Path, volume: Option<&str>) -> EngineResult<View> {
    let on_engine: BTreeMap<String, Option<i64>> =
        copy::all_volumes(backend).await?.into_iter().filter(|v| copy::is_save_point(&v.name)).map(|v| (v.name, v.created_at)).collect();
    let saved = store::load(data_dir);
    let gone: Vec<String> = saved.save_points.iter().filter(|p| p.engine == backend.kind && !on_engine.contains_key(&p.id)).map(|p| p.id.clone()).collect();
    if !gone.is_empty() {
        store::update(data_dir, |s| s.save_points.retain(|p| !(p.engine == backend.kind && gone.contains(&p.id))))?;
    }
    let mut points: Vec<SavePoint> = saved.save_points.into_iter().filter(|p| p.engine == backend.kind && on_engine.contains_key(&p.id)).collect();
    let known: BTreeSet<String> = points.iter().map(|p| p.id.clone()).collect();
    for (name, created) in on_engine.iter().filter(|(n, _)| !known.contains(*n)) {
        points.push(SavePoint {
            id: name.clone(),
            engine: backend.kind,
            volume: copy::volume_from_name(name).unwrap_or_default(),
            created_ms: created.map_or(0, |s| s.max(0) as u64 * 1000),
            size_bytes: None,
            trigger: Trigger::Found,
            group: None,
            app: None,
            hold: Hold::Running,
            held: Vec::new(),
            labels: BTreeMap::new(),
            xattr_files: 0,
            took_ms: 0,
            restored_ms: None,
            note: None,
        });
    }
    let used_bytes = points.iter().filter_map(|p| p.size_bytes).sum();
    let count = points.len();
    if let Some(volume) = volume {
        points.retain(|p| p.volume == volume);
    }
    points.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| b.id.cmp(&a.id)));
    Ok(View { save_points: points, used_bytes, count, settings: saved.settings })
}

/// Deletes save points by name. Only save points: anything else is refused before anything goes.
pub async fn delete(backend: &Backend, data_dir: &Path, ids: &[String]) -> EngineResult<()> {
    if let Some(other) = ids.iter().find(|id| !copy::is_save_point(id)) {
        return Err(EngineError::InvalidInput(format!("{other} isn't a save point, so Quayside won't delete it here.")));
    }
    let (mut gone, mut failed) = (Vec::new(), Vec::new());
    for id in ids {
        match copy::remove(backend, id).await {
            Ok(()) => gone.push(id.clone()),
            Err(e) => failed.push(format!("{id}: {e}")),
        }
    }
    store::update(data_dir, |s| s.save_points.retain(|p| !(p.engine == backend.kind && gone.contains(&p.id))))?;
    changed(backend.kind);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(EngineError::Command { message: "Quayside couldn't delete every save point.".into(), detail: Some(failed.join("\n")) })
    }
}

// ───────────── Restoring ─────────────

/// One save point, or every save point taken together with it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    One { id: String },
    Group { group: String },
}

/// What a restore replaces and stops, for its confirmation.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub save_points: Vec<SavePoint>,
    /// Volumes that are gone, which the restore makes again.
    pub missing: Vec<String>,
    /// Running containers that stop while their data is replaced, and start again after.
    pub stops: Vec<String>,
}

async fn resolve(backend: &Backend, data_dir: &Path, target: &Target) -> EngineResult<Vec<SavePoint>> {
    let points = list(backend, data_dir, None).await?.save_points;
    let chosen: Vec<SavePoint> = match target {
        Target::One { id } => points.into_iter().filter(|p| &p.id == id).collect(),
        Target::Group { group } => points.into_iter().filter(|p| p.group.as_deref() == Some(group.as_str())).collect(),
    };
    if chosen.is_empty() {
        return Err(EngineError::InvalidInput("That save point is gone. It may have been deleted, or the engine was reset.".into()));
    }
    if let Some(p) = chosen.iter().find(|p| p.volume.is_empty()) {
        return Err(EngineError::InvalidInput(format!("Quayside can't tell which volume {} copies, so it can't restore it.", p.id)));
    }
    Ok(chosen)
}

pub async fn plan(backend: &Backend, data_dir: &Path, target: &Target) -> EngineResult<Plan> {
    let points = resolve(backend, data_dir, target).await?;
    let volumes: Vec<String> = points.iter().map(|p| p.volume.clone()).collect();
    let mut missing = Vec::new();
    for v in &volumes {
        if copy::labels(backend, v).await?.is_none() {
            missing.push(v.clone());
        }
    }
    let present: Vec<String> = volumes.into_iter().filter(|v| !missing.contains(v)).collect();
    let stops = users(backend, &present).await?.into_iter().filter(|c| c.state == ContainerState::Running).map(|c| c.name).collect();
    Ok(Plan { save_points: points, missing, stops })
}

/// How a restore went.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    pub volumes: Vec<String>,
    /// The save points of what was there before, when they were kept.
    pub kept: Vec<SavePoint>,
    pub restarted: Vec<String>,
}

/// Puts save points back: stops the containers using their volumes, keeps a save point of what's
/// there now (`keep`), replaces the data, and starts the containers again.
pub async fn restore(
    backend: &Backend,
    data_dir: &Path,
    target: &Target,
    keep: bool,
    token: &CancellationToken,
    progress: Progress<'_>,
) -> EngineResult<Restored> {
    let points = resolve(backend, data_dir, target).await?;
    let mut missing = Vec::new();
    for p in &points {
        if copy::labels(backend, &p.volume).await?.is_none() {
            missing.push(p.volume.clone());
        }
    }
    let present: Vec<String> = points.iter().map(|p| p.volume.clone()).filter(|v| !missing.contains(v)).collect();
    copy::helper_image(backend, token, &mut *progress).await?;
    let held = Held::take(backend, Hold::Stopped, users(backend, &present).await?, &mut *progress).await?;
    let names = held.names();
    let result = async {
        let mut kept = Vec::new();
        if keep && !present.is_empty() {
            let from = match target {
                Target::One { id } => id.clone(),
                Target::Group { group } => group.clone(),
            };
            let trigger = Trigger::Restore { from };
            let group = super::new_group();
            let host = copy::host_drive(backend).await;
            for volume in &present {
                let take = Take { trigger: &trigger, group: Some(&group), app: None, hold: Hold::Stopped, held: &names, note: None };
                let point = take_one(backend, data_dir, volume, &take, host.as_ref(), token, &mut *progress).await.map_err(|e| match e {
                    EngineError::Cancelled => EngineError::Cancelled,
                    e => EngineError::InvalidInput(format!(
                        "Quayside couldn't keep a save point of what's in {volume} now, so it restored nothing. {e} To restore without one, turn off Keep a save point of what's there now."
                    )),
                })?;
                kept.push(point);
            }
        }
        for p in &points {
            if missing.contains(&p.volume) {
                progress(format!("Making {} again", p.volume));
                copy::recreate(backend, &p.volume, &p.labels).await?;
            }
            progress(format!("Restoring {} from {}", p.volume, p.id));
            copy::replace(backend, &p.id, &p.volume, p.size_bytes.unwrap_or(0), token).await.map_err(|e| match (e, kept.is_empty()) {
                (EngineError::Cancelled, _) => EngineError::Cancelled,
                (e, true) => e,
                (e, false) => EngineError::Command {
                    message: format!("Restoring {} failed. What was there before is in the save point {}.", p.volume, kept.iter().map(|k| k.id.as_str()).collect::<Vec<_>>().join(", ")),
                    detail: Some(e.to_string()),
                },
            })?;
        }
        Ok::<_, EngineError>(kept)
    }
    .await;
    let failed = held.release(&mut *progress).await;
    let kept = result?;
    let ids: Vec<String> = points.iter().map(|p| p.id.clone()).collect();
    let at = now_ms();
    store::update(data_dir, |s| {
        for p in s.save_points.iter_mut().filter(|p| p.engine == backend.kind && ids.contains(&p.id)) {
            p.restored_ms = Some(at);
        }
    })?;
    changed(backend.kind);
    if !failed.is_empty() {
        return Err(EngineError::Command {
            message: format!("The data is back, but some containers didn't start again.{}", restart_note(&failed)),
            detail: None,
        });
    }
    Ok(Restored { volumes: points.into_iter().map(|p| p.volume).collect(), kept, restarted: names })
}
