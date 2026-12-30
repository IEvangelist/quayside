use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use super::*;
use crate::engine::model::{ContainerState, ContainerStats, Image};

fn item(id: &str, name: &str, state: ContainerState, status: &str) -> Item {
    Item { id: id.into(), name: name.into(), image: "postgres:17-alpine".into(), state, health: None, app: None, status: status.into() }
}

const NOW: u64 = 1_800_000_000_000;

#[test]
fn durations_read_as_docker_and_podman_write_them() {
    // go-units' HumanDuration, which both CLIs use for their status column.
    let cases = [
        ("Less than a second", Some(0)),
        ("1 second", Some(1)),
        ("45 seconds", Some(45)),
        ("About a minute", Some(60)),
        ("12 minutes", Some(720)),
        ("About an hour", Some(3600)),
        ("3 hours", Some(10_800)),
        ("5 days", Some(432_000)),
        ("2 weeks", Some(1_209_600)),
        ("3 months", Some(7_776_000)),
        ("2 years", Some(63_072_000)),
        ("soon", None),
        ("3 fortnights", None),
        ("3 hours 5 minutes", None),
        ("", None),
    ];
    for (text, secs) in cases {
        assert_eq!(duration_secs(text), secs, "{text}");
    }
}

#[test]
fn a_status_says_what_happened_last_and_when() {
    assert_eq!(from_status("Up 3 hours"), Some((Happened::Started, 10_800, None)));
    assert_eq!(from_status("Up 12 minutes (healthy)"), Some((Happened::Started, 720, None)));
    assert_eq!(from_status("Up About a minute (health: starting)"), Some((Happened::Started, 60, None)));
    assert_eq!(from_status("Exited (137) 5 minutes ago"), Some((Happened::Stopped, 300, Some(137))));
    assert_eq!(from_status("Exited (0) 2 days ago"), Some((Happened::Stopped, 172_800, Some(0))));
    assert_eq!(from_status("exited (1) Less than a second ago"), Some((Happened::Stopped, 0, Some(1))));
    assert_eq!(from_status("Restarting (1) 4 seconds ago"), Some((Happened::Restarting, 4, Some(1))));
    // A paused container's time is when it started, not when it paused.
    assert_eq!(from_status("Up 2 hours (Paused)"), None);
    assert_eq!(from_status("Created"), None);
    assert_eq!(from_status("Removal In Progress"), None);
    assert_eq!(from_status("Exited (137"), None, "a status cut short says nothing");
}

#[test]
fn the_first_glance_reads_the_latest_change_from_status_text() {
    let items = [
        item("a", "shop-web-1", ContainerState::Running, "Up 3 hours"),
        item("b", "shop-db-1", ContainerState::Exited, "Exited (137) 4 minutes ago"),
        item("c", "old-job", ContainerState::Exited, "Exited (0) 2 days ago"),
        item("d", "scratch", ContainerState::Created, "Created"),
    ];
    let created: HashMap<String, i64> = [("d".to_string(), i64::try_from(NOW / 1000).unwrap() - 7200)].into();
    let last = latest_from_status(&items, &created, NOW).unwrap();
    assert_eq!((last.name.as_str(), last.what, last.exit_code, last.about), ("shop-db-1", Happened::Stopped, Some(137), true));
    assert_eq!(last.at_ms, NOW - 240_000);

    // A container created a minute ago is the latest then.
    let created: HashMap<String, i64> = [("d".to_string(), i64::try_from(NOW / 1000).unwrap() - 60)].into();
    let last = latest_from_status(&items, &created, NOW).unwrap();
    assert_eq!((last.name.as_str(), last.what), ("scratch", Happened::Created));
    assert_eq!(latest_from_status(&[], &HashMap::new(), NOW), None);
}

#[test]
fn a_glance_says_what_changed_since_the_last_one_most_telling_first() {
    let before = seen(&[
        item("a", "shop-web-1", ContainerState::Running, "Up 3 hours"),
        item("b", "shop-db-1", ContainerState::Running, "Up 3 hours"),
        item("c", "old-job", ContainerState::Exited, "Exited (0) 2 days ago"),
        item("d", "cache", ContainerState::Running, "Up 3 hours"),
    ]);
    let now = [
        item("a", "shop-web-1", ContainerState::Running, "Up 3 hours"),
        item("b", "shop-db-1", ContainerState::Exited, "Exited (137) 3 seconds ago"),
        item("d", "cache", ContainerState::Exited, "Exited (0) 2 seconds ago"),
        item("e", "new-api", ContainerState::Running, "Up 2 seconds"),
        item("f", "made", ContainerState::Created, "Created"),
    ];
    let changes = diff(&before, &now);
    assert_eq!(
        changes,
        [
            ("shop-db-1".to_string(), Happened::Stopped, Some(137)),
            ("cache".to_string(), Happened::Stopped, Some(0)),
            ("old-job".to_string(), Happened::Removed, None),
            ("new-api".to_string(), Happened::Started, None),
            ("made".to_string(), Happened::Created, None),
        ]
    );
    assert!(diff(&seen(&now), &now).is_empty(), "nothing changed");
}

#[test]
fn changes_since_a_recent_glance_are_dated_now() {
    let first = [item("a", "web", ContainerState::Running, "Up 3 hours"), item("b", "db", ContainerState::Running, "Up 3 hours")];
    let memory = next_memory(None, &first, &HashMap::new(), NOW);
    let read = memory.last.clone().unwrap();
    assert!(read.about, "the first glance reads the status text");
    assert_eq!(read.at_ms, NOW - 10_800_000);

    let later = NOW + 10_000;
    let quiet = next_memory(Some(&memory), &first, &HashMap::new(), later);
    assert_eq!(quiet.last, memory.last, "nothing changed, so the last change stands");

    let second = [item("a", "web", ContainerState::Exited, "Exited (1) 5 seconds ago"), item("b", "db", ContainerState::Exited, "Exited (0) 5 seconds ago")];
    let changed = next_memory(Some(&quiet), &second, &HashMap::new(), later + 10_000);
    let last = changed.last.unwrap();
    assert_eq!(
        (last.name.as_str(), last.what, last.exit_code, last.at_ms, last.about, last.more),
        ("web", Happened::Stopped, Some(1), later + 10_000, false, 1)
    );
}

#[test]
fn a_stale_glance_doesnt_date_what_changed_since() {
    let first = [item("a", "web", ContainerState::Running, "Up 3 hours")];
    let memory = next_memory(None, &first, &HashMap::new(), NOW);
    // An hour later the container is gone: when it went is unknown, so the status text leads again.
    let later = NOW + 3_600_000;
    let second = [item("b", "api", ContainerState::Running, "Up 20 minutes")];
    let next = next_memory(Some(&memory), &second, &HashMap::new(), later);
    let last = next.last.unwrap();
    assert_eq!((last.name.as_str(), last.what, last.at_ms, last.about), ("api", Happened::Started, later - 1_200_000, true));

    // A change known earlier that's later than anything the status text says stays.
    let known = Memory {
        at_ms: NOW,
        seen: seen(&first),
        last: Some(Change { name: "db".into(), what: Happened::Removed, at_ms: NOW, about: false, exit_code: None, more: 0 }),
    };
    let next = next_memory(Some(&known), &[item("c", "old", ContainerState::Exited, "Exited (0) 3 days ago")], &HashMap::new(), NOW + 60_000);
    assert_eq!(next.last.unwrap().name, "db");
}

#[test]
fn usage_adds_up_what_running_containers_use() {
    let stat = |cpu: Option<f64>, memory: u64| ContainerStats { cpu_percent: cpu, memory_used_bytes: memory, ..Default::default() };
    assert_eq!(usage(&[stat(Some(12.5), 100), stat(Some(130.0), 50), stat(None, 25)]), (Some(142.5), 175));
    assert_eq!(usage(&[stat(None, 10)]), (None, 10), "no reading at all says so");
    assert_eq!(usage(&[stat(Some(f64::NAN), 1), stat(Some(-3.0), 1), stat(Some(4.0), u64::MAX)]), (Some(4.0), u64::MAX));
    assert_eq!(usage(&[]), (None, 0));
}

#[test]
fn a_glance_leaves_quaysides_helpers_out() {
    let out = r#"{"Command":"\"docker-entrypoint.s…\"","CreatedAt":"2026-12-28 09:15:02 -0600 CST","ID":"4f1c2a9be0d14e5f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f","Image":"postgres:17-alpine","Labels":"com.docker.compose.project=shop,com.docker.compose.service=db","LocalVolumes":"1","Mounts":"shop_pgdata","Names":"shop-db-1","Networks":"shop_backend","Ports":"5432/tcp","RunningFor":"2 hours ago","Size":"0B","State":"running","Status":"Up 2 hours (healthy)"}
{"Command":"\"sleep 30\"","CreatedAt":"2026-12-28 11:15:02 -0600 CST","ID":"9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b","Image":"busybox:1.37","Labels":"","LocalVolumes":"1","Mounts":"shop_pgdata","Names":"quayside-helper-3f9a","Networks":"bridge","Ports":"","RunningFor":"2 seconds ago","Size":"0B","State":"running","Status":"Up 2 seconds"}"#;
    let list = crate::engine::docker_style_containers(out);
    let shown = items(&list);
    assert_eq!(shown.len(), 1);
    let db = &shown[0];
    assert_eq!((db.name.as_str(), db.image.as_str(), db.app.as_deref(), db.state), ("shop-db-1", "postgres:17-alpine", Some("shop"), ContainerState::Running));
    assert_eq!(from_status(&db.status), Some((Happened::Started, 7200, None)));
}

#[test]
fn images_read_the_same_on_every_engine() {
    let image = |id: &str, repo: Option<&str>, tag: Option<&str>, size: Option<u64>| Image {
        id: id.into(),
        repository: repo.map(Into::into),
        tag: tag.map(Into::into),
        size_bytes: size,
        created_at: None,
        containers: None,
        pin: None,
        held: None,
    };
    let list = tagged(&[
        // Podman spells Docker Hub's images in full.
        image("sha256:aaaaaaaaaaaa1111", Some("docker.io/library/postgres"), Some("17"), Some(278)),
        image("bbbbbbbbbbbb2222", Some("postgres"), Some("17"), Some(278)),
        image("cccccccccccc3333", Some("docker.io/grafana/grafana"), Some("12.3"), None),
        image("dddddddddddd4444", Some("<none>"), Some("<none>"), Some(9)),
        image("eeeeeeeeeeee5555", Some("ghcr.io/acme/api"), None, Some(1)),
    ]);
    let refs: Vec<&str> = list.iter().map(|t| t.reference.as_str()).collect();
    assert_eq!(refs, ["ghcr.io/acme/api", "grafana/grafana:12.3", "postgres:17"]);
    assert_eq!(list[2].id, "aaaaaaaaaaaa", "the first of a name wins, its ID without sha256:");
    assert_eq!(spelled("docker.io/library/redis:8"), "redis:8");
    assert_eq!(spelled("quay.io/podman/hello"), "quay.io/podman/hello");
}

#[test]
fn a_glance_names_exactly_one_engine() {
    assert_eq!(Target::from_args(Some(EngineKind::Docker), None).unwrap(), Target::Here(EngineKind::Docker));
    assert_eq!(Target::from_args(None, Some("3f9a0c1e".into())).unwrap(), Target::Remote("3f9a0c1e".into()));
    for bad in ["", "3f9a0c1", "3f9a0c1e0", "../../x1", "3F9A0C1Z", "-rf00000"] {
        assert!(matches!(Target::from_args(None, Some(bad.into())), Err(EngineError::InvalidInput(_))), "{bad}");
    }
    assert!(matches!(Target::from_args(None, None), Err(EngineError::InvalidInput(_))));
    assert!(matches!(Target::from_args(Some(EngineKind::Podman), Some("3f9a0c1e".into())), Err(EngineError::InvalidInput(_))));
    assert_ne!(Target::Here(EngineKind::Docker).key(), Target::Remote("3f9a0c1e".into()).key(), "Docker Engine here and on build-box are two engines");
}

#[tokio::test]
async fn an_engine_this_computer_doesnt_show_isnt_asked() {
    let here: Vec<EngineKind> = engine::shown_here().collect();
    let Some(elsewhere) = EngineKind::ALL.into_iter().find(|k| !here.contains(k)) else { return };
    let got = glance(None, std::path::Path::new("."), &Target::Here(elsewhere)).await;
    assert!(matches!(got, Err(EngineError::Unsupported(_))), "{got:?}");
}

#[tokio::test]
async fn a_remote_engine_that_isnt_there_is_refused() {
    let got = images(None, std::path::Path::new("."), &Target::Remote("00000000".into())).await;
    assert!(matches!(got, Err(EngineError::InvalidInput(_))), "{got:?}");
}

#[tokio::test]
async fn docker_engine_in_a_stopped_distro_reads_as_stopped() {
    // The engine in use is asked first, since it keeps its distro running; when it doesn't answer,
    // a stopped distro is why, and the glance says so rather than show the engine's error.
    let in_wsl =
        Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: engine::strings(&["-d", "quayside-test-no-such-distro", "--exec", "docker"]) };
    let why = distro_stopped(&in_wsl, true).await.expect("a distro that isn't running");
    assert!(why.contains("quayside-test-no-such-distro") || why.contains("WSL isn't available"), "{why}");
    let got = glance(Some(&in_wsl), std::path::Path::new("."), &Target::Here(EngineKind::Docker)).await.unwrap();
    assert_eq!((got.reach, got.why.as_deref()), (Reach::Stopped, Some(why.as_str())));
    assert!(got.containers.is_empty() && got.cpu_percent.is_none());

    let not_wsl = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
    assert_eq!(distro_stopped(&not_wsl, true).await, None, "only WSL distros are checked");
}

#[test]
fn running_distros_are_read_again_before_a_stopped_one_could_be_started() {
    let at = Instant::now();
    let read = (at, vec!["docker-desktop".to_string(), "ubuntu".to_string()]);
    let after = |secs: u64| at + Duration::from_secs(secs);
    assert_eq!(running_answer(None, "Ubuntu", at), None, "nothing read yet");
    assert_eq!(running_answer(Some(&read), "Debian", after(29)), Some(false), "a stopped distro stands for 30 seconds");
    assert_eq!(running_answer(Some(&read), "Debian", after(30)), None);
    assert_eq!(running_answer(Some(&read), "Ubuntu", after(4)), Some(true), "names match whatever their case");
    // WSL stops an idle distro about 8 seconds after its last process, and `wsl -d` would start it again.
    assert_eq!(running_answer(Some(&read), "Ubuntu", after(5)), None, "a running one is read again before it could have stopped");
}

#[test]
fn the_disk_is_measured_at_most_every_five_minutes() {
    let now = Instant::now();
    let every = Duration::from_secs(300);
    assert!(disk_due(None, false, now, every), "never measured");
    assert!(!disk_due(None, true, now, every), "already measuring");
    assert!(!disk_due(Some(now), false, now + Duration::from_secs(299), every));
    assert!(disk_due(Some(now), false, now + Duration::from_secs(300), every));
}

#[test]
fn a_last_change_reads_as_a_sentence() {
    let change = |what, exit_code, ago_ms: u64, about, more| Change { name: "shop-db-1".into(), what, at_ms: NOW - ago_ms, about, exit_code, more };
    assert_eq!(change_text(&change(Happened::Stopped, Some(137), 240_000, true, 0), NOW), "shop-db-1 stopped with exit code 137, about 4 minutes ago");
    assert_eq!(change_text(&change(Happened::Stopped, Some(0), 5_000, false, 2), NOW), "shop-db-1 stopped, just now (and 2 more changes)");
    assert_eq!(change_text(&change(Happened::Started, None, 3_600_000, false, 1), NOW), "shop-db-1 started, 1 hour ago (and 1 more change)");
    assert_eq!(change_text(&change(Happened::Removed, None, 2 * 86_400_000, true, 0), NOW), "shop-db-1 was removed, about 2 days ago");
}

#[test]
fn a_remote_engine_not_in_use_runs_its_commands_on_the_host() {
    if ssh::client().is_none() {
        return;
    }
    let engine = RemoteEngine {
        id: "3f9a0c1e".into(),
        name: "build-box".into(),
        kind: remote::RemoteKind::Podman,
        host: "build-box".into(),
        user: Some("dev".into()),
        port: Some(2222),
        identity: remote::Identity::Agent,
        socket: None,
        terminal: None,
        added_ms: 0,
        forward_apps: Vec::new(),
        facts: None,
    };
    let backend = by_ssh(&engine, std::path::Path::new(".")).unwrap();
    assert_eq!(backend.kind, EngineKind::Podman);
    assert!(remote::over_ssh(&backend), "commands go through ssh");
    let argv = backend.argv(engine::strings(&["ps", "--all", "--format", "{{json .}}"]));
    let tail = &argv[argv.len() - 7..];
    assert_eq!(tail, ["--", "dev@build-box", "podman", "ps", "--all", "--format", "'{{json .}}'"], "each word quoted for the host's shell");
    assert!(argv.contains(&"BatchMode=yes".to_string()) && argv.contains(&"StrictHostKeyChecking=yes".to_string()), "never asks anything");
    assert!(engine::wsl::distro_of(&backend.prefix).is_none(), "never mistaken for a WSL distro");

    let gone = RemoteEngine { identity: remote::Identity::Key { path: "Z:\\nowhere\\id_ed25519".into() }, ..engine };
    assert!(matches!(by_ssh(&gone, std::path::Path::new(".")), Err(EngineError::InvalidInput(_))));
}
