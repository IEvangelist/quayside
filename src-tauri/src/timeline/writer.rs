//! The writer thread. Every change to timeline files happens here, one at a time, so appends, trims,
//! snapshots and deletes never race, and recording costs its caller a channel send. The window hears
//! which timelines changed once a burst has landed, at most a tenth of a second after it began.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::{
    EVENT, Entry, Subject, now_ms,
    store::{self, Store},
};
use crate::{engine::model::EngineKind, locks::LockExt};

/// How long the writer gathers work before telling the window, so a burst is one message.
const BATCH: Duration = Duration::from_millis(100);
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// The longest a caller waits for work it asked to see finished.
const WAIT: Duration = Duration::from_secs(30);

type Work = Box<dyn FnOnce(&Store) + Send>;

enum Job {
    Append { engine: EngineKind, folder: String, subjects: Vec<Subject>, entry: Box<Entry> },
    Run(Work),
}

struct Writer {
    tx: Sender<Job>,
    root: PathBuf,
}

static WRITER: Mutex<Option<Writer>> = Mutex::new(None);
static APP: OnceLock<AppHandle> = OnceLock::new();

/// Starts the writer for timelines under `root`, telling `app`'s window what changes.
pub fn init(app: Option<AppHandle>, root: PathBuf) {
    if let Some(app) = app {
        let _ = APP.set(app);
    }
    *WRITER.lock_safe() = Some(Writer { tx: spawn(root.clone()), root });
}

/// Where timelines live, once Quayside has started recording into its data folder.
pub fn root() -> Option<PathBuf> {
    WRITER.lock_safe().as_ref().map(|w| w.root.clone())
}

/// The engine in use when it's on another computer: its kind and id.
pub fn remote_in_use() -> Option<(EngineKind, String)> {
    use tauri::Manager;
    let active = APP.get()?.try_state::<crate::state::AppState>()?.active()?;
    Some((active.kind, active.remote?.id))
}

fn send(job: Job) {
    let mut guard = WRITER.lock_safe();
    let Some(writer) = guard.as_mut() else { return };
    if let Err(mpsc::SendError(job)) = writer.tx.send(job) {
        // The thread ended (a panic in someone's work); start another and hand it the job.
        writer.tx = spawn(writer.root.clone());
        let _ = writer.tx.send(job);
    }
}

/// Adds an entry to each subject's timeline.
pub fn append(engine: EngineKind, subjects: Vec<Subject>, entry: Entry) {
    if !subjects.is_empty() {
        // The folder is settled now: by the time the writer gets to it, another engine may be in use.
        send(Job::Append { engine, folder: store::engine_dir(engine), subjects, entry: Box::new(entry) });
    }
}

/// Runs `work` on the writer thread, after everything handed over before it.
pub fn run(work: impl FnOnce(&Store) + Send + 'static) {
    send(Job::Run(Box::new(work)));
}

/// Runs `work` on the writer thread and waits for its result. Call it off the async runtime.
pub fn wait<T: Send + 'static>(work: impl FnOnce(&Store) -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    run(move |store| {
        let _ = tx.send(work(store));
    });
    rx.recv_timeout(WAIT).ok()
}

fn spawn(root: PathBuf) -> Sender<Job> {
    let (tx, rx) = mpsc::channel();
    let started = std::thread::Builder::new().name("timeline".into()).spawn(move || work(&rx, &Store::new(root)));
    if let Err(e) = started {
        crate::telemetry::warn("timeline", "writer", &format!("Couldn't start the change timeline's writer: {e}"));
    }
    tx
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Changed {
    engine: EngineKind,
    subjects: Vec<Subject>,
}

/// What the thread remembers between jobs.
#[derive(Default)]
struct Memory {
    /// Files checked for a last line cut short, once each per run of Quayside.
    mended: HashSet<PathBuf>,
    /// Files whose write failed, so the log says so once.
    warned: HashSet<PathBuf>,
    swept: i64,
}

fn work(rx: &Receiver<Job>, store: &Store) {
    let mut memory = Memory::default();
    while let Ok(first) = rx.recv() {
        let deadline = Instant::now() + BATCH;
        let mut changed: Vec<(EngineKind, Subject)> = Vec::new();
        let mut next = Some(first);
        while let Some(job) = next.take() {
            handle(store, job, &mut changed, &mut memory);
            next = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(job) => Some(job),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    notify(&changed);
                    return;
                }
            };
        }
        notify(&changed);
        let now = now_ms();
        if now - memory.swept > DAY_MS {
            store.sweep(now);
            memory.swept = now;
        }
    }
}

fn handle(store: &Store, job: Job, changed: &mut Vec<(EngineKind, Subject)>, memory: &mut Memory) {
    let (engine, folder, subjects, entry) = match job {
        Job::Run(work) => return work(store),
        Job::Append { engine, folder, subjects, entry } => (engine, folder, subjects, entry),
    };
    let Ok(line) = serde_json::to_vec(&*entry) else { return };
    let now = now_ms();
    for subject in subjects {
        let path = store.path_in(&folder, &subject);
        if memory.mended.len() > 10_000 {
            memory.mended.clear();
        }
        if memory.mended.insert(path.clone()) {
            let _ = store::mend(&path);
        }
        match store::append(&path, &line, now) {
            Ok(()) => {
                if !changed.iter().any(|(e, s)| *e == engine && *s == subject) {
                    changed.push((engine, subject));
                }
            }
            Err(e) => {
                if memory.warned.insert(path.clone()) {
                    crate::telemetry::warn("timeline", path.display(), &format!("Couldn't record in the change timeline: {e}"));
                }
            }
        }
    }
}

fn notify(changed: &[(EngineKind, Subject)]) {
    let Some(app) = APP.get() else { return };
    let mut engines: Vec<EngineKind> = Vec::new();
    for (engine, _) in changed {
        if !engines.contains(engine) {
            engines.push(*engine);
        }
    }
    for engine in engines {
        let subjects = changed.iter().filter(|(e, _)| *e == engine).map(|(_, s)| s.clone()).collect();
        let _ = app.emit(EVENT, Changed { engine, subjects });
    }
}
