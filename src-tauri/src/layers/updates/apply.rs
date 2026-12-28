//! Taking an update, and going back. An update pulls exactly the digest that was checked (so what
//! was previewed and verified is what arrives, even if the tag moved again since), moves the tag to
//! it, keeps the image it replaced for a week so the update can be rolled back (`pins::hold`), and
//! recreates the containers that used it: Compose apps through Quayside's own Apply Changes, which
//! recreates a service when its image changed, and other containers with the settings they were
//! created with, the way editing a container recreates it. Roll Back is the same in reverse, and
//! pulls the previous digest again if a cleanup outside Quayside removed it. With the change
//! timeline on, each container recreated alone records its move from one image to the other, by
//! whoever asked; Apply Changes records the Compose containers it recreates.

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
    Applied, Check, HOLD_MS, Status, Target, change, current_digests, engine_key, find_listed, id_key, local_of, now_ms, read, read_tag, runs, target,
};
use crate::{
    engine::{
        Backend, ObjectType,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind, PullProgress},
        parse::apply_pull_line,
    },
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
    /// The save point taken of the containers' volumes first, when there was one.
    pub save_point: Option<String>,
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

/// The save point taken of the volumes these containers mount before they're recreated, so the
/// data can go back with the image. Volume backups (docs/specs/w2-volume-backups.md) take it here;
/// until they ship there's nothing to take and the update says so.
async fn save_point(_backend: &Backend, _containers: &[Container], _token: &CancellationToken) -> EngineResult<Option<String>> {
    Ok(None)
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

/// Networks every engine makes for itself, which a recreated container joins on its own.
fn builtin_network(name: &str) -> bool {
    matches!(name, "bridge" | "default" | "podman" | "host" | "none") || name.starts_with("container:")
}

/// Recreates one container that isn't part of a Compose app from `name`, the tag it was on, with
/// the settings it was created with. The image's own defaults come from the new image; anything the
/// container set itself stays. If the new one won't start, the old one is put back.
async fn recreate_one(backend: &Backend, container: &Container, from_id: &str, name: &str) -> EngineResult<()> {
    let inspect = backend.inspect(ObjectType::Container, &container.id).await?;
    let image = backend.inspect(ObjectType::Image, from_id).await.unwrap_or(Value::Null);
    let spec = crate::migrate::spec_from_inspect(&inspect, &image);
    let previous = crate::engine::RunSpec { image: from_id.to_string(), ..spec.clone() };
    let next = crate::engine::RunSpec { image: name.to_string(), ..spec.clone() };
    let start = container.state == ContainerState::Running;
    backend.recreate_container(&container.id, &next, &previous, start, |_| {}).await?;
    let main = spec.network.as_deref();
    let extra: Vec<String> = inspect["NetworkSettings"]["Networks"]
        .as_object()
        .map(|n| n.keys().filter(|k| !builtin_network(k) && Some(k.as_str()) != main).cloned().collect())
        .unwrap_or_default();
    for network in extra {
        backend.network_connect(&network, &container.name, None).await?;
    }
    Ok(())
}

/// What recreating the containers on an image did.
struct Recreated {
    /// Every container recreated, by name.
    names: Vec<String>,
    failed: Vec<NotRecreated>,
    /// Those recreated one at a time. A Compose app's own recreate puts the ones it replaced on the
    /// change timeline itself.
    alone: Vec<Container>,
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

/// Recreates the containers that used `from_id` now that `name` names another image: Compose
/// apps service by service through Apply Changes, the rest one at a time. Says which were recreated
/// and which weren't, with why.
async fn recreate(backend: &Backend, containers: &[Container], from_id: &str, name: &str, token: &CancellationToken, emit: &mut Emit<'_>) -> Recreated {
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
        let file = members
            .iter()
            .find_map(|c| c.compose_file.as_deref().and_then(|f| f.split(',').map(str::trim).find(|f| Path::new(f).is_file())).map(str::to_string));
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
        // The engine's reports of the old container going and the new one starting are this update's.
        let acting =
            crate::timeline::acting(backend.kind, crate::timeline::Target::container(&c.id, Some(&c.name)), crate::timeline::Expect::Recreate, actor.clone());
        let result = recreate_one(backend, c, from_id, name).await;
        drop(acting);
        match result {
            Ok(()) => {
                done.push(c.name.clone());
                recreated_alone.push(c.clone());
            }
            Err(e) => failed.push(NotRecreated { name: c.name.clone(), message: e.to_string() }),
        }
    }
    Recreated { names: done, failed, alone: recreated_alone }
}

/// Updates the engine's `reference` to `digest` (or the digest its tag points at now), keeping the
/// image it replaces for a week, and recreates the containers on it when `recreate` is set.
pub async fn update(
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

    let save_point = if recreate_containers && !containers.is_empty() { save_point(backend, &containers, token).await? } else { None };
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
    Ok(Outcome { reference: reference.to_string(), digest, image_id: new_id, previous_id, kept_until_ms, recreated, failed, save_point })
}

/// Puts `reference` back on the image its newest update replaced, and recreates the containers
/// on the update.
pub async fn roll_back(backend: &Backend, data_dir: &Path, reference: &str, token: &CancellationToken, emit: Emit<'_>) -> EngineResult<Outcome> {
    let mut emit = emit;
    let tag = target(reference).ok_or_else(|| EngineError::InvalidInput(format!("“{reference}” isn't an image tag Quayside can roll back.")))?;
    let on = backend.kind.display_name();
    let applied = read(data_dir).undoable(backend.kind, reference, now_ms()).cloned().ok_or_else(|| {
        EngineError::InvalidInput(format!(
            "There's no update of {reference} on {on} to roll back. Quayside keeps the previous image for 7 days after an update."
        ))
    })?;
    let reference = applied.reference.as_str();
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
    Ok(Outcome {
        reference: reference.to_string(),
        digest: applied.previous_digest.unwrap_or_default(),
        image_id: previous_id.clone(),
        previous_id: applied.id,
        kept_until_ms: None,
        recreated,
        failed,
        save_point: None,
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

/// Rolls an update back as a cancellable job.
#[crate::telemetry::command]
pub async fn image_rollback(
    state: State<'_, AppState>,
    engine: EngineKind,
    reference: String,
    job_id: String,
    on_event: Channel<UpdateEvent>,
) -> EngineResult<Outcome> {
    let backend = state.backend_for(engine)?;
    let token = state.start_job(&job_id)?;
    let mut emit = |event: UpdateEvent| {
        let _ = on_event.send(event);
    };
    let (data_dir, you) = (state.data_dir(), crate::timeline::Scope::new(crate::timeline::Actor::You));
    let work = crate::timeline::by(you, roll_back(&backend, &data_dir, &reference, &token, &mut emit));
    let result = crate::telemetry::work("image.rollback", &reference, work).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("image.rolled_back", format_args!("Roll back {reference}"), &[("image.reference", reference.clone())], &result);
    result
}
