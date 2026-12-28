//! Energy estimates (`energy` in Labs): what each engine and container costs in watts, from CPU
//! time and this computer's power model (`model`), with what the OS measures where it lets anyone
//! read it (`probe`): the battery's discharge on Windows, each process's energy on macOS, and the
//! processor's energy counter on Linux when it's readable. Every figure is an estimate and says so.
//!
//! Nothing runs while the flag is off. While it's on, Quayside asks where the power comes from
//! every 30 seconds (one system call, or a few small files on Linux) and samples every 10 seconds
//! on battery. On mains it samples only while a container's Stats tab shows, as the window asks
//! (`energy_sample`). Sampling reads the OS's own counters and never asks an engine. Samples stay
//! in memory for an hour; nothing is written or sent.

pub mod model;
pub mod probe;
mod sampler;

#[cfg(test)]
mod live;

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, SystemTime},
};

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

pub use sampler::EnergyView;
use sampler::Sampler;

use crate::{
    engine::{
        Backend,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineEvent, EngineKind},
    },
    features::{self, FeatureId, Here, Os},
    locks::LockExt,
};

/// Sent to the window with the whole view when what the status bar shows could change: the flag,
/// the power source, or an engine starting or stopping being busy while idle.
pub const EVENT: &str = "energy-changed";
/// Seconds between samples.
pub const EVERY: u64 = 10;
const POWER_EVERY: Duration = Duration::from_secs(30);
/// A sample is due this long after the last; the window asks every 10 seconds.
const DUE_MS: u64 = 9_000;
/// A look this recent can start a sample. Without one, two looks a second apart make the first.
const WARM_MS: u64 = 60_000;
/// The status bar notes an engine busy while idle while its newest sample is this recent.
const FRESH_MS: u64 = 5 * 60_000;
/// Insights hold on to it longer: sampling stops off battery, and a stretch just seen is still news.
const INSIGHT_MS: u64 = 30 * 60_000;

static STATE: LazyLock<Mutex<Sampler>> = LazyLock::new(|| Mutex::new(Sampler::new(Here::NOW.os, probe::cpus())));
/// One sample at a time: the background loop, the window and agents can all ask.
static SAMPLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// What each engine on this computer runs, as lists and events last said.
static RUNNING: LazyLock<Mutex<HashMap<EngineKind, Known>>> = LazyLock::new(Default::default);
/// For the engine in use, which `init` reads from the app's state.
static APP: OnceLock<AppHandle> = OnceLock::new();
/// What the window last heard, so it hears only of changes.
static TOLD: Mutex<Option<Told>> = Mutex::new(None);
/// How long what an engine runs stays known once Quayside stops following it, as after switching to
/// another engine: containers started from a terminal since then would go unseen.
const KNOWN_MS: u64 = INSIGHT_MS;

/// The running containers of an engine, and when a list or an event last said so.
struct Known {
    running: HashSet<String>,
    at: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Told {
    on: bool,
    battery: bool,
    busy: Vec<EngineKind>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn enabled() -> bool {
    features::enabled(FeatureId::Energy)
}

fn refuse() -> EngineResult<()> {
    if enabled() { Ok(()) } else { Err(EngineError::Unsupported(features::refusal(FeatureId::Energy))) }
}

// ───────────── What's running ─────────────

/// Remembers the containers an engine on this computer runs, from a list the window just read.
pub fn saw(backend: &Backend, containers: &[Container]) {
    if backend.remote().is_some() || !enabled() {
        return;
    }
    let running = containers.iter().filter(|c| c.state == ContainerState::Running).map(|c| c.id.clone()).collect();
    RUNNING.lock_safe().insert(backend.kind, Known { running, at: now_ms() });
}

/// Keeps that current between lists, as containers start and exit. Until a list has said what
/// runs, an event alone can't.
pub fn on_engine_event(backend: &Backend, event: &EngineEvent) {
    if event.object_type != "container" || backend.remote().is_some() || !enabled() {
        return;
    }
    if let Some(known) = RUNNING.lock_safe().get_mut(&event.engine) {
        apply(&mut known.running, &event.action, &event.id);
        known.at = now_ms();
    }
}

/// What a container event does to an engine's running containers. Docker and WSL Containers say
/// "die" and "destroy", Podman "died", "remove" and "cleanup"; IDs may be shortened either way.
fn apply(running: &mut HashSet<String>, action: &str, id: &str) {
    let verb = action.split([':', ' ']).next().unwrap_or_default().to_ascii_lowercase();
    match verb.as_str() {
        "start" | "restart" | "unpause" => {
            running.insert(id.to_string());
        }
        "die" | "died" | "destroy" | "remove" | "cleanup" => running.retain(|known| !(known.starts_with(id) || id.starts_with(known.as_str()))),
        _ => {}
    }
}

/// The engine in use, when it's on this computer: its list and its events keep what runs current,
/// even while the window is hidden and nothing lists.
fn followed() -> Option<EngineKind> {
    let active = APP.get()?.try_state::<crate::state::AppState>()?.active()?;
    active.remote.is_none().then_some(active.kind)
}

/// Whether an engine runs no container; None until a list has said, or once what it said is too
/// old for an engine Quayside no longer follows.
fn quiet(engine: EngineKind) -> Option<bool> {
    let followed = followed();
    known_quiet(RUNNING.lock_safe().get(&engine), followed == Some(engine), now_ms())
}

fn known_quiet(known: Option<&Known>, followed: bool, now: u64) -> Option<bool> {
    known.filter(|k| followed || now.saturating_sub(k.at) <= KNOWN_MS).map(|k| k.running.is_empty())
}

// ───────────── Sampling ─────────────

async fn look() -> EngineResult<probe::Look> {
    tokio::task::spawn_blocking(probe::look).await.map_err(|e| EngineError::Io(format!("Quayside couldn't read this computer's counters: {e}")))
}

/// Takes a sample if one is due. With no recent look, it takes two a second apart, so the first
/// figures don't wait 10 seconds.
async fn sample() -> EngineResult<()> {
    let _one = SAMPLING.lock().await;
    let now = now_ms();
    let (due, warm) = {
        let state = STATE.lock_safe();
        (state.sampled_at().is_none_or(|t| now.saturating_sub(t) >= DUE_MS), state.looked_at().is_some_and(|t| now.saturating_sub(t) <= WARM_MS))
    };
    if !due {
        return Ok(());
    }
    if !warm {
        let first = look().await?;
        STATE.lock_safe().step(now_ms(), first, quiet);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let next = look().await?;
    STATE.lock_safe().step(now_ms(), next, quiet);
    Ok(())
}

/// What energy estimates know now.
pub fn view() -> EnergyView {
    let on = enabled();
    STATE.lock_safe().view(on, EVERY, now_ms(), FRESH_MS)
}

/// Tells the window when what the status bar shows changed.
fn tell(app: &AppHandle) {
    let view = view();
    let told = Told { on: view.on, battery: view.power.on_battery(), busy: view.engines.iter().filter(|e| e.idle_busy.is_some()).map(|e| e.engine).collect() };
    {
        let mut last = TOLD.lock_safe();
        if last.as_ref() == Some(&told) {
            return;
        }
        *last = Some(told);
    }
    let _ = app.emit(EVENT, view);
}

/// Checks the power source while the flag is on, and samples on battery. With the flag off it
/// waits for the flag, with no timer.
pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let app = app.clone();
    let mut changes = features::subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            if !enabled() {
                STATE.lock_safe().clear();
                RUNNING.lock_safe().clear();
                tell(&app);
                if changes.changed().await.is_err() {
                    return;
                }
                continue;
            }
            let power = tokio::task::spawn_blocking(probe::power).await.unwrap_or_default();
            STATE.lock_safe().set_power(power);
            let battery = power.power.on_battery();
            if battery {
                let _ = sample().await;
            }
            tell(&app);
            let wait = if battery { Duration::from_secs(EVERY) } else { POWER_EVERY };
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { return },
                _ = tokio::time::sleep(wait) => {}
            }
        }
    });
}

// ───────────── Commands ─────────────

/// What energy estimates know now, without sampling.
#[crate::telemetry::command]
pub fn energy_status() -> EnergyView {
    view()
}

/// Samples if a sample is due, for a container's Stats tab, which asks every 10 seconds while it
/// shows.
#[crate::telemetry::command]
pub async fn energy_sample(app: AppHandle) -> EngineResult<EnergyView> {
    refuse()?;
    if STATE.lock_safe().looked_at().is_none() {
        let power = tokio::task::spawn_blocking(probe::power).await.unwrap_or_default();
        STATE.lock_safe().set_power(power);
    }
    sample().await?;
    tell(&app);
    Ok(view())
}

// ───────────── Insights ─────────────

/// Every engine that kept a CPU busy with no container running, while the samples are recent
/// enough to say so: the one in use, and any other on this computer whose containers Quayside
/// listed within `KNOWN_MS`, such as Docker Desktop's VM idling after you switched to WSL Containers.
pub fn facts() -> Vec<crate::insights::EnergyFacts> {
    if !enabled() {
        return Vec::new();
    }
    let (busy, power, device) = {
        let state = STATE.lock_safe();
        (state.idle_busy_all(now_ms(), INSIGHT_MS), state.power(), state.device().clone())
    };
    if busy.is_empty() {
        return Vec::new();
    }
    // Resource saver, once it's in Labs: whether it's on. It rests only the engine in use.
    let resource_saver = features::list().into_iter().find(|f| f.id == FeatureId::ResourceSaver).filter(|f| f.shipped && !f.hidden).map(|f| f.active);
    let in_use = followed();
    busy.into_iter()
        .map(|q| crate::insights::EnergyFacts {
            engine: q.engine,
            label: q.label,
            shared: q.shared,
            measured: q.measured,
            cpu: q.busy.cpu,
            watts: q.busy.watts,
            minutes: q.busy.until.saturating_sub(q.busy.since).div_ceil(60_000),
            samples: q.busy.samples,
            on_battery: power.power.on_battery(),
            draw_w: power.power.draw_w(),
            rated_w: device.rated_w,
            laptop: device.class == model::DeviceClass::Laptop,
            // Engines on Linux run on the computer itself, with no VM to rest.
            rests: Here::NOW.os != Os::Linux,
            resource_saver: resource_saver.filter(|_| in_use == Some(q.engine)),
        })
        .collect()
}

// ───────────── Agents and the command line ─────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContainerEnergy {
    name: String,
    cpu_percent: f64,
    watts: f64,
}

/// What agents and `quayside energy` read: a sample taken now if one is due, each engine's
/// processes, and the active engine's busiest containers, estimated from one stats read.
pub async fn report(backend: Option<&Backend>) -> EngineResult<Value> {
    refuse()?;
    if STATE.lock_safe().looked_at().is_none() {
        let power = tokio::task::spawn_blocking(probe::power).await.unwrap_or_default();
        STATE.lock_safe().set_power(power);
    }
    sample().await?;
    let view = view();
    let mut out = json!({
        "estimate": "Every figure is an estimate from CPU time and this computer's power model, except where measured says otherwise.",
        "power": view.power,
        "device": view.device,
        "source": view.source,
        "measured": view.measured,
        "engines": view.engines.iter().map(|e| json!({
            "engine": e.engine,
            "processes": e.label,
            "sharedWithOtherWork": e.shared,
            "measured": e.measured,
            "cpus": round(e.cpu, 3),
            "watts": round(e.watts, 2),
            "noContainerRunning": e.idle,
            "busyWhileIdle": e.idle_busy.map(|b| json!({ "minutes": b.until.saturating_sub(b.since).div_ceil(60_000), "cpus": round(b.cpu, 3), "watts": round(b.watts, 2) })),
        })).collect::<Vec<_>>(),
    });
    match backend {
        Some(b) if b.remote().is_some() => {
            out["containers"] = json!("The engine runs on another computer, so Quayside can't estimate its containers' energy here.")
        }
        Some(b) => {
            let per_cpu = view.engines.iter().find(|e| e.engine == b.kind).map_or(view.watts_per_cpu, |e| e.watts_per_cpu);
            let mut containers: Vec<ContainerEnergy> = b
                .stats()
                .await?
                .into_iter()
                .filter_map(|s| {
                    let cpu = s.cpu_percent?;
                    Some(ContainerEnergy { name: s.name, cpu_percent: round(cpu, 2), watts: round(cpu / 100.0 * per_cpu, 3) })
                })
                .collect();
            containers.sort_by(|a, b| b.watts.total_cmp(&a.watts));
            containers.truncate(10);
            out["containers"] = json!(containers);
        }
        None => {}
    }
    Ok(out)
}

fn round(value: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (value * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_events_keep_the_running_set_between_lists() {
        let mut running: HashSet<String> = ["4f2a9c01d3e5aa".to_string()].into();
        apply(&mut running, "exec_start: sh -c date", "4f2a9c01d3e5aa");
        assert_eq!(running.len(), 1, "an exec isn't a start or an exit");
        apply(&mut running, "start", "9e8d7c6b5a49");
        apply(&mut running, "died", "4f2a9c01d3e5");
        assert_eq!(running, ["9e8d7c6b5a49".to_string()].into(), "Podman's word, with a shortened ID");
        apply(&mut running, "destroy", "9e8d7c6b5a49");
        assert!(running.is_empty());
    }

    #[test]
    fn what_an_engine_runs_goes_stale_once_quayside_stops_following_it() {
        let at = 1_000_000;
        let idle = Known { running: HashSet::new(), at };
        assert_eq!(known_quiet(Some(&idle), false, at + KNOWN_MS), Some(true));
        assert_eq!(known_quiet(Some(&idle), false, at + KNOWN_MS + 1), None, "an engine left behind may have started containers since");
        assert_eq!(known_quiet(Some(&idle), true, at + 10 * KNOWN_MS), Some(true), "the engine in use is kept current by its events");
        let busy = Known { running: ["9e8d7c6b5a49".to_string()].into(), at };
        assert_eq!(known_quiet(Some(&busy), false, at), Some(false));
        assert_eq!(known_quiet(None, true, at), None, "nothing listed yet");
    }
}
