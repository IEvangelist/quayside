//! A session's runner against a fake engine and app: routing file events, waiting for folders that
//! went away, re-syncing after lost events, checking the app still runs, rebuilds that are
//! superseded or committed, and how a session stops.

use std::sync::atomic::Ordering as AtomicOrdering;

use notify::event::{CreateKind, DataChange, Flag, ModifyKind, RemoveKind};

use super::{
    fake::{Call, FakeHost, HostState, container},
    *,
};

const SYNC: &str = "- action: sync\n  path: ./web/public\n  target: /app/public\n  ignore:\n    - '*.tmp'";
const REBUILD: &str = "- action: rebuild\n  path: ./web/package.json";

/// A temporary folder, removed when the test ends.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Setup {
    dir: TempDir,
    host: FakeHost,
    runner: Runner<FakeHost>,
    token: CancellationToken,
    fs_tx: UnboundedSender<notify::Result<notify::Event>>,
    fs_rx: UnboundedReceiver<notify::Result<notify::Event>>,
    done_rx: UnboundedReceiver<Done>,
    control_tx: UnboundedSender<Control>,
    control_rx: UnboundedReceiver<Control>,
}

/// A Compose app named shop whose web service has `rules` (YAML list items), with a running
/// container, a fake engine, and a scheduler that runs changes as soon as they're asked for.
fn setup(name: &str, rules: &str) -> Setup {
    let dir = std::env::temp_dir().join(format!("quayside-watch-runner-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("web/public")).unwrap();
    std::fs::write(dir.join("web/public/index.html"), "one").unwrap();
    std::fs::write(dir.join("web/package.json"), r#"{"version":"1.0.0"}"#).unwrap();
    std::fs::write(dir.join("web/config.json"), "{}").unwrap();
    let rules: String = rules.lines().map(|l| format!("        {l}\n")).collect();
    std::fs::write(dir.join("compose.yaml"), format!("name: shop\nservices:\n  web:\n    build: ./web\n    develop:\n      watch:\n{rules}")).unwrap();
    let project = compose::load(&dir.join("compose.yaml")).unwrap();
    let spec = WatchSpec::from_compose(&project);
    assert!(spec.issues.is_empty(), "{:?}", spec.issues);
    let rules = compile(&spec);
    let roots = roots(&rules);

    let host = FakeHost::default();
    host.engine().set_containers(vec![container("shop", "web", "c1", ContainerState::Running)]);
    let shared = Arc::new(Mutex::new(Shared {
        engine: EngineKind::Docker,
        app: "shop".into(),
        file: project.file.clone(),
        services: vec!["web".into()],
        started_ms: now_ms(),
        state: WatchState::Watching,
        activity: None,
        stopped_reason: None,
        events: VecDeque::new(),
    }));
    let token = CancellationToken::new();
    let (fs_tx, fs_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = mpsc::unbounded_channel();
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    // Events reach the runner from the test, so the OS's own reports can't race it.
    let watcher = notify::recommended_watcher(|_| {}).unwrap();
    let runner = Runner {
        env: Env { host: host.clone(), engine: EngineKind::Docker, name: "shop".into(), project: Arc::new(project), shared, session: token.clone(), synced: Default::default() },
        rules: Arc::new(rules),
        watcher,
        roots,
        missing: BTreeMap::new(),
        scheduler: Scheduler::new(Duration::ZERO, Duration::ZERO),
        inflight: HashMap::new(),
        prints: fingerprint::Fingerprints::default(),
        check_at: None,
        done_tx,
    };
    Setup { dir: TempDir(dir), host, runner, token, fs_tx, fs_rx, done_rx, control_tx, control_rx }
}

impl Setup {
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.0.join(rel)
    }

    fn state(&self) -> WatchState {
        self.runner.env.shared.lock_safe().state
    }

    /// Runs whatever's due and waits until every batch has finished.
    async fn settle(&mut self) {
        self.runner.dispatch();
        while !self.runner.inflight.is_empty() {
            let done = self.next_done().await;
            self.runner.on_done(done);
            self.runner.dispatch();
        }
    }

    async fn next_done(&mut self) -> Done {
        tokio::time::timeout(Duration::from_secs(10), self.done_rx.recv()).await.expect("the batch finishes").expect("the runner is listening")
    }

    /// Adds this session to the app's list, as `start` does.
    fn register(&self) {
        let session = Session { shared: self.runner.env.shared.clone(), token: self.token.clone(), control: self.control_tx.clone() };
        self.host.0.watches.sessions.lock_safe().insert((EngineKind::Docker, "shop".into()), session);
    }

    /// Runs the session's loop in the background, as `start` does.
    fn spawn(self) -> (tokio::task::JoinHandle<()>, FakeHost, UnboundedSender<notify::Result<notify::Event>>, UnboundedSender<Control>, TempDir) {
        self.register();
        let Setup { dir, host, runner, token, fs_tx, fs_rx, done_rx, control_tx, control_rx } = self;
        (tokio::spawn(runner.run(token, fs_rx, done_rx, control_rx)), host, fs_tx, control_tx, dir)
    }
}

fn event(kind: notify::EventKind, path: &Path) -> notify::Result<notify::Event> {
    Ok(notify::Event::new(kind).add_path(path.to_path_buf()))
}

fn saved(path: &Path) -> notify::Result<notify::Event> {
    event(FsKind::Modify(ModifyKind::Data(DataChange::Content)), path)
}

/// What the watcher sends when Windows dropped events.
fn overflowed() -> notify::Result<notify::Event> {
    Ok(notify::Event::new(FsKind::Other).set_flag(Flag::Rescan))
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn changes_reach_the_rules_that_take_them_once_per_content() {
    let mut s = setup("route", &format!("{SYNC}\n{REBUILD}"));
    let index = s.path("web/public/index.html");
    std::fs::write(&index, "two").unwrap();
    s.runner.on_fs(saved(&index));
    s.runner.on_fs(event(FsKind::Access(notify::event::AccessKind::Read), &index));
    let due = s.runner.scheduler.take_due(Instant::now());
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].1.rules[&0].keys().collect::<Vec<_>>(), [&index]);
    assert_eq!(due[0].1.rebuild, None);
    s.runner.scheduler.finish("web", Outcome::Finished);

    s.runner.on_fs(saved(&index));
    assert_eq!(s.runner.scheduler.deadline(), None, "the same content again does nothing");
    std::fs::write(s.path("web/public/x.tmp"), "scratch").unwrap();
    s.runner.on_fs(event(FsKind::Create(CreateKind::File), &s.path("web/public/x.tmp")));
    assert_eq!(s.runner.scheduler.deadline(), None, "the rule ignores it");

    let package = s.path("web/package.json");
    std::fs::write(&package, r#"{"version":"1.0.1"}"#).unwrap();
    s.runner.on_fs(saved(&package));
    let due = s.runner.scheduler.take_due(Instant::now());
    assert_eq!(due[0].1.rebuild.as_ref(), Some(&package));
}

#[tokio::test]
async fn syncing_then_restarting_and_restarting_alone() {
    let mut s = setup("restart", "- action: sync+restart\n  path: ./web/public\n  target: /app/public\n- action: restart\n  path: ./web/config.json");
    let index = s.path("web/public/index.html");
    std::fs::write(&index, "two").unwrap();
    s.runner.on_fs(saved(&index));
    s.settle().await;
    let engine = s.host.engine().clone();
    let calls = engine.calls();
    assert!(matches!(&calls[..], [Call::Containers, Call::Archive { container, .. }, Call::Action(id, ContainerAction::Restart)] if container == "c1" && id == "c1"), "{calls:?}");
    assert_eq!(engine.copied()[0]["app/public/index.html"].bytes, b"two");
    assert_eq!(s.host.messages(), ["Synced web/public/index.html to web", "Restarted web"]);
    assert_eq!(s.state(), WatchState::Watching);

    engine.clear();
    std::fs::write(s.path("web/config.json"), r#"{"debug":true}"#).unwrap();
    s.runner.on_fs(saved(&s.path("web/config.json")));
    s.settle().await;
    assert_eq!(engine.calls(), [Call::Containers, Call::Action("c1".into(), ContainerAction::Restart)], "nothing to copy, just the restart");

    // Without a container the change can't land, so the same content counts next time.
    engine.set_containers(Vec::new());
    std::fs::write(&index, "three").unwrap();
    s.runner.on_fs(saved(&index));
    s.settle().await;
    assert_eq!(s.host.messages().last().unwrap(), "web has no container, so the change wasn't copied");
    s.runner.on_fs(saved(&index));
    assert!(s.runner.scheduler.deadline().is_some(), "failed work is tried again");
}

#[tokio::test]
async fn lost_events_resync_everything_and_delete_what_went() {
    let mut s = setup("overflow", SYNC);
    std::fs::write(s.path("web/public/old.css"), "a{}").unwrap();
    std::fs::create_dir_all(s.path("web/public/gone")).unwrap();
    std::fs::write(s.path("web/public/gone/deep.js"), "x").unwrap();
    let engine = s.host.engine().clone();

    // The first re-sync has nothing to compare with, so it only copies.
    s.runner.on_fs(overflowed());
    s.settle().await;
    assert!(engine.removed().is_empty());
    assert_eq!(engine.copied()[0].keys().collect::<Vec<_>>(), ["app/public/gone/deep.js", "app/public/index.html", "app/public/old.css"]);

    std::fs::remove_file(s.path("web/public/old.css")).unwrap();
    std::fs::remove_dir_all(s.path("web/public/gone")).unwrap();
    std::fs::write(s.path("web/public/new.js"), "n").unwrap();
    std::fs::write(s.path("web/public/x.tmp"), "scratch").unwrap();
    engine.clear();
    s.runner.on_fs(overflowed());
    s.settle().await;
    assert_eq!(engine.removed(), [["/app/public/gone", "/app/public/old.css"]], "what the watcher didn't report is deleted too, emptied folders included");
    assert_eq!(engine.copied()[0].keys().collect::<Vec<_>>(), ["app/public/index.html", "app/public/new.js"]);
    assert!(matches!(&engine.calls()[..], [Call::Containers, Call::Run(_), Call::Archive { .. }]), "deletions go first");
    assert_eq!(s.host.messages().last().unwrap(), "Synced 2 files to web and removed 2");

    engine.clear();
    s.runner.on_fs(overflowed());
    s.settle().await;
    assert!(engine.removed().is_empty(), "nothing is deleted twice");
}

#[tokio::test]
async fn the_folder_as_it_was_at_the_start_counts_too() {
    let mut s = setup("baseline", SYNC);
    std::fs::write(s.path("web/public/old.css"), "a{}").unwrap();
    s.runner.note_baseline();
    let synced = s.runner.env.synced.clone();
    until("the baseline", || synced.lock_safe().contains_key(&0)).await;
    std::fs::remove_file(s.path("web/public/old.css")).unwrap();
    s.runner.on_fs(overflowed());
    s.settle().await;
    assert_eq!(s.host.engine().removed(), [["/app/public/old.css"]]);
}

#[tokio::test]
async fn a_replaced_session_stops_and_cant_stop_its_replacement() {
    let (old, new) = (setup("replaced-old", SYNC), setup("replaced-new", SYNC));
    old.register();
    let w = &old.host.0.watches;
    w.replace(EngineKind::Docker, "shop", Session { shared: new.runner.env.shared.clone(), token: new.token.clone(), control: new.control_tx.clone() });
    assert!(old.token.is_cancelled(), "the replaced session stops");
    assert_eq!(old.runner.env.shared.lock_safe().stopped_reason, None, "quietly");
    assert!(!w.stop_own(EngineKind::Docker, "shop", &old.runner.env.shared, Some("shop isn't running anymore".into())));
    assert!(w.active(EngineKind::Docker, "shop") && !new.token.is_cancelled(), "its replacement keeps running");
    assert!(w.stop_own(EngineKind::Docker, "shop", &new.runner.env.shared, Some("shop isn't running anymore".into())));
    assert!(new.token.is_cancelled() && !w.active(EngineKind::Docker, "shop"));
}

#[tokio::test]
async fn a_file_watched_alone_is_watched_again_after_a_rename_over_save() {
    let mut s = setup("file-root", REBUILD);
    let package = s.path("web/package.json");
    std::fs::write(&package, r#"{"version":"1.0.1"}"#).unwrap();
    s.runner.on_fs(event(FsKind::Remove(RemoveKind::File), &package));
    assert!(s.runner.missing.is_empty(), "it's back already, so it's watched again at once");
    assert!(s.runner.scheduler.deadline().is_some(), "and the change counts");

    std::fs::remove_file(&package).unwrap();
    s.runner.on_fs(event(FsKind::Remove(RemoveKind::File), &package));
    assert!(s.runner.missing.contains_key(&package), "gone for now, so it's waited for");
}

#[tokio::test]
async fn a_folder_that_goes_away_is_waited_for_and_resynced_when_back() {
    let mut s = setup("missing", SYNC);
    let root = s.path("web/public");
    std::fs::remove_dir_all(&root).unwrap();
    s.runner.on_fs(event(FsKind::Remove(RemoveKind::Folder), &root));
    s.runner.on_fs(event(FsKind::Remove(RemoveKind::Folder), &root));
    assert_eq!(s.host.messages(), ["web/public isn't there anymore. Quayside watches it again once it's back."], "said once");
    assert_eq!(s.state(), WatchState::Waiting);
    assert_eq!(s.runner.scheduler.deadline(), None, "nothing to sync while it's gone");

    s.runner.retry_missing();
    assert_eq!(s.runner.missing[&root].1, RETRY_FIRST, "not due yet");
    s.runner.missing.get_mut(&root).unwrap().0 = Instant::now();
    s.runner.retry_missing();
    assert_eq!(s.runner.missing[&root].1, RETRY_FIRST * 2, "still gone, so it waits longer");
    for _ in 0..10 {
        s.runner.missing.get_mut(&root).unwrap().0 = Instant::now();
        s.runner.retry_missing();
    }
    assert_eq!(s.runner.missing[&root].1, RETRY_MAX);

    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.html"), "back").unwrap();
    s.runner.missing.get_mut(&root).unwrap().0 = Instant::now();
    s.runner.retry_missing();
    assert!(s.runner.missing.is_empty());
    assert_eq!(s.state(), WatchState::Watching);
    assert_eq!(s.host.messages().last().unwrap(), "web/public is back, so Quayside is watching it again");
    s.settle().await;
    assert_eq!(s.host.engine().copied()[0]["app/public/index.html"].bytes, b"back", "what changed meanwhile is copied");
}

#[tokio::test]
async fn a_watcher_that_fails_waits_for_its_folders() {
    let mut s = setup("failed", SYNC);
    let root = s.path("web/public");
    s.runner.on_fs(Err(notify::Error::generic("buffer gone").add_path(root.join("index.html"))));
    assert!(s.runner.missing.contains_key(&root));
    let messages = s.host.messages();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].starts_with("web/public stopped reporting changes (buffer gone"), "{messages:?}");

    // An error that names no path loses every folder.
    let mut s = setup("failed-all", &format!("{SYNC}\n{REBUILD}"));
    s.runner.on_fs(Err(notify::Error::generic("gone")));
    assert_eq!(s.runner.missing.len(), s.runner.roots.len());
    assert_eq!(s.state(), WatchState::Waiting);
}

#[tokio::test]
async fn whether_the_app_still_runs() {
    let mut s = setup("still-runs", SYNC);
    let engine = s.host.engine().clone();
    assert!(s.runner.app_still_runs().await);
    engine.set_containers(vec![container("shop", "web", "c1", ContainerState::Exited), container("other", "web", "c2", ContainerState::Running)]);
    assert!(!s.runner.app_still_runs().await, "another app's container doesn't count");
    engine.set_unlisted(true);
    assert!(s.runner.app_still_runs().await, "an engine that doesn't answer isn't a reason to stop");

    // Rebuilds and restarts stop containers on purpose, so it looks again once they're done.
    engine.clear();
    s.runner.scheduler.record("web", 0, s.path("web/public"), Change::Tree, false, Instant::now());
    s.runner.scheduler.take_due(Instant::now());
    assert!(s.runner.app_still_runs().await);
    assert!(s.runner.check_at.is_some());
    assert!(engine.calls().is_empty());

    s.runner.env.host = FakeHost(Arc::new(HostState { no_engine: true, ..Default::default() }));
    s.runner.scheduler.finish("web", Outcome::Finished);
    assert!(!s.runner.app_still_runs().await, "without the engine, it can't be watched");
}

#[tokio::test]
async fn a_rebuild_is_superseded_while_building_but_not_while_replacing() {
    let mut s = setup("rebuild", REBUILD);
    let package = s.path("web/package.json");
    let rebuilds = |s: &Setup| s.host.0.rebuilds.lock_safe().len();
    std::fs::write(&package, r#"{"version":"1.0.1"}"#).unwrap();
    s.runner.on_fs(saved(&package));
    s.runner.dispatch();
    until("the rebuild", || rebuilds(&s) == 1).await;

    // A newer change while it builds cancels it, and it starts over with both.
    std::fs::write(&package, r#"{"version":"1.0.2"}"#).unwrap();
    s.runner.on_fs(saved(&package));
    let done = s.next_done().await;
    assert!(matches!(done, Done::Finished { outcome: Outcome::Cancelled, .. }));
    s.runner.on_done(done);
    s.runner.dispatch();
    until("the second rebuild", || rebuilds(&s) == 2).await;

    // Once it's replacing containers, a newer change waits for it.
    s.host.0.commit.notify_one();
    let done = s.next_done().await;
    assert!(matches!(done, Done::Committed(_)));
    s.runner.on_done(done);
    std::fs::write(&package, r#"{"version":"1.0.3"}"#).unwrap();
    s.runner.on_fs(saved(&package));
    assert!(!s.runner.inflight["web"].0.is_cancelled());
    s.host.0.release.notify_one();
    let done = s.next_done().await;
    assert!(matches!(done, Done::Finished { outcome: Outcome::Finished, .. }));
    s.runner.on_done(done);
    s.runner.dispatch();
    until("the follow-up rebuild", || rebuilds(&s) == 3).await;
    assert_eq!(s.host.0.rebuilds.lock_safe()[2], ("web".to_string(), "web/package.json".to_string()));
}

#[tokio::test]
async fn stopping_while_replacing_containers_ends_the_session_and_keeps_its_history() {
    let s = setup("stop-replacing", REBUILD);
    let package = s.path("web/package.json");
    let (task, host, fs_tx, _control, _dir) = s.spawn();
    std::fs::write(&package, r#"{"version":"1.0.1"}"#).unwrap();
    fs_tx.send(saved(&package)).unwrap();
    until("the rebuild", || host.0.rebuilds.lock_safe().len() == 1).await;
    host.0.commit.notify_one();
    until("replacing containers", || host.0.committed.load(AtomicOrdering::SeqCst)).await;

    let key = (EngineKind::Docker, "shop".to_string());
    assert!(host.0.watches.stop(EngineKind::Docker, "shop", Some("you turned Watch off".into())));
    tokio::time::timeout(Duration::from_secs(10), task).await.expect("the session ends without waiting for the rebuild").unwrap();
    assert_eq!(host.messages().last().unwrap(), "Stopped watching: you turned Watch off");
    assert_eq!(host.notices().last().unwrap().state, WatchState::Stopped);
    assert!(host.0.watches.ended.lock_safe().contains_key(&key), "its history stays on the Watch tab");
    assert!(!host.0.watches.active(EngineKind::Docker, "shop"));
    assert!(host.0.tokens.lock_safe()[0].is_cancelled(), "the session tells its work to stop");
    // The rebuild finishes replacing containers on its own; nobody's listening, and that's fine.
    host.0.release.notify_one();
}

#[tokio::test]
async fn a_replaced_session_stops_quietly() {
    let s = setup("replaced", SYNC);
    let (task, host, _fs, _control, _dir) = s.spawn();
    until("the start", || !host.messages().is_empty()).await;
    assert_eq!(host.messages(), ["Watching web"]);
    // `start` stops the old session without a reason before the new one takes its place.
    host.0.watches.stop(EngineKind::Docker, "shop", None);
    tokio::time::timeout(Duration::from_secs(10), task).await.unwrap().unwrap();
    assert_eq!(host.messages(), ["Watching web"], "no Stopped event from the old session");
    assert!(host.0.watches.ended.lock_safe().is_empty());
}

#[tokio::test]
async fn the_session_ends_when_the_app_stops() {
    let s = setup("app-stopped", SYNC);
    s.host.engine().set_containers(vec![container("shop", "web", "c1", ContainerState::Exited)]);
    let (task, host, _fs, control, _dir) = s.spawn();
    control.send(Control::Check).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task).await.unwrap().unwrap();
    assert_eq!(host.messages().last().unwrap(), "Stopped watching: shop isn't running anymore");
    assert!(host.0.watches.ended.lock_safe().contains_key(&(EngineKind::Docker, "shop".to_string())));
}

#[test]
fn app_actions_that_start_a_session() {
    use AppAction::*;
    // Apply Changes follows the compose file's latest rules, and resumes a remembered session.
    assert!(starts_after(Up, true, true));
    assert!(starts_after(Up, true, false));
    assert!(starts_after(Up, false, true));
    assert!(!starts_after(Up, false, false));
    // Start and Restart resume watching you'd turned on, unless it's still going.
    for action in [Start, Restart] {
        assert!(starts_after(action, false, true));
        assert!(!starts_after(action, true, true), "a session that survived the restart carries on");
        assert!(!starts_after(action, false, false));
    }
    for action in [Stop, Down] {
        assert!(!starts_after(action, false, true));
    }
}
