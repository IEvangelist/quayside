//! `testcontainers.json` in the data folder: the switches, the stable port rules and the last
//! [`super::MAX_SESSIONS`] sessions. The proxy never waits on the disk: a change only marks the
//! recorder dirty, and a writer thread tells the window (at most every 150 ms) and saves (at most
//! every 2 seconds).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use tauri::{AppHandle, Emitter};

use super::{model::Saved, recorder::Recorder};
use crate::persist;

const SETTLE: Duration = Duration::from_millis(150);
const SAVE_EVERY: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(3600);

pub fn load(path: &Path) -> Saved {
    persist::load_json(path).unwrap_or_default()
}

pub fn save(path: &Path, saved: &Saved) {
    if let Err(e) = persist::write_json(path, saved) {
        crate::telemetry::warn("Test sessions · save", path.display(), &format!("Couldn't save test sessions: {e}"));
    }
}

/// Starts the writer: every change to `rec` tells the window and, a little later, reaches `path`.
pub fn start(rec: &'static Recorder, path: PathBuf, app: Option<AppHandle>) {
    let (tx, rx) = mpsc::channel::<()>();
    let dirty = Arc::new(AtomicBool::new(false));
    let marked = dirty.clone();
    rec.on_change(move || {
        if !marked.swap(true, Ordering::AcqRel) {
            let _ = tx.send(());
        }
    });
    let spawned = std::thread::Builder::new().name("quayside-test-sessions".into()).spawn(move || {
        let mut saved_at: Option<Instant> = None;
        let mut unsaved = false;
        loop {
            let wait = if unsaved { SAVE_EVERY.saturating_sub(saved_at.map_or(SAVE_EVERY, |t| t.elapsed())) } else { IDLE };
            match rx.recv_timeout(wait) {
                Ok(()) => {
                    // A burst of requests is one change to the window.
                    std::thread::sleep(SETTLE);
                    dirty.store(false, Ordering::Release);
                    while rx.try_recv().is_ok() {}
                    if let Some(app) = &app {
                        let _ = app.emit(super::EVENT, ());
                    }
                    unsaved = true;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if unsaved && saved_at.is_none_or(|t| t.elapsed() >= SAVE_EVERY) {
                save(&path, &rec.saved());
                saved_at = Some(Instant::now());
                unsaved = false;
            }
        }
    });
    if let Err(e) = spawned {
        crate::telemetry::warn("Test sessions · save", "writer", &format!("Couldn't start the writer: {e}"));
    }
}
