use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::{
    attribution::{self, Known},
    changes::{self, ConvergedFacts, Report},
    commands,
    compose::{self, Snapshots},
    events,
    store::{self, Query, State, Store},
    *,
};
use crate::{
    apps::AppAction,
    engine::{Backend, EnvVar, PortSpec, RunSpec, error::EngineError, model::EngineKind},
    persist,
};

/// 2026-12-21 16:30 UTC, where the demo's clock starts.
const NOW: i64 = 1_797_870_600_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-timeline-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn entry(at: i64, title: &str) -> Entry {
    Entry { at, kind: Kind::Start, by: Actor::Engine, title: title.into(), container: Some("shop-web-1".into()), ..Entry::default() }
}

fn line(e: &Entry) -> Vec<u8> {
    serde_json::to_vec(e).unwrap()
}

fn titles(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.title.as_str()).collect()
}

fn backend(kind: EngineKind) -> Backend {
    Backend { kind, exe: PathBuf::from("docker"), prefix: Vec::new() }
}

// ───────────── Files ─────────────

#[test]
fn names_become_file_names_that_cant_escape_or_collide() {
    assert_eq!(store::stem("shop-web-1"), "shop-web-1");
    assert_eq!(store::stem("my.app_2"), "my.app_2");
    let long = "x".repeat(101);
    for name in ["../etc", "Shop", "con", "COM1", "lpt9", "a/b", "a\\b", "web.", ".hidden", "", "naïve", long.as_str()] {
        let stem = store::stem(name);
        assert!(stem.starts_with('~') && stem.len() == 17, "{name} -> {stem}");
    }
    assert_ne!(store::stem("Shop"), store::stem("shop"), "names that differ by case keep their own files");
    let s = Store::new(PathBuf::from("root"));
    assert_eq!(s.path(EngineKind::Docker, &Subject::App("shop".into())), Path::new("root").join("docker").join("apps").join("shop.jsonl"));
    assert_eq!(s.path(EngineKind::Wslc, &Subject::Container("shop-web-1".into())), Path::new("root").join("wslc").join("containers").join("shop-web-1.jsonl"));
}

#[test]
fn a_timeline_reads_newest_first_a_page_at_a_time() {
    let dir = temp("pages");
    let path = dir.join("docker").join("containers").join("shop-web-1.jsonl");
    for i in 0..10 {
        store::append(&path, &line(&entry(NOW - 10_000 + i * 1000, &format!("e{i}"))), NOW).unwrap();
    }
    let first = store::read(&path, &Query { before: None, after: None, limit: 4 }, NOW).unwrap();
    assert_eq!(titles(&first.entries), ["e9", "e8", "e7", "e6"]);
    assert!(first.more);
    let next = store::read(&path, &Query { before: Some(first.entries[3].at), after: None, limit: 4 }, NOW).unwrap();
    assert_eq!(titles(&next.entries), ["e5", "e4", "e3", "e2"]);
    let last = store::read(&path, &Query { before: Some(next.entries[3].at), after: None, limit: 4 }, NOW).unwrap();
    assert_eq!(titles(&last.entries), ["e1", "e0"]);
    assert!(!last.more);
    assert_eq!(store::read(&dir.join("missing.jsonl"), &Query { before: None, after: None, limit: 4 }, NOW).unwrap().entries.len(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_action_written_after_its_events_sorts_before_them_and_bad_lines_are_skipped() {
    use std::io::Write;
    let dir = temp("order");
    let path = dir.join("app.jsonl");
    store::append(&path, &line(&entry(NOW - 3000, "created")), NOW).unwrap();
    store::append(&path, &line(&entry(NOW - 2000, "started")), NOW).unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(file, "not json\n{{\"at\":5}}\n{{\"kind\":\"start\"}}").unwrap();
    drop(file);
    // The apply ends, and is written, after the events it set off.
    store::append(&path, &line(&Entry { kind: Kind::Apply, ..entry(NOW - 4000, "applied") }), NOW).unwrap();
    let page = store::read(&path, &Query { before: None, after: None, limit: 10 }, NOW).unwrap();
    assert_eq!(titles(&page.entries), ["started", "created", "applied"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn entries_older_than_30_days_are_left_out_and_trimmed_away() {
    let dir = temp("old");
    let path = dir.join("c.jsonl");
    store::append(&path, &line(&entry(NOW - 31 * DAY, "old")), NOW).unwrap();
    store::append(&path, &line(&entry(NOW - 29 * DAY, "recent")), NOW).unwrap();
    let page = store::read(&path, &Query { before: None, after: None, limit: 10 }, NOW).unwrap();
    assert_eq!(titles(&page.entries), ["recent"]);
    store::compact(&path, NOW, KEEP_BYTES).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("\"old\""));
    store::compact(&path, NOW + 2 * DAY, KEEP_BYTES).unwrap();
    assert!(!path.exists(), "a file with nothing left in 30 days goes");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_full_file_keeps_its_newest_entries_under_the_cap() {
    let dir = temp("cap");
    let path = dir.join("busy.jsonl");
    let padding = "x".repeat(1000);
    let mut text = String::new();
    let mut n = 0;
    while text.len() as u64 <= CAP_BYTES {
        text.push_str(&String::from_utf8(line(&entry(NOW - DAY + n, &format!("e{n} {padding}")))).unwrap());
        text.push('\n');
        n += 1;
    }
    fs::create_dir_all(&dir).unwrap();
    fs::write(&path, &text).unwrap();
    store::append(&path, &line(&entry(NOW, "newest")), NOW).unwrap();
    let size = fs::metadata(&path).unwrap().len();
    assert!(size <= KEEP_BYTES, "{size} bytes after trimming");
    let page = store::read(&path, &Query { before: None, after: None, limit: 2 }, NOW).unwrap();
    assert_eq!(page.entries[0].title, "newest");
    assert!(page.entries[1].title.starts_with(&format!("e{} ", n - 1)), "the next newest stays");
    assert!(!fs::read_to_string(&path).unwrap().contains("\"e0 "), "the oldest went");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_line_cut_short_is_ended_before_the_next() {
    let dir = temp("mend");
    let path = dir.join("cut.jsonl");
    fs::create_dir_all(&dir).unwrap();
    fs::write(&path, b"{\"at\":1797870000000,\"kind\":\"start\",\"title\":\"Sta").unwrap();
    store::mend(&path).unwrap();
    store::append(&path, &line(&entry(NOW, "whole")), NOW).unwrap();
    let page = store::read(&path, &Query { before: None, after: None, limit: 10 }, NOW).unwrap();
    assert_eq!(titles(&page.entries), ["whole"]);
    store::mend(&dir.join("absent.jsonl")).unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_sweep_drops_what_30_days_left_behind() {
    let dir = temp("sweep");
    let s = Store::new(dir.clone());
    // The sweep reads files' modified times, so this test runs on the real clock.
    let now = now_ms();
    let stale = s.path(EngineKind::Docker, &Subject::Container("gone".into()));
    let mixed = s.path(EngineKind::Docker, &Subject::App("shop".into()));
    store::append(&stale, &line(&entry(now - 40 * DAY, "stale")), now).unwrap();
    store::append(&mixed, &line(&entry(now - 40 * DAY, "old")), now).unwrap();
    store::append(&mixed, &line(&entry(now - DAY, "fresh")), now).unwrap();
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(40 * 24 * 60 * 60);
    fs::File::options().write(true).open(&stale).unwrap().set_modified(long_ago).unwrap();
    s.sweep(now);
    assert!(!stale.exists());
    let text = fs::read_to_string(&mixed).unwrap();
    assert!(text.contains("fresh") && !text.contains("\"old\""));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn turning_recording_on_and_off_marks_periods() {
    let dir = temp("periods");
    let s = Store::new(dir.clone());
    s.mark(true, 100);
    s.mark(true, 200);
    s.mark(false, 300);
    s.mark(false, 400);
    s.mark(true, 500);
    let periods = s.state().periods;
    assert_eq!(periods.len(), 2);
    assert_eq!((periods[0].from, periods[0].to, periods[1].from, periods[1].to), (100, Some(300), 500, None));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn usage_counts_timelines_and_clearing_frees_them() {
    let dir = temp("usage");
    let s = Store::new(dir.clone());
    let app = Subject::App("shop".into());
    store::append(&s.path(EngineKind::Docker, &app), &line(&entry(NOW, "a")), NOW).unwrap();
    store::append(&s.path(EngineKind::Podman, &Subject::Container("web".into())), &line(&entry(NOW, "b")), NOW).unwrap();
    fs::write(s.compose_path(EngineKind::Docker, "shop"), b"{}").unwrap();
    let usage = s.usage();
    assert_eq!(usage.files, 2);
    assert!(usage.bytes > 100);
    assert!(s.clear(EngineKind::Docker, &app).unwrap() > 0);
    assert!(!s.compose_path(EngineKind::Docker, "shop").exists(), "an app's compose copies go with its timeline");
    assert_eq!(s.usage().files, 1);
    s.clear_all().unwrap();
    assert_eq!(s.usage(), store::Usage::default());
    s.clear_all().unwrap();
}

#[test]
fn a_remote_engine_in_use_keeps_timelines_of_its_own() {
    let build_box = (EngineKind::Docker, "build-box".to_string());
    assert_eq!(store::folder(EngineKind::Docker, None), "docker");
    assert_eq!(store::folder(EngineKind::Docker, Some(&build_box)), "remote-build-box");
    assert_eq!(store::folder(EngineKind::Podman, Some(&build_box)), "podman", "this computer's other engines keep theirs");
    let odd = store::folder(EngineKind::Docker, Some(&(EngineKind::Docker, "../Lab".into())));
    assert!(odd.starts_with("remote-~") && !odd.contains(['/', '\\', '.']), "{odd}");

    let dir = temp("remote");
    let s = Store::new(dir.clone());
    let web = Subject::Container("web".into());
    store::append(&s.path_in(&store::folder(EngineKind::Docker, Some(&build_box)), &web), &line(&entry(NOW, "there")), NOW).unwrap();
    store::append(&s.path(EngineKind::Docker, &web), &line(&entry(NOW, "here")), NOW).unwrap();
    let read = |path: PathBuf| store::read(&path, &Query { before: None, after: None, limit: 10 }, NOW).unwrap().entries;
    assert_eq!(titles(&read(s.path(EngineKind::Docker, &web))), ["here"]);
    assert_eq!(titles(&read(dir.join("remote-build-box").join("containers").join("web.jsonl"))), ["there"]);
    assert_eq!(s.usage().files, 2, "what the timeline keeps, and Delete All, include a remote engine's");
    let _ = fs::remove_dir_all(&dir);
}

// ───────────── Engine events ─────────────

const DOCKER_DIE: &str = r#"{"status":"die","id":"4f2c9a1b7e3d5f60718293a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4","from":"shop-api:latest","Type":"container","Action":"die","Actor":{"ID":"4f2c9a1b7e3d5f60718293a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4","Attributes":{"com.docker.compose.project":"shop","com.docker.compose.service":"api","exitCode":"1","image":"shop-api:latest","name":"shop-api-1"}},"scope":"local","time":1797870585,"timeNano":1797870585816243463}"#;
const WSLC_DIE: &str = r#"{"Action":"die","Actor":{"Attributes":{"exitCode":"137","image":"alpine:3.21","name":"quayside-spike-1"},"ID":"5fff471dbb7e"},"Type":"container","from":"alpine:3.21","id":"5fff471dbb7e","scope":"local","status":"die","time":1797870585,"timeNano":1797870585816243463}"#;
const PODMAN_HEALTH: &str = r#"{"ID":"9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b","Image":"docker.io/library/postgres:17-alpine","Name":"shop-db-1","Status":"health_status","HealthStatus":"unhealthy","Time":"2026-12-21T16:29:45.120000000Z","Type":"container","Attributes":{"com.docker.compose.project":"shop","com.docker.compose.service":"db","name":"shop-db-1"}}"#;
const PODMAN_DIED: &str = r#"{"ID":"9b8a7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b","Image":"docker.io/library/postgres:17-alpine","Name":"shop-db-1","Status":"died","ContainerExitCode":3,"Time":"2026-12-21T16:29:50Z","Type":"container"}"#;

fn known(name: &str, app: Option<&str>, service: Option<&str>) -> Known {
    Known { name: name.into(), app: app.map(Into::into), service: service.map(Into::into), image: None }
}

#[test]
fn a_docker_event_becomes_an_entry_with_its_app_exit_code_and_millisecond_time() {
    let event = backend(EngineKind::Docker).parse_event(DOCKER_DIE, 1).unwrap();
    assert_eq!((event.details.project.as_deref(), event.details.service.as_deref(), event.details.exit_code), (Some("shop"), Some("api"), Some(1)));
    let kind = events::kind_of(&event.action).unwrap();
    let e = events::entry(&event, kind, &known("shop-api-1", Some("shop"), Some("api")), 1_797_870_586_000);
    assert_eq!((e.kind, e.title.as_str(), e.outcome), (Kind::Die, "Exited with code 1", Some(Outcome::Failed)));
    assert_eq!(e.at, 1_797_870_585_816, "the engine's own time, to the millisecond");
    assert_eq!(
        (e.app.as_deref(), e.service.as_deref(), e.container.as_deref(), e.container_id.as_deref()),
        (Some("shop"), Some("api"), Some("shop-api-1"), Some("4f2c9a1b7e3d"))
    );
    assert_eq!(e.detail.exit_code, Some(1));
    assert_eq!(e.by, Actor::Engine);
    let skewed = events::entry(&event, kind, &known("shop-api-1", None, None), 1_797_870_585_816 + 10 * 60_000);
    assert_eq!(skewed.at, 1_797_870_585_816 + 10 * 60_000, "a clock ten minutes off gives way to this computer's");
}

#[test]
fn wsl_containers_and_podman_events_read_too() {
    let event = backend(EngineKind::Wslc).parse_event(WSLC_DIE, 3).unwrap();
    assert_eq!((event.details.exit_code, event.details.project.as_deref()), (Some(137), None), "WSL Containers leaves labels out");
    let e = events::entry(&event, Kind::Die, &known("quayside-spike-1", None, None), 1_797_870_586_000);
    assert_eq!((e.title.as_str(), e.outcome), ("Killed (exit code 137)", Some(Outcome::Warn)));

    let health = backend(EngineKind::Podman).parse_event(PODMAN_HEALTH, 1).unwrap();
    assert_eq!(events::kind_of(&health.action), Some(Kind::Health));
    let e = events::entry(&health, Kind::Health, &known("shop-db-1", Some("shop"), Some("db")), 1_797_870_585_200);
    assert_eq!((e.title.as_str(), e.detail.health.as_deref()), ("Became unhealthy", Some("unhealthy")));
    assert_eq!(e.at, 1_797_870_585_120);

    let died = backend(EngineKind::Podman).parse_event(PODMAN_DIED, 1).unwrap();
    assert_eq!(events::kind_of(&died.action), Some(Kind::Die));
    assert_eq!(events::entry(&died, Kind::Die, &known("shop-db-1", None, None), 1_797_870_590_000).title, "Exited with code 3");
}

#[test]
fn the_timeline_keeps_lifecycle_events_and_leaves_noise_out() {
    for (action, kind) in [
        ("create", Kind::Create),
        ("start", Kind::Start),
        ("die", Kind::Die),
        ("died", Kind::Die),
        ("oom", Kind::Oom),
        ("health_status: healthy", Kind::Health),
        ("pause", Kind::Pause),
        ("unpause", Kind::Unpause),
        ("update", Kind::Update),
        ("rename", Kind::Rename),
        ("destroy", Kind::Destroy),
        ("remove", Kind::Destroy),
    ] {
        assert_eq!(events::kind_of(action), Some(kind), "{action}");
    }
    for noise in ["exec_create: sh -c true", "exec_start: sh", "exec_die", "attach", "kill", "stop", "resize", "top", "archive-path", "cleanup", "init"] {
        assert_eq!(events::kind_of(noise), None, "{noise}");
    }
}

#[test]
fn exits_name_what_happened() {
    let die = |code: Option<i64>| {
        let mut event = backend(EngineKind::Docker).parse_event(DOCKER_DIE, 1).unwrap();
        event.details.exit_code = code;
        events::entry(&event, Kind::Die, &known("web", None, None), 1_797_870_586_000)
    };
    assert_eq!((die(Some(0)).title.as_str(), die(Some(0)).outcome), ("Stopped (exit code 0)", Some(Outcome::Ok)));
    assert_eq!(die(Some(143)).title, "Stopped (exit code 143)");
    assert_eq!(die(Some(2)).title, "Exited with code 2");
    assert_eq!((die(None).title.as_str(), die(None).outcome), ("Stopped", None));
}

// ───────────── Who did it ─────────────

/// Intents are process-wide, so each test uses its own engine and names.
fn attribute(engine: EngineKind, kind: Kind, id: &str, name: &str, app: Option<&str>, service: Option<&str>) -> Option<(Actor, String)> {
    attribution::attribute(engine, kind, Instant::now(), id, Some(name), app, service)
}

#[test]
fn an_action_claims_the_events_it_expects_and_no_others() {
    let you = Actor::You;
    let claude = Actor::Agent { name: "Claude Code".into() };
    attribution::push_for_test(EngineKind::Apple, Target::container("aaaaaaaaaaaa1111", Some("solo")), Expect::Stop, you.clone(), "stop-1", None);
    assert_eq!(
        attribute(EngineKind::Apple, Kind::Die, "aaaaaaaaaaaa1111ffff", "solo", None, None),
        Some((you.clone(), "stop-1".into())),
        "by ID, either one shortened"
    );
    assert_eq!(attribute(EngineKind::Apple, Kind::Start, "aaaaaaaaaaaa1111", "solo", None, None), None, "a stop doesn't explain a start");
    assert_eq!(attribute(EngineKind::Apple, Kind::Health, "aaaaaaaaaaaa1111", "solo", None, None), None, "health is always the engine's");
    assert_eq!(attribute(EngineKind::Docker, Kind::Die, "aaaaaaaaaaaa1111", "solo", None, None), None, "another engine's container");

    attribution::push_for_test(EngineKind::Apple, Target::service("store", "api"), Expect::Restart, claude.clone(), "restart-2", None);
    assert_eq!(attribute(EngineKind::Apple, Kind::Start, "bbbbbbbbbbbb", "store-api-1", Some("store"), Some("api")).map(|a| a.0), Some(claude.clone()));
    assert_eq!(attribute(EngineKind::Apple, Kind::Start, "cccccccccccc", "store-web-1", Some("store"), Some("web")), None, "another service of the app");

    attribution::push_for_test(EngineKind::Apple, Target::app("store"), Expect::Create, you.clone(), "apply-3", None);
    assert_eq!(attribute(EngineKind::Apple, Kind::Create, "dddddddddddd", "store-web-1", Some("store"), Some("web")).map(|a| a.1), Some("apply-3".into()));

    let ended = Instant::now() - Duration::from_secs(1);
    attribution::push_for_test(EngineKind::Apple, Target::container("", Some("late")), Expect::Remove, you, "remove-4", Some(ended));
    assert_eq!(attribute(EngineKind::Apple, Kind::Destroy, "eeeeeeeeeeee", "late", None, None), None, "past its grace period");
}

#[test]
fn a_rename_and_a_commit_claim_only_their_own_events() {
    let you = Actor::You;
    attribution::push_for_test(EngineKind::Podman, Target::container("ffffffffffff1111", None), Expect::Rename, you.clone(), "rename-1", None);
    assert_eq!(attribute(EngineKind::Podman, Kind::Rename, "ffffffffffff1111", "web", None, None).map(|a| a.1), Some("rename-1".into()));
    assert_eq!(attribute(EngineKind::Podman, Kind::Die, "ffffffffffff1111", "web", None, None), None, "a rename doesn't stop it");
    attribution::push_for_test(EngineKind::Podman, Target::container("eeeeeeeeeeee2222", None), Expect::Commit, you.clone(), "commit-2", None);
    for kind in [Kind::Pause, Kind::Unpause] {
        assert_eq!(attribute(EngineKind::Podman, kind, "eeeeeeeeeeee2222", "db", None, None).map(|a| a.1), Some("commit-2".into()), "{kind:?}");
    }
    assert_eq!(attribute(EngineKind::Podman, Kind::Die, "eeeeeeeeeeee2222", "db", None, None), None, "a commit doesn't stop it");

    // WSL Containers' events leave a rename out, so Quayside writes the entry its event would have.
    let known = known("web-old", Some("shop"), Some("web"));
    let entry = changes::rename_entry("ffffffffffff1111", Some("web-old"), "web", Some(&known), you.clone(), NOW);
    assert_eq!(
        (entry.kind, entry.title.as_str(), entry.container.as_deref(), entry.app.as_deref(), entry.detail.old_name.as_deref()),
        (Kind::Rename, "Renamed from web-old", Some("web"), Some("shop"), Some("web-old"))
    );
    assert_eq!(changes::rename_entry("ffffffffffff1111", None, "web", None, you, NOW).title, "Renamed");
}

#[test]
fn agents_go_by_their_client_name_and_the_assistant_by_its_own() {
    assert_eq!(Actor::from_client("Claude Code"), Actor::Agent { name: "Claude Code".into() });
    assert_eq!(Actor::from_client(crate::ai::AGENT_CLIENT), Actor::Assistant);
    assert_eq!(Actor::from_client(" \u{7}\u{1b} "), Actor::Agent { name: "An agent".into() });
    assert_eq!(Actor::from_client(&"n".repeat(200)), Actor::Agent { name: "n".repeat(60) });
    assert_eq!(Actor::Agent { name: "Copilot".into() }.by(), "by Copilot");
}

/// The container `devcontainer up --remove-existing-container` made: a new ID and a random name.
const DOCKER_DEV_CREATE: &str = r#"{"status":"create","id":"3841572b9095441e568760ea2a8e4b4da4c11c8c30118eb0a00a293c2075293a","from":"alpine:3.21","Type":"container","Action":"create","Actor":{"ID":"3841572b9095441e568760ea2a8e4b4da4c11c8c30118eb0a00a293c2075293a","Attributes":{"devcontainer.config_file":"c:\\Users\\dev\\src\\hello\\.devcontainer\\devcontainer.json","devcontainer.local_folder":"c:\\Users\\dev\\src\\hello","image":"alpine:3.21","name":"unruffled_galileo"}},"scope":"local","time":1798472244,"timeNano":1798472244512000000}"#;

#[test]
fn a_dev_container_keeps_one_timeline_across_a_rebuild() {
    let event = backend(EngineKind::Docker).parse_event(DOCKER_DEV_CREATE, 1).unwrap();
    let app = crate::devcontainers::timeline_app(r"C:\Users\dev\src\hello", Some(r"C:/Users/dev/src/hello/.devcontainer/devcontainer.json"));
    assert_eq!(event.details.devcontainer.as_deref(), Some(app.as_str()), "the same name however its paths are written");
    assert_eq!(event.details.project, None);
    attribution::push_for_test(EngineKind::Apple, Target::app(&app), Expect::Recreate, Actor::You, "rebuild-1", None);
    assert_eq!(
        attribute(EngineKind::Apple, Kind::Create, "3841572b9095", "unruffled_galileo", event.details.devcontainer.as_deref(), None),
        Some((Actor::You, "rebuild-1".into())),
        "the new container is the rebuild's, though its ID and name are new"
    );
    assert_eq!(attribute(EngineKind::Apple, Kind::Create, "9999aaaa0000", "other", None, None), None, "a container of no dev container isn't");
}

#[tokio::test]
async fn a_scope_carries_the_actor_into_the_code_it_calls() {
    assert!(attribution::scope().is_none());
    let scope = Scope::new(Actor::Watch).kind(Kind::Rebuild).files(vec!["app.py".into()]);
    let seen = by(scope, async { attribution::scope() }).await.unwrap();
    assert_eq!((seen.actor, seen.kind, seen.files), (Actor::Watch, Some(Kind::Rebuild), vec!["app.py".to_string()]));
}

#[test]
fn what_a_list_teaches_fills_in_an_event_without_labels() {
    attribution::learn_for_test(EngineKind::Wslc, "5fff471dbb7e0000", known("shop-web-1", Some("shop"), Some("web")));
    let found = attribution::known(EngineKind::Wslc, "5fff471dbb7e").unwrap();
    assert_eq!(found.app.as_deref(), Some("shop"), "found by the short ID the engine reports");
    attribution::forget(EngineKind::Wslc, "5fff471dbb7e");
    assert!(attribution::known(EngineKind::Wslc, "5fff471dbb7e").is_none());
}

// ───────────── Compose files ─────────────

const COMPOSE: &str =
    "name: shop\nservices:\n  web:\n    image: nginx:1.27-alpine\n    environment:\n      - API_KEY=first-secret-value\n    ports:\n      - \"8080:80\"\n";

#[test]
fn a_compose_change_is_recorded_with_its_diff_and_never_its_secrets() {
    let dir = temp("compose");
    let s = Store::new(dir.clone());
    let file = r"C:\src\shop\compose.yaml";
    assert!(compose::seen_in(&s, EngineKind::Docker, "shop", file, COMPOSE, None, NOW).is_none(), "the first look has nothing to compare with");
    assert!(compose::seen_in(&s, EngineKind::Docker, "shop", file, COMPOSE, None, NOW + 1).is_none(), "nothing changed");

    let edited = COMPOSE.replace("nginx:1.27-alpine", "nginx:1.29-alpine").replace("first-secret-value", "second-secret-value");
    let e = compose::seen_in(&s, EngineKind::Docker, "shop", file, &edited, Some(NOW + 500), NOW + 1000).unwrap();
    assert_eq!((e.kind, e.by.clone(), e.title.as_str(), e.at), (Kind::Compose, Actor::Outside, "compose.yaml changed", NOW + 500));
    let added: Vec<&str> = e.detail.diff.iter().filter(|l| l.kind == crate::ai::fix::DiffKind::Add).map(|l| l.text.as_str()).collect();
    assert_eq!(added, ["    image: nginx:1.29-alpine"]);
    let written = serde_json::to_string(&e).unwrap() + &fs::read_to_string(s.compose_path(EngineKind::Docker, "shop")).unwrap();
    assert!(!written.contains("secret-value"), "secrets stay out of the timeline: {written}");

    let only_secret = edited.replace("second-secret-value", "third-secret-value");
    let e = compose::seen_in(&s, EngineKind::Docker, "shop", file, &only_secret, None, NOW + 2000).unwrap();
    assert!(e.detail.masked && e.detail.diff.is_empty(), "only a masked value changed");
    assert_eq!(e.at, NOW + 2000, "without a modified time, when Quayside noticed");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_apply_diffs_against_the_last_apply_and_quaysides_own_edits_arent_outside_changes() {
    let dir = temp("applied");
    let s = Store::new(dir.clone());
    let file = r"C:\src\shop\compose.yaml";
    let (diff, hash) = compose::applied_in(&s, EngineKind::Docker, "shop", file, COMPOSE, NOW);
    assert!(diff.lines.is_empty() && hash.is_none(), "the first apply has nothing to compare with");
    let scaled = COMPOSE.replace("  web:\n", "  web:\n    deploy:\n      replicas: 2\n");
    let (diff, hash) = compose::applied_in(&s, EngineKind::Docker, "shop", file, &scaled, NOW + 1);
    assert!(diff.lines.iter().any(|l| l.text.contains("replicas: 2")));
    assert!(hash.is_some_and(|h| h.from.is_some() && h.to != h.from.unwrap()));
    let (diff, _) = compose::applied_in(&s, EngineKind::Docker, "shop", file, &scaled, NOW + 2);
    assert!(diff.lines.is_empty(), "applying the same file again changes nothing");

    let fixed = scaled.replace("8080:80", "8081:80");
    compose::edited_in(&s, EngineKind::Docker, "shop", file, &fixed, NOW + 3);
    assert!(compose::seen_in(&s, EngineKind::Docker, "shop", file, &fixed, None, NOW + 4).is_none(), "an edit Quayside made is already on the timeline");
    let snapshots: Snapshots = persist::load_json(&s.compose_path(EngineKind::Docker, "shop")).unwrap();
    assert_eq!(snapshots.applied.unwrap().hash, crate::ai::fix::fingerprint(&scaled));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_long_diff_is_capped() {
    let before: String = (0..400).map(|i| format!("line {i}\n")).collect();
    let after: String = (0..400).map(|i| format!("changed {i}\n")).collect();
    let diff = compose::diffed(Some(&before), Some(&after), true);
    assert_eq!(diff.lines.len(), 120);
    assert_eq!(diff.cut, 680);
    assert!(compose::is_compose(Path::new("docker-compose.override.yml")) && !compose::is_compose(Path::new("Dockerfile")));
}

// ───────────── Quayside's actions ─────────────

fn image(container: &str) -> ImageChange {
    ImageChange {
        app: Some("shop".into()),
        service: Some("web".into()),
        container: Some(container.into()),
        reference: "nginx:1.29-alpine".into(),
        from: "sha256:aaaaaaaaaaaa11".into(),
        to: "sha256:bbbbbbbbbbbb22".into(),
    }
}

#[test]
fn an_apply_says_what_it_did_in_its_title() {
    let mut report = Report::default();
    assert_eq!(changes::summary(Kind::Apply, &report, false, &[]), "Nothing needed changing");
    report.recreated("web", "shop-web-1", "its image changed");
    report.recreated("web", "shop-web-2", "its image changed");
    report.created("worker", "shop-worker-1");
    report.started("db", "shop-db-1");
    report.scaled("api", 1, 3);
    assert_eq!(changes::summary(Kind::Apply, &report, false, &[]), "Recreated web, created worker, started db, scaled api to 3");
    assert_eq!(changes::summary(Kind::Apply, &report, true, &[]), "Apply Changes failed");
    let only = ["web".to_string()];
    assert_eq!(changes::summary(Kind::Rebuild, &report, false, &only), "Rebuilt and recreated web");
    assert_eq!(changes::summary(Kind::Rebuild, &Report::default(), false, &only), "Rebuilt web; the image didn't change");
    assert_eq!(changes::summary(Kind::Rebuild, &report, true, &only), "Couldn't rebuild web");
    let mut many = Report::default();
    for s in ["a", "b", "c", "d", "e"] {
        many.created(s, s);
    }
    assert_eq!(changes::summary(Kind::Apply, &many, false, &[]), "Created a, b, c and 2 more");
}

#[test]
fn an_apply_goes_on_the_app_and_each_recreated_container_says_why() {
    let mut report = Report::default();
    report.recreated("web", "shop-web-1", "its image changed");
    report.image(image("shop-web-1"));
    report.recreated("api", "shop-api-1", "its settings changed");
    report.created("worker", "shop-worker-1");
    let scope = Scope::new(Actor::Agent { name: "Claude Code".into() }).tool("apply_app_changes");
    let facts = ConvergedFacts {
        kind: Kind::Apply,
        app: "shop",
        file: r"C:\src\shop\compose.yaml",
        cause: "c-1",
        started: NOW,
        scope: &scope,
        report: &report,
        diff: compose::Diffed::default(),
        hash: None,
        error: None,
        title: changes::summary(Kind::Apply, &report, false, &[]),
    };
    let out = changes::converged(&facts);
    let subjects: Vec<&Subject> = out.iter().map(|(s, _)| s).collect();
    assert_eq!(subjects, [&Subject::App("shop".into()), &Subject::Container("shop-web-1".into()), &Subject::Container("shop-api-1".into())]);
    let (_, app) = &out[0];
    assert_eq!((app.kind, app.id.as_deref(), app.detail.tool.as_deref()), (Kind::Apply, Some("c-1"), Some("apply_app_changes")));
    assert_eq!(app.detail.file, None, "no diff or hash, so no file to name");
    let (_, web) = &out[1];
    assert_eq!((web.kind, web.title.as_str(), web.detail.images.len()), (Kind::Image, "Recreated with a new image", 1));
    assert_eq!(out[2].1.title, "Recreated because its settings changed");
    assert!(out.iter().all(|(_, e)| e.by == Actor::Agent { name: "Claude Code".into() }));
}

#[test]
fn app_actions_are_recorded_and_pulls_and_builds_are_not() {
    let scope = Scope { cause: Some("c-9".into()), ..Scope::new(Actor::You) };
    let stop = changes::app_entry("shop", AppAction::Stop, false, &scope, NOW, None).unwrap();
    assert_eq!((stop.title.as_str(), stop.id.as_deref(), stop.outcome), ("Stopped the app", Some("c-9"), Some(Outcome::Ok)));
    let failed = EngineError::Command { message: "no such container".into(), detail: None };
    let down = changes::app_entry("shop", AppAction::Down, true, &scope, NOW, Some(&failed)).unwrap();
    assert_eq!(
        (down.title.as_str(), down.outcome, down.detail.error.as_deref()),
        ("Couldn't remove the app", Some(Outcome::Failed), Some("no such container"))
    );
    assert_eq!(changes::app_entry("shop", AppAction::Down, true, &scope, NOW, None).unwrap().title, "Removed the app and its volumes");
    assert!(changes::app_entry("shop", AppAction::Up, false, &scope, NOW, None).is_none(), "the Compose runner records an apply");
    assert_eq!(changes::app_entry("shop", AppAction::Up, false, &scope, NOW, Some(&failed)).unwrap().title, "Apply Changes failed");
    assert!(changes::app_entry("shop", AppAction::Pull, false, &scope, NOW, None).is_none());
    assert!(changes::app_entry("shop", AppAction::Stop, false, &scope, NOW, Some(&EngineError::Cancelled)).is_none());
}

#[test]
fn a_recreate_names_the_settings_it_changed_without_their_secrets() {
    let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| EnvVar { key: (*k).into(), value: (*v).into() }).collect::<Vec<_>>();
    let port = |host: u16| PortSpec { host_ip: Some("127.0.0.1".into()), host_port: Some(host), container_port: 80, protocol: "tcp".into() };
    let previous = RunSpec {
        image: "nginx:1.27".into(),
        env: env(&[("LOG_LEVEL", "info"), ("DEBUG", "1"), ("DB_PASSWORD", "hunter2")]),
        ports: vec![port(8080)],
        command: Some("serve --token=abc123secret --port 80".into()),
        restart: Some("no".into()),
        ..RunSpec::default()
    };
    let next = RunSpec {
        image: "nginx:1.29".into(),
        env: env(&[("LOG_LEVEL", "debug"), ("DB_PASSWORD", "hunter3"), ("FEATURE_FLAGS", "x")]),
        ports: vec![port(8081)],
        command: Some("serve --token=other456secret --port 81".into()),
        restart: Some("unless-stopped".into()),
        memory_bytes: Some(512 << 20),
        ..RunSpec::default()
    };
    let changed = changes::settings_changed(&previous, &next);
    let names: Vec<&str> = changed.iter().map(|c| c.setting.as_str()).collect();
    assert_eq!(names, ["Image", "Ports", "Environment", "Command", "Restart policy", "Memory"]);
    let env_change = changed.iter().find(|c| c.setting == "Environment").unwrap();
    assert_eq!(env_change.to.as_deref(), Some("added FEATURE_FLAGS; removed DEBUG; changed DB_PASSWORD, LOG_LEVEL"));
    let text = serde_json::to_string(&changed).unwrap();
    for secret in ["hunter", "abc123secret", "other456secret"] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
    assert!(changes::settings_changed(&previous, &previous).is_empty());

    let gpus = |g| RunSpec { gpus: g, ..previous.clone() };
    let gpu = changes::settings_changed(&gpus(crate::engine::gpus::Gpus::None), &gpus(crate::engine::gpus::Gpus::Devices(vec!["0".into(), "1".into()])));
    assert_eq!((gpu[0].setting.as_str(), gpu[0].from.as_deref(), gpu[0].to.as_deref()), ("GPUs", None, Some("Devices 0, 1")));
}

#[test]
fn a_line_for_the_assistant_says_when_what_and_who() {
    let mut e = Entry { kind: Kind::Image, by: Actor::Watch, title: "Recreated with a new image".into(), service: Some("web".into()), ..entry(NOW, "") };
    e.detail.images = vec![image("shop-web-1")];
    assert_eq!(store::describe(&e), "2026-12-21 16:30:00 UTC · web: Recreated with a new image, by Watch · nginx:1.29-alpine aaaaaaaaaaaa -> bbbbbbbbbbbb");
    let died = Entry { kind: Kind::Die, title: "Exited with code 1".into(), ..entry(NOW, "") };
    assert_eq!(store::describe(&died), "2026-12-21 16:30:00 UTC · shop-web-1: Exited with code 1", "the engine is the default");
}

// ───────────── Logs around a moment ─────────────

#[test]
fn logs_around_a_moment_keep_the_window_in_time_order() {
    let out = "2026-12-21T16:29:59.000000000Z before\n2026-12-21T16:28:00.000000000Z long before\n2026-12-21T16:30:00.500000000Z \u{1b}[31mafter\u{1b}[0m\n";
    let err = "2026-12-21T16:30:00.100000000Z error line\n";
    let w = commands::window(out, err, NOW, NOW - 60_000, NOW + 60_000);
    let texts: Vec<&str> = w.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["before", "error line", "after"], "outside the window left out, colors stripped, sorted");
    assert!(w.lines[1].stderr);
    assert_eq!(w.cut, 0);

    let many: String = (0..3000).map(|i| format!("2026-12-21T16:29:{:02}.{:03}000000Z line {i}\n", 10 + i / 100, i % 1000)).collect();
    let w = commands::window(&many, "", NOW, NOW - 60_000, NOW + 60_000);
    assert_eq!((w.lines.len(), w.cut), (2000, 1000));
}

// ───────────── Files as Quayside shipped them ─────────────

#[test]
fn a_timeline_file_with_windows_line_endings_reads_the_same() {
    // A Windows checkout with core.autocrlf turns the shipped files' line endings into CRLF.
    let text = fs::read_to_string(persist::fixtures::path("v0.12.0/timeline/apps-shop.jsonl")).unwrap().replace("\r\n", "\n");
    let dir = temp("crlf");
    fs::create_dir_all(&dir).unwrap();
    let (lf, crlf) = (dir.join("lf.jsonl"), dir.join("crlf.jsonl"));
    fs::write(&lf, &text).unwrap();
    fs::write(&crlf, text.replace('\n', "\r\n")).unwrap();
    let query = Query { before: None, after: None, limit: 50 };
    let read = |path: &Path| store::read(path, &query, NOW).unwrap().entries;
    assert_eq!(read(&crlf).len(), 9);
    assert_eq!(read(&crlf), read(&lf));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_shipped_timeline_files_still_read() {
    let dir = persist::fixtures::state_dir(&[
        ("v0.12.0/timeline/apps-shop.jsonl", "docker/apps/shop.jsonl"),
        ("v0.12.0/timeline/containers-shop-web-1.jsonl", "docker/containers/shop-web-1.jsonl"),
    ]);
    let s = Store::new(dir.clone());
    let query = Query { before: None, after: None, limit: 50 };
    let app = store::read(&s.path(EngineKind::Docker, &Subject::App("shop".into())), &query, NOW).unwrap();
    assert_eq!(app.entries.len(), 9, "the line cut short is skipped");
    let kinds: Vec<Kind> = app.entries.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [Kind::Start, Kind::Other, Kind::Edit, Kind::Rebuild, Kind::Action, Kind::Die, Kind::Destroy, Kind::Apply, Kind::Compose]);
    assert_eq!(app.entries[1].by, Actor::Unknown, "a newer Quayside's actor reads as unknown");
    let apply = app.entries.iter().find(|e| e.kind == Kind::Apply).unwrap();
    assert_eq!((apply.detail.kept, apply.detail.images[0].reference.as_str(), apply.detail.diff.len()), (4, "nginx:1.29-alpine", 2));
    assert_eq!(app.entries[4].by, Actor::Agent { name: "Claude Code".into() });

    let web = store::read(&s.path(EngineKind::Docker, &Subject::Container("shop-web-1".into())), &query, NOW).unwrap();
    assert_eq!(web.entries.len(), 9);
    assert!(web.entries.iter().any(|e| e.kind == Kind::Recreate && e.detail.settings.len() == 2));
    persist::fixtures::assert_none_quarantined(&dir);
    let _ = fs::remove_dir_all(&dir);

    let snapshots: Snapshots = persist::fixtures::load("v0.12.0/timeline/shop.compose.json");
    assert!(snapshots.seen.unwrap().text.unwrap().contains("API_KEY=[redacted]"));
    let state: State = persist::fixtures::load("v0.12.0/timeline/state.json");
    assert_eq!((state.periods.len(), state.periods[1].to), (2, None));
}

/// Each engine's real event stream, read the way the timeline reads it.
mod live {
    use std::time::Duration;

    use tokio_util::sync::CancellationToken;

    use super::super::{Kind, Outcome, attribution::Known, events, now_ms};
    use crate::{
        engine::{
            Backend, EnvVar, ObjectType, RunSpec,
            model::{EngineEvent, EngineKind},
        },
        live::{ALPINE, ensure_image},
        streams::{Signal, stream_lines},
    };

    crate::live::on_every_engine!(timeline_reads_engine_events);

    /// A Compose container that exits with code 3 reads as created from its image, started, and
    /// exited with code 3, in its app and service, at about the time it happened. WSL Containers'
    /// events carry no labels, so the test looks the container up, as Quayside does.
    async fn timeline_reads_engine_events(b: Backend) {
        let name = "quayside-live-timeline";
        let _ = b.remove(ObjectType::Container, name, true).await;
        ensure_image(&b, ALPINE).await;
        let token = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<EngineEvent>();
        let (watcher, stop) = (b.clone(), token.clone());
        let watch = tokio::spawn(async move {
            let args = watcher.args_events();
            stream_lines(&watcher.exe, &args, stop, |signal| {
                if let Signal::Line { stderr: false, text } = signal
                    && let Some(event) = watcher.parse_event(&text, 1)
                {
                    let _ = tx.send(event);
                }
            })
            .await
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        let label = |key: &str, value: &str| EnvVar { key: key.into(), value: value.into() };
        let spec = RunSpec {
            name: Some(name.into()),
            image: ALPINE.into(),
            command: Some("sh -c 'sleep 1; exit 3'".into()),
            labels: vec![label("com.docker.compose.project", "quayside-live-timeline"), label("com.docker.compose.service", "job")],
            ..Default::default()
        };
        let started = now_ms();
        b.run_container(&spec).await.unwrap();
        let mut entries = Vec::new();
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(45), async {
            while let Some(event) = rx.recv().await {
                seen.push(format!("{} {:?}", event.action, event.name));
                if event.name.as_deref() != Some(name) {
                    continue;
                }
                let Some(kind) = events::kind_of(&event.action) else { continue };
                let d = &event.details;
                let mut known = Known { name: name.into(), app: d.project.clone(), service: d.service.clone(), image: d.image.clone() };
                // As on_engine_event does: only WSL Containers' events need the container looked up.
                if b.kind == EngineKind::Wslc && known.app.is_none() {
                    known = events::look_up(&b, &event, known).await;
                }
                entries.push(events::entry(&event, kind, &known, now_ms()));
                if kind == Kind::Die {
                    return;
                }
            }
            panic!("the event stream ended: {seen:?}");
        })
        .await
        .unwrap_or_else(|_| panic!("no die event for {name}: {seen:?}"));
        token.cancel();
        let _ = watch.await;
        let _ = b.remove(ObjectType::Container, name, true).await;
        eprintln!("{entries:#?}");

        let of = |kind: Kind| entries.iter().find(|e| e.kind == kind).unwrap_or_else(|| panic!("no {kind:?} entry: {entries:#?}"));
        let died = of(Kind::Die);
        assert_eq!((died.title.as_str(), died.outcome, died.detail.exit_code), ("Exited with code 3", Some(Outcome::Failed), Some(3)));
        assert_eq!((of(Kind::Start).title.as_str(), of(Kind::Start).outcome), ("Started", Some(Outcome::Ok)));
        for e in &entries {
            assert_eq!((e.app.as_deref(), e.service.as_deref(), e.container.as_deref()), (Some("quayside-live-timeline"), Some("job"), Some(name)), "{e:?}");
            assert!(e.at >= started - 5_000 && e.at <= now_ms() + 5_000, "the engine's time, near this computer's: {e:?}");
        }
    }
}
