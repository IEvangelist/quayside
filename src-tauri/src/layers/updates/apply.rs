//! Taking an update, and going back. An update pulls exactly the digest that was checked (so what
//! was previewed and verified is what arrives, even if the tag moved again since), moves the tag to
//! it, keeps the image it replaced for a week so the update can be rolled back (`pins::hold`), and
//! recreates the containers that used it: Compose apps through Quayside's own Apply Changes, which
//! recreates a service when its image changed and keeps its anonymous volumes, and other containers
//! with everything they were created with, read the way Duplicate reads them
//! (`engine::ops::created`): their anonymous volumes by name, network aliases, labels, devices,
//! GPUs and the rest. Roll Back is the same in reverse, and pulls the previous digest again if a
//! cleanup outside Quayside removed it. With the change timeline on, each container recreated alone
//! records its move from one image to the other, by whoever asked; Apply Changes records the
//! Compose containers it recreates.
//!
//! Before a container that mounts a named volume is replaced, it's stopped and its volumes get a
//! save point (`savepoints::guarding`, `before_recreate`), so its data rests while it's copied, as
//! Apply Changes does. Roll Back can put those save points back once the containers run the
//! previous image again.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    Applied, Check, HOLD_MS, Saved, Status, Target, change, current_digests, engine_key, find_listed, id_key, local_of, now_ms, read, read_tag, runs, target,
};
use crate::{
    engine::{
        Backend, ObjectType,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, PullProgress},
        parse::apply_pull_line,
    },
    savepoints::Taken,
    state::AppState,
    streams::{Signal, stream_lines},
};

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdateEvent {
    /// A step, as one line for the Activity panel.
    Line { text: String },
    /// Layers pulled so far.
    Pull { progress: PullProgress },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NotRecreated {
    pub name: String,
    pub message: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub reference: String,
    /// The digest now tagged as `reference`, and its image.
    pub digest: String,
    pub image_id: String,
    /// The image it replaced.
    pub previous_id: String,
    /// Until when the replaced image is kept for roll back (updates only).
    pub kept_until_ms: Option<u64>,
    pub recreated: Vec<String>,
    pub failed: Vec<NotRecreated>,
    /// The save points taken of the containers' volumes before they were replaced, when there were any.
    pub save_point: Option<String>,
    /// The volumes a roll back put back as they were before the update.
    pub restored: Vec<String>,
}

type Emit<'a> = &'a mut (dyn FnMut(UpdateEvent) + Send);

fn say(emit: &mut Emit<'_>, text: impl Into<String>) {
    emit(UpdateEvent::Line { text: text.into() });
}

/// `name@digest` for a reference's repository as it's written, which every engine pulls.
pub(super) fn pinned_name(reference: &str, digest: &str) -> String {
    let slash = reference.rfind('/').map_or(0, |i| i + 1);
    let name = match reference[slash..].rfind(':') {
        Some(colon) => &reference[..slash + colon],
        None => reference,
    };
    format!("{name}@{digest}")
}

/// Pulls with per-layer progress, as the Pull dialog does.
async fn pull(backend: &Backend, reference: &str, token: &CancellationToken, emit: &mut Emit<'_>) -> EngineResult<()> {
    let args = backend.args_pull(reference)?;
    let mut progress = PullProgress::default();
    let mut received = false;
    let mut sent = Instant::now() - Duration::from_secs(1);
    let mut send = |progress: &PullProgress, emit: &mut Emit<'_>, force: bool| {
        if force || sent.elapsed() >= Duration::from_millis(100) {
            sent = Instant::now();
            emit(UpdateEvent::Pull { progress: progress.clone() });
        }
    };
    let pty = crate::pty::stream_pty(&backend.exe, &args, token.clone(), |line| {
        received = true;
        if apply_pull_line(&mut progress, &line) {
            send(&progress, emit, false);
        }
    })
    .await;
    let result = match pty {
        // A piped CLI holds transfer output until it exits; the pseudo-console above is preferred.
        Err(EngineError::Io(_)) if !received => {
            stream_lines(&backend.exe, &args, token.clone(), |signal| {
                if let Signal::Line { text, .. } = signal
                    && apply_pull_line(&mut progress, &text)
                {
                    send(&progress, emit, false);
                }
            })
            .await
        }
        other => other,
    };
    send(&progress, emit, true);
    result
}

fn image_id(value: &Value) -> Option<String> {
    value.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case("Id")).and_then(|(_, v)| v.as_str()).map(str::to_string)
}

/// The containers on an image, by what they were created from or the image's ID.
async fn users(backend: &Backend, tag: &Target, id: &str) -> EngineResult<Vec<Container>> {
    Ok(backend.containers().await?.into_iter().filter(|c| runs(&c.image, tag, id)).collect())
}

/// The name the engine is given for `listed` when pulling, tagging and creating containers.
/// Podman puts `localhost/` in front of a short name it tags, and may ask which registry a short
/// name it pulls means, so it gets the full name; the others take the name as they list it.
fn engine_name(backend: &Backend, tag: &Target, listed: &str) -> String {
    if backend.kind == EngineKind::Podman { tag.key.clone() } else { listed.to_string() }
}

/// The new container on `name`, and the old one on `from_id` to put back if the new one won't
/// start: both with everything it was created with (`read`), so the one put back gets its anonymous
/// volumes, aliases and the rest too.
pub(super) fn specs(read: &crate::engine::ops::Source, from_id: &str, name: &str) -> (crate::engine::RunSpec, crate::engine::RunSpec) {
    let spec = crate::engine::RunSpec { name: Some(read.name.clone()), ..read.spec.clone() };
    (crate::engine::RunSpec { image: name.to_string(), ..spec.clone() }, crate::engine::RunSpec { image: from_id.to_string(), ..spec })
}

/// Recreates one container that isn't part of a Compose app from `name`, the tag it was on, with
/// everything it was created with (`engine::ops::created`): the same anonymous volumes by name,
/// its aliases on each network, its labels and its pod. The image's own defaults come from the new
/// image; anything the container set itself stays. If the new one won't start, the old one is put
/// back the same way. Inside an update, the named volumes it mounts get a save point first, with it
/// stopped.
async fn recreate_one(
    backend: &Backend,
    container: &Container,
    from_id: &str,
    name: &str,
    token: &CancellationToken,
    emit: &mut Emit<'_>,
) -> EngineResult<Taken> {
    let (inspect, read) = backend.recreate_source(&container.id, from_id).await?;
    for line in &read.left_out {
        say(emit, format!("{}: left out: {line}", read.name));
    }
    let (next, previous) = specs(&read, from_id, name);
    let start = container.state == ContainerState::Running;
    let saved = crate::savepoints::before_recreate(backend, Some(&inspect), &container.id, token).await;
    let made = backend.recreate_container(&container.id, &next, &previous, start, |_| {}).await;
    // The new container, or the old one put back when it failed, joins its other networks.
    let mut joined = Ok(());
    for network in &read.networks {
        let aliases: Vec<&str> = read.aliases.get(network).into_iter().flatten().map(String::as_str).collect();
        let result = backend.network_connect_as(network, &read.name, &aliases).await;
        joined = joined.and(result);
    }
    if start {
        crate::engine::hosts::write_soon(backend, &read.name);
    }
    made?;
    joined?;
    Ok(saved)
}

/// What recreating the containers on an image did.
pub(super) struct Recreated {
    /// Every container recreated, by name.
    pub(super) names: Vec<String>,
    pub(super) failed: Vec<NotRecreated>,
    /// Those recreated one at a time. A Compose app's own recreate puts the ones it replaced on the
    /// change timeline itself.
    pub(super) alone: Vec<Container>,
}

/// Which way an image moved.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    Update,
    RollBack,
}

/// What the change timeline records of `step` on the containers recreated alone: a title, and each
/// container's move between `old`, the image before the update, and `new`, the one it brought.
pub(super) fn moves(step: Step, alone: &[Container], reference: &str, old: &str, new: &str) -> (String, Vec<crate::timeline::ImageChange>) {
    let (title, from, to) = match step {
        Step::Update => (format!("Updated to the latest {reference}"), old, new),
        Step::RollBack => (format!("Rolled back to the previous {reference}"), new, old),
    };
    let changes = alone
        .iter()
        .map(|c| crate::timeline::ImageChange {
            app: c.compose_project.clone(),
            service: c.compose_service.clone(),
            container: Some(c.name.clone()),
            reference: reference.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        })
        .collect();
    (title, changes)
}

/// Puts the containers recreated alone on the change timeline, credited to whoever is acting
/// (`timeline::by`). Does nothing while the timeline is off.
fn on_timeline(engine: EngineKind, step: Step, alone: &[Container], reference: &str, old: &str, new: &str) {
    let (title, changes) = moves(step, alone, reference, old, new);
    for change in changes {
        crate::timeline::image_changed(engine, change, &title);
    }
}

/// The compose file of a container's app that's still on this computer, which Apply Changes
/// recreates it from. Without one, it's recreated on its own, labels and all.
pub(super) fn compose_file(c: &Container) -> Option<String> {
    c.compose_file.as_deref().and_then(|f| f.split(',').map(str::trim).find(|f| Path::new(f).is_file())).map(str::to_string)
}

/// Recreates the containers that used `from_id` now that `name` names another image: Compose
/// apps service by service through Apply Changes, the rest one at a time. Says which were recreated
/// and which weren't, with why.
pub(super) async fn recreate(
    backend: &Backend,
    containers: &[Container],
    from_id: &str,
    name: &str,
    token: &CancellationToken,
    emit: &mut Emit<'_>,
) -> Recreated {
    let (mut done, mut failed, mut recreated_alone) = (Vec::new(), Vec::new(), Vec::new());
    let actor = crate::timeline::scope().map(|s| s.actor).unwrap_or_default();
    let mut apps: BTreeMap<String, Vec<&Container>> = BTreeMap::new();
    let mut alone = Vec::new();
    for c in containers {
        match (&c.compose_project, &c.compose_service) {
            (Some(project), Some(_)) => apps.entry(project.clone()).or_default().push(c),
            _ => alone.push(c),
        }
    }
    for (app, members) in apps {
        let file = members.iter().find_map(|c| compose_file(c));
        let project = file.as_deref().map(|f| crate::engine::compose::load(Path::new(f)));
        match project {
            Some(Ok(project)) => {
                let services: Vec<String> = members.iter().filter_map(|c| c.compose_service.clone()).collect::<BTreeSet<_>>().into_iter().collect();
                say(emit, format!("{app}: applying changes to {}", services.join(", ")));
                let mut log = |line: String| emit(UpdateEvent::Line { text: line });
                match Box::pin(crate::apps::recreate(backend, &project, &services, token, &mut log)).await {
                    Ok(_) => done.extend(members.iter().map(|c| c.name.clone())),
                    Err(e) => failed.extend(members.iter().map(|c| NotRecreated { name: c.name.clone(), message: e.to_string() })),
                }
            }
            // Without its compose file, a Compose container is recreated like any other; its labels come along.
            _ => alone.extend(members),
        }
    }
    for c in alone {
        if token.is_cancelled() {
            failed.push(NotRecreated { name: c.name.clone(), message: "Cancelled before it was recreated.".into() });
            continue;
        }
        say(emit, format!("{}: recreating", c.name));
        // The engine's reports of the old container stopping and going, and the new one starting,
        // are this update's, including the stop before its save point.
        let acting =
            crate::timeline::acting(backend.kind, crate::timeline::Target::container(&c.id, Some(&c.name)), crate::timeline::Expect::Recreate, actor.clone());
        let result = recreate_one(backend, c, from_id, name, token, emit).await;
        drop(acting);
        match result {
            Ok(saved) => {
                for line in saved.lines() {
                    say(emit, format!("{}: {line}", c.name));
                }
                done.push(c.name.clone());
                recreated_alone.push(c.clone());
            }
            Err(e) => failed.push(NotRecreated { name: c.name.clone(), message: e.to_string() }),
        }
    }
    Recreated { names: done, failed, alone: recreated_alone }
}

/// Updates the engine's `reference` to `digest` (or the digest its tag points at now), keeping the
/// image it replaces for a week, and recreates the containers on it when `recreate` is set. Each
/// one that mounts a named volume gets a save point of it first (crate::savepoints).
pub async fn update(
    backend: &Backend,
    data_dir: &Path,
    reference: &str,
    digest: Option<&str>,
    recreate_containers: bool,
    token: &CancellationToken,
    emit: Emit<'_>,
) -> EngineResult<Outcome> {
    let trigger = crate::savepoints::Trigger::ImageUpdate { image: reference.to_string() };
    let work = update_guarded(backend, data_dir, reference, digest, recreate_containers, token, emit);
    crate::savepoints::guarding(backend.kind, trigger, work).await
}

async fn update_guarded(
    backend: &Backend,
    data_dir: &Path,
    reference: &str,
    digest: Option<&str>,
    recreate_containers: bool,
    token: &CancellationToken,
    emit: Emit<'_>,
) -> EngineResult<Outcome> {
    let mut emit = emit;
    let tag = target(reference).ok_or_else(|| EngineError::InvalidInput(format!("“{reference}” isn't an image tag Quayside can update.")))?;
    let on = backend.kind.display_name();
    let (reference, found) =
        find_listed(backend.images().await?, &tag).ok_or_else(|| EngineError::InvalidInput(format!("{reference} isn't on {on}. Pull it instead.")))?;
    let reference = reference.as_str();
    let name = engine_name(backend, &tag, reference);
    let previous_id = found.id.clone();
    let inspect = backend.inspect_images(std::slice::from_ref(&previous_id)).await?.into_iter().next().unwrap_or(Value::Null);
    let local = local_of(&inspect).map(|(_, l)| l).unwrap_or_default();
    let current = current_digests(&local, &tag.image);
    let digest = match digest {
        Some(d) => d.to_string(),
        None => {
            let remote = read_tag(&tag.image).await;
            if let Some(problem) = remote.problem {
                return Err(EngineError::InvalidInput(problem.message));
            }
            remote.digest.ok_or_else(|| EngineError::Command { message: format!("{} didn't name the tag's digest.", tag.image.registry), detail: None })?
        }
    };
    super::super::cache::digest_hex(&digest).map_err(|_| EngineError::InvalidInput("That isn't a sha256 digest.".into()))?;
    if current.contains(&digest) {
        return Err(EngineError::InvalidInput(format!("{reference} is already up to date.")));
    }
    let containers = users(backend, &tag, &previous_id).await?;

    let source = pinned_name(&name, &digest);
    say(&mut emit, format!("Pulling {source}"));
    Box::pin(pull(backend, &source, token, &mut emit)).await?;
    let pulled = backend.inspect(ObjectType::Image, &source).await?;
    let new_id = image_id(&pulled).ok_or_else(|| EngineError::Command { message: format!("{on} didn't describe the image it pulled."), detail: None })?;
    backend.tag_image(&new_id, &name).await?;
    say(&mut emit, format!("{reference} now names {}", short(&digest)));

    let kept_until_ms = (id_key(&new_id) != id_key(&previous_id)).then(|| now_ms() + HOLD_MS);
    if let Some(until) = kept_until_ms {
        crate::pins::hold(&previous_id, reference, until)?;
        say(&mut emit, "Keeping the previous image for 7 days, so the update can be rolled back");
    }
    let (recreated, failed) = if recreate_containers && kept_until_ms.is_some() {
        let done = Box::pin(recreate(backend, &containers, &previous_id, &name, token, &mut emit)).await;
        on_timeline(backend.kind, Step::Update, &done.alone, reference, &previous_id, &new_id);
        (done.names, done.failed)
    } else {
        (Vec::new(), Vec::new())
    };
    // What this update's save points hold, for its outcome and for Roll Back.
    let taken = crate::savepoints::guarded().filter(|(_, t)| !t.taken.is_empty());
    let save_point = taken.as_ref().and_then(|(_, t)| t.summary());
    let saved = taken.map(|(group, t)| Saved { group, volumes: t.taken.iter().map(|p| p.volume.clone()).collect::<BTreeSet<_>>().into_iter().collect() });

    let engine = backend.kind;
    let at = now_ms();
    change(data_dir, |store| {
        if let Some(until) = kept_until_ms {
            store.applied.push(Applied {
                engine,
                reference: reference.to_string(),
                previous_id: previous_id.clone(),
                previous_digest: current.first().cloned(),
                id: new_id.clone(),
                digest: digest.clone(),
                containers: recreated.clone(),
                at_ms: at,
                until_ms: until,
                rolled_back_ms: None,
                saved: saved.clone(),
            });
        }
        set_check(
            store.checks.entry(engine_key(engine)).or_default(),
            reference,
            &new_id,
            Status::UpToDate,
            Some(digest.clone()),
            Some(digest.clone()),
            &tag.image.registry,
        );
    });
    Ok(Outcome { reference: reference.to_string(), digest, image_id: new_id, previous_id, kept_until_ms, recreated, failed, save_point, restored: Vec::new() })
}

/// Puts `reference` back on the image its newest update replaced, and recreates the containers
/// on the update. With `restore`, the save points the update took then put their volumes back as
/// they were before it, keeping a save point of what's there now.
pub async fn roll_back(backend: &Backend, data_dir: &Path, reference: &str, restore: bool, token: &CancellationToken, emit: Emit<'_>) -> EngineResult<Outcome> {
    let mut emit = emit;
    let tag = target(reference).ok_or_else(|| EngineError::InvalidInput(format!("“{reference}” isn't an image tag Quayside can roll back.")))?;
    let on = backend.kind.display_name();
    let applied = read(data_dir).undoable(backend.kind, reference, now_ms()).cloned().ok_or_else(|| {
        EngineError::InvalidInput(format!(
            "There's no update of {reference} on {on} to roll back. Quayside keeps the previous image for 7 days after an update."
        ))
    })?;
    let reference = applied.reference.as_str();
    let saved = match (&applied.saved, restore) {
        (None, true) => return Err(EngineError::InvalidInput(format!("The update of {reference} took no save point, so there's no data to put back."))),
        (saved, true) => saved.clone(),
        (_, false) => None,
    };
    let name = engine_name(backend, &tag, reference);
    let mut previous_id = applied.previous_id.clone();
    if backend.inspect(ObjectType::Image, &previous_id).await.is_err() {
        let digest = applied.previous_digest.clone().ok_or_else(|| {
            EngineError::InvalidInput(format!("The previous image of {reference} is gone from {on}, and Quayside doesn't know its digest to pull it again."))
        })?;
        let source = pinned_name(&name, &digest);
        say(&mut emit, format!("The previous image was removed; pulling {source} again"));
        Box::pin(pull(backend, &source, token, &mut emit)).await?;
        let pulled = backend.inspect(ObjectType::Image, &source).await?;
        previous_id = image_id(&pulled).ok_or_else(|| EngineError::Command { message: format!("{on} didn't describe the image it pulled."), detail: None })?;
    }
    let containers = users(backend, &tag, &applied.id).await?;
    backend.tag_image(&previous_id, &name).await?;
    say(&mut emit, format!("{reference} names the previous image again"));
    let done = Box::pin(recreate(backend, &containers, &applied.id, &name, token, &mut emit)).await;
    on_timeline(backend.kind, Step::RollBack, &done.alone, reference, &previous_id, &applied.id);
    let (recreated, failed) = (done.names, done.failed);
    crate::pins::release(&previous_id)?;

    let engine = backend.kind;
    let at = now_ms();
    change(data_dir, |store| {
        if let Some(a) = store.applied.iter_mut().rev().find(|a| a.engine == engine && a.reference == reference && a.at_ms == applied.at_ms) {
            a.rolled_back_ms = Some(at);
        }
        let current = applied.previous_digest.clone();
        set_check(
            store.checks.entry(engine_key(engine)).or_default(),
            reference,
            &previous_id,
            Status::UpdateAvailable,
            current,
            Some(applied.digest.clone()),
            &tag.image.registry,
        );
    });
    // The containers run the previous image now, so the data they wrote before the update can go
    // back under them: the restore stops them, replaces it, and starts them again.
    let mut restored = Vec::new();
    if let Some(saved) = saved {
        say(&mut emit, format!("Putting back {} as it was before the update", saved.volumes.join(", ")));
        let group = crate::savepoints::Target::Group { group: saved.group.clone() };
        let mut progress = |line: String| say(&mut emit, line);
        match crate::savepoints::restore(backend, &crate::savepoints::data_dir(), &group, true, token, &mut progress).await {
            Ok(done) => restored = done.volumes,
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(e) => {
                return Err(EngineError::Command {
                    message: format!("Rolled back {reference}, but Quayside couldn't put back the data from before the update: {e}"),
                    detail: None,
                });
            }
        }
    }
    Ok(Outcome {
        reference: reference.to_string(),
        digest: applied.previous_digest.unwrap_or_default(),
        image_id: previous_id.clone(),
        previous_id: applied.id,
        kept_until_ms: None,
        recreated,
        failed,
        save_point: None,
        restored,
    })
}

fn short(digest: &str) -> String {
    digest.trim_start_matches("sha256:").chars().take(12).collect()
}

/// The result for `reference` after an update or roll back, in place of the check's.
fn set_check(checks: &mut Vec<Check>, reference: &str, image_id: &str, status: Status, current: Option<String>, latest: Option<String>, registry: &str) {
    let published = checks.iter().find(|c| c.reference == reference).and_then(|c| c.published.clone());
    checks.retain(|c| c.reference != reference);
    checks.push(Check {
        reference: reference.to_string(),
        image_id: image_id.to_string(),
        status,
        current,
        latest,
        published: (status == Status::UpdateAvailable).then_some(published).flatten(),
        message: None,
        registry: registry.to_string(),
        checked_ms: now_ms(),
    });
    checks.sort_by(|a, b| a.reference.cmp(&b.reference));
}

// ───────────── Commands ─────────────

/// Updates an image as a cancellable job; `digest` is what the check found, so the update takes
/// exactly what was previewed.
#[crate::telemetry::command]
pub async fn image_update(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    digest: Option<String>,
    recreate: bool,
    job_id: String,
    on_event: Channel<UpdateEvent>,
) -> EngineResult<Outcome> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut emit = |event: UpdateEvent| {
        let _ = on_event.send(event);
    };
    let (data_dir, you) = (state.data_dir(), crate::timeline::Scope::new(crate::timeline::Actor::You));
    let work = crate::timeline::by(you, update(&backend, &data_dir, &reference, digest.as_deref(), recreate, &token, &mut emit));
    let result = crate::telemetry::work("image.update", &reference, work).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("image.updated", format_args!("Update {reference}"), &[("image.reference", reference.clone())], &result);
    result
}

/// Rolls an update back as a cancellable job, and puts the data back too when `restore` is set.
#[crate::telemetry::command]
pub async fn image_rollback(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    restore: Option<bool>,
    job_id: String,
    on_event: Channel<UpdateEvent>,
) -> EngineResult<Outcome> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut emit = |event: UpdateEvent| {
        let _ = on_event.send(event);
    };
    let (data_dir, you) = (state.data_dir(), crate::timeline::Scope::new(crate::timeline::Actor::You));
    let work = crate::timeline::by(you, roll_back(&backend, &data_dir, &reference, restore.unwrap_or(false), &token, &mut emit));
    let result = crate::telemetry::work("image.rollback", &reference, work).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("image.rolled_back", format_args!("Roll back {reference}"), &[("image.reference", reference.clone())], &result);
    result
}
