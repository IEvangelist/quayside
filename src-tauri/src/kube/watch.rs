//! Following a context's pods, so the Apps page and a Kubernetes app's page read the cluster again
//! when something changes rather than on a timer (docs/performance.md#kubernetes-apps).
//!
//! kubectl watches one kind at a time, so this watches pods: they change with nearly everything an
//! app does, from a rollout, a scale or a restart to a crash or a pod that can't be scheduled. The
//! page reads everything when they change, at most once in its own interval, and once a minute for
//! what changes without them, such as a Service. One `kubectl get pods --watch-only -o name` runs
//! for each context and namespace while a page shows them; the window stops it with `job_cancel`
//! when the page closes, the window hides or live updates pause. A watch the API server closes after
//! a while is made again at once. One that fails is tried again after 20 seconds, then 40, then every
//! minute, and the page reads on a timer meanwhile.

use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{Kubectl, kube_error, scope};
use crate::{
    engine::error::{EngineError, EngineResult},
    state::AppState,
    streams::{Signal, stream_lines},
};

/// What the window hears from a watch.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AppsWatch {
    /// The watch is up, so the page stops reading on a timer.
    Watching,
    /// Pods changed, or may have while the watch was down: read the apps again.
    Changed,
    /// The watch failed. Quayside tries again, and the page reads on a timer meanwhile.
    Lost,
}

/// How long a watch runs before it counts as up. kubectl gives up within a moment when it can't
/// reach the cluster or isn't allowed to watch pods.
pub const UP_AFTER: Duration = Duration::from_secs(5);
/// A watch that ran this long ended because the API server closes watches now and then (every 30 to
/// 60 minutes by default); one that ends sooner failed.
pub const SETTLED: Duration = Duration::from_secs(30);
pub const RETRY_FIRST: Duration = Duration::from_secs(20);
pub const RETRY_MAX: Duration = Duration::from_secs(60);
/// Changes that arrive together, such as a rollout's pods, are told once.
pub const QUIET: Duration = Duration::from_secs(1);

/// `get pods --watch-only -o name` in one namespace or all: a line for each change and nothing to
/// begin with, since the page has just read everything.
pub fn watch_args(namespace: Option<&str>) -> EngineResult<Vec<String>> {
    let mut args: Vec<String> = ["get", "pods", "--watch-only", "-o", "name"].map(String::from).into();
    args.extend(scope(namespace)?);
    Ok(args)
}

/// Tells the window about changes at most once per `QUIET`: the first at once, later ones when
/// `QUIET` has passed since the last it told.
#[derive(Default, Debug)]
pub struct Batch {
    pending: bool,
    told: Option<Instant>,
}

impl Batch {
    /// A pod changed at `now`. Whether to tell the window now.
    pub fn change(&mut self, now: Instant) -> bool {
        self.pending = true;
        self.due(now)
    }

    /// Whether a change held back is due at `now`.
    pub fn due(&mut self, now: Instant) -> bool {
        if self.pending && self.told.is_none_or(|t| now.saturating_duration_since(t) >= QUIET) {
            self.pending = false;
            self.told = Some(now);
            return true;
        }
        false
    }
}

/// What to do once a watch has ended after running `lived`, with `retry` the wait after the last
/// failure: make it again at once and read what changed meanwhile, or wait and try again.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Again,
    Wait(Duration),
}

pub fn after(lived: Duration, retry: Duration) -> Next {
    if lived >= SETTLED { Next::Again } else { Next::Wait(retry) }
}

/// Waits `pause`, or less when cancelled; says whether it was cancelled.
async fn pause_or_cancel(token: &CancellationToken, pause: Duration) -> bool {
    tokio::select! {
        _ = token.cancelled() => true,
        _ = tokio::time::sleep(pause) => false,
    }
}

/// Follows the pods in one namespace, or every one, until `token` is cancelled, telling `tell`
/// when the watch is up, when pods change and when the watch fails.
pub async fn follow(k: &Kubectl, namespace: Option<&str>, token: &CancellationToken, tell: &mut (dyn FnMut(AppsWatch) + Send)) -> EngineResult<()> {
    let args = k.argv(watch_args(namespace)?);
    let mut retry = RETRY_FIRST;
    // Whether the window was told the watch is up, and not that it failed since.
    let mut up = false;
    // Whether pods may have changed while no watch ran, so the next one to come up reads again.
    let mut missed = false;
    loop {
        let started = Instant::now();
        let mut batch = Batch::default();
        let mut errors: Vec<String> = Vec::new();
        let mut came_up = false;
        let ended = stream_lines(&k.exe, &args, token.clone(), |signal| match signal {
            Signal::Line { stderr: false, text } if !text.trim().is_empty() => {
                if batch.change(Instant::now()) {
                    tell(AppsWatch::Changed);
                }
            }
            Signal::Line { stderr: true, text } if errors.len() < 8 => errors.push(text),
            Signal::Tick => {
                let now = Instant::now();
                if !came_up && now.saturating_duration_since(started) >= UP_AFTER {
                    came_up = true;
                    if !up {
                        up = true;
                        tell(AppsWatch::Watching);
                    }
                    if std::mem::take(&mut missed) {
                        tell(AppsWatch::Changed);
                    }
                }
                if batch.due(now) {
                    tell(AppsWatch::Changed);
                }
            }
            _ => {}
        })
        .await;
        if token.is_cancelled() || matches!(ended, Err(EngineError::Cancelled)) {
            return Ok(());
        }
        match after(started.elapsed(), retry) {
            Next::Again => {
                retry = RETRY_FIRST;
                tell(AppsWatch::Changed);
            }
            Next::Wait(pause) => {
                if std::mem::take(&mut up) {
                    tell(AppsWatch::Lost);
                }
                missed = true;
                let why = match ended {
                    Err(EngineError::Command { .. }) if !errors.is_empty() => kube_error(&errors.join("\n"), "").to_string(),
                    Err(e) => e.to_string(),
                    Ok(()) => "kubectl stopped watching.".into(),
                };
                crate::telemetry::event(crate::telemetry::Level::Warn, "kube.apps_watch", format!("Watching {}'s pods stopped: {why}", k.context), &[]);
                if pause_or_cancel(token, pause).await {
                    return Ok(());
                }
                retry = (retry * 2).min(RETRY_MAX);
            }
        }
    }
}

/// Follows a context's pods in one namespace, or every one, while the window shows its apps, and
/// tells the window when to read them again. Runs until `job_cancel` stops it.
#[crate::telemetry::command]
pub async fn kube_apps_watch(
    state: State<'_, AppState>,
    context: String,
    namespace: Option<String>,
    job_id: String,
    on_event: Channel<AppsWatch>,
) -> EngineResult<()> {
    let k = Kubectl::new(&context)?;
    let token = state.start_job(&job_id)?;
    // A window that's gone can't stop the watch, so a message it can't take stops it.
    let mut tell = {
        let token = token.clone();
        move |e: AppsWatch| {
            if on_event.send(e).is_err() {
                token.cancel();
            }
        }
    };
    let result = follow(&k, namespace.as_deref(), &token, &mut tell).await;
    state.finish_job(&job_id);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_watch_of_pods_in_the_namespace_or_all_of_them() {
        assert_eq!(watch_args(Some("shop")).unwrap(), ["get", "pods", "--watch-only", "-o", "name", "-n", "shop"]);
        assert_eq!(watch_args(None).unwrap(), ["get", "pods", "--watch-only", "-o", "name", "--all-namespaces"]);
        assert!(watch_args(Some("-A")).is_err(), "a namespace can't pass for a flag");
        let k = Kubectl { exe: "kubectl".into(), context: "kind-dev".into(), global: Vec::new() };
        assert_eq!(k.argv(watch_args(Some("shop")).unwrap())[..2], ["--context", "kind-dev"]);
    }

    #[test]
    fn changes_that_arrive_together_are_told_once() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut batch = Batch::default();
        assert!(batch.change(at(0)), "the first change is told at once");
        assert!(!batch.change(at(10)) && !batch.change(at(400)), "a rollout's next pods wait");
        assert!(!batch.due(at(900)));
        assert!(batch.due(at(1_000)), "and are told once, a second after the first");
        assert!(!batch.due(at(5_000)), "nothing more is held back");
        assert!(batch.change(at(5_000)), "a change after a quiet second is told at once");
    }

    #[test]
    fn a_watch_the_server_closed_is_made_again_and_a_failed_one_waits() {
        assert_eq!(after(Duration::from_secs(45 * 60), RETRY_FIRST), Next::Again, "the API server closes watches after 30 to 60 minutes");
        assert_eq!(after(Duration::from_secs(2), RETRY_FIRST), Next::Wait(RETRY_FIRST), "kubectl couldn't reach the cluster");
        let mut retry = RETRY_FIRST;
        let mut waits = Vec::new();
        for _ in 0..4 {
            let Next::Wait(pause) = after(Duration::ZERO, retry) else { unreachable!() };
            waits.push(pause.as_secs());
            retry = (retry * 2).min(RETRY_MAX);
        }
        assert_eq!(waits, [20, 40, 60, 60], "at most one try a minute while it keeps failing");
    }

    #[test]
    fn the_window_hears_each_kind_by_name() {
        let named = |e: AppsWatch| serde_json::to_value(e).unwrap()["kind"].as_str().unwrap().to_string();
        assert_eq!([named(AppsWatch::Watching), named(AppsWatch::Changed), named(AppsWatch::Lost)], ["watching", "changed", "lost"]);
    }
}
