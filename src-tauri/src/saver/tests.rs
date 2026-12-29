use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::time::Instant;

use super::{
    engines::{self, Plan, Rested, Skip},
    idle::{Change, Idle, InUse, change},
    settings::{MAX_MINUTES, Settings},
    *,
};
use crate::{engine::Backend, locks::LockExt};

const MIN: Duration = Duration::from_secs(60);

#[test]
fn an_idle_engine_is_due_once_its_time_has_passed_since_it_was_last_used() {
    let t0 = Instant::now();
    let mut idle = Idle::new(10 * MIN, t0);
    assert_eq!(idle.deadline(), Some(t0 + 10 * MIN));
    assert!(!idle.due(t0 + 9 * MIN));
    idle.touch(t0 + 5 * MIN);
    assert!(!idle.due(t0 + 10 * MIN), "using it starts the countdown again");
    assert!(idle.due(t0 + 15 * MIN));
    idle.touch(t0 + MIN);
    assert_eq!(idle.deadline(), Some(t0 + 15 * MIN), "a touch from before the last use moves nothing");
    idle.set_after(MIN);
    assert!(idle.due(t0 + 6 * MIN), "a shorter wait applies at once");
}

#[test]
fn running_containers_keep_it_in_use_and_the_last_one_stopping_starts_the_countdown() {
    let t0 = Instant::now();
    let mut idle = Idle::new(10 * MIN, t0);
    let long = "4f6e2a1b9c0d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f";
    idle.seed(["4f6e2a1b9c0d".to_string()], t0);
    assert_eq!(idle.in_use(), Some(InUse::Running(1)));
    assert_eq!(idle.deadline(), None);
    idle.event("aa11bb22cc33dd44", Change::Started, t0 + MIN);
    idle.event(long, Change::Stopped, t0 + 20 * MIN);
    assert_eq!(idle.running(), 1, "an event's long id is the same container as a list's short one");
    assert!(!idle.due(t0 + 40 * MIN));
    idle.event("aa11bb22cc33", Change::Stopped, t0 + 30 * MIN);
    assert_eq!(idle.deadline(), Some(t0 + 40 * MIN), "counted from the moment the last container stopped");
    idle.event("ffffffffffff", Change::Stopped, t0 + 35 * MIN);
    assert_eq!(idle.deadline(), Some(t0 + 40 * MIN), "a container that wasn't running changes nothing");
}

#[test]
fn an_open_request_keeps_it_in_use_until_it_ends() {
    let t0 = Instant::now();
    let mut idle = Idle::new(10 * MIN, t0);
    idle.begin(t0 + MIN);
    idle.begin(t0 + 2 * MIN);
    assert_eq!(idle.in_use(), Some(InUse::Requests(2)));
    idle.end(t0 + 3 * MIN);
    assert!(idle.deadline().is_none());
    idle.end(t0 + 30 * MIN);
    assert_eq!(idle.deadline(), Some(t0 + 40 * MIN));
    idle.end(t0 + 31 * MIN);
    assert_eq!(idle.in_use(), None, "an extra end doesn't go below none");
}

#[test]
fn engine_events_start_and_stop_containers_on_every_engine() {
    for action in ["start", "restart", "unpause"] {
        assert_eq!(change("container", action), Some(Change::Started), "{action}");
    }
    // Docker and WSL Containers say die and destroy; Podman says died and remove.
    for action in ["die", "died", "stop", "destroy", "remove", "oom"] {
        assert_eq!(change("container", action), Some(Change::Stopped), "{action}");
    }
    assert_eq!(change("container", "pause"), None, "a paused container still holds its memory");
    assert_eq!(change("container", "health_status: healthy"), None);
    assert_eq!(change("image", "pull"), None);
    assert_eq!(change("network", "destroy"), None);
}

#[test]
fn settings_default_to_ten_minutes_and_refuse_what_they_cant_use() {
    let settings = Settings::default();
    assert_eq!(settings.minutes(EngineKind::Docker), 10);
    assert!(settings.awake_for_cluster && settings.awake_for_watch);
    let mut odd = Settings::default();
    odd.minutes.insert("docker".into(), 0);
    assert_eq!(odd.minutes(EngineKind::Docker), 10, "a value out of range reads as the default");
    assert!(odd.check().unwrap_err().to_string().contains("between 1 and 1440"));
    odd.minutes.insert("docker".into(), MAX_MINUTES);
    assert!(odd.check().is_ok());
    odd.minutes.insert("warp-drive".into(), 5);
    assert!(odd.check().unwrap_err().to_string().contains("no engine named warp-drive"));
}

#[test]
fn the_shipped_settings_file_still_reads() {
    let settings: Settings = crate::persist::fixtures::load("v0.12.0/resource-saver.json");
    assert_eq!(settings.minutes(EngineKind::Docker), 15);
    assert_eq!(settings.minutes(EngineKind::Podman), 30);
    assert_eq!(settings.minutes(EngineKind::Wslc), 10, "an engine without a value gets the default");
    assert!(settings.awake_for_cluster && !settings.awake_for_watch);
    let newer: Settings = serde_json::from_str(r#"{ "minutes": { "lima": 5 }, "later": true }"#).unwrap();
    assert_eq!(newer.minutes.get("lima"), Some(&5), "a newer Quayside's engines are kept");
    let windows: Settings = crate::persist::fixtures::load("v0.12.0/resource-saver-windows.json");
    assert_eq!(windows.minutes(EngineKind::WindowsContainers), 45);
    assert!(windows.check().is_ok(), "windows is an engine Quayside knows");
}

#[test]
fn each_engine_rests_its_own_way_or_says_why_not() {
    let backend = |kind, prefix: &[&str]| Backend { kind, exe: "x".into(), prefix: prefix.iter().map(|s| s.to_string()).collect() };
    assert_eq!(engines::plan(&backend(EngineKind::Docker, &["-d", "Ubuntu-24.04", "--exec", "docker"])), Plan::Distro { distro: "Ubuntu-24.04".into() });
    assert!(matches!(engines::plan(&backend(EngineKind::Docker, &[])), Plan::Never { .. }), "Docker Desktop or a context looks after its own engine");
    assert!(matches!(engines::plan(&backend(EngineKind::Wslc, &[])), Plan::Release { idle_seconds } if idle_seconds > 0));
    let podman = engines::plan(&backend(EngineKind::Podman, &[]));
    if crate::engine::PODMAN_NATIVE {
        assert!(matches!(podman, Plan::Never { reason } if reason.contains("directly on this computer")));
    } else {
        assert_eq!(podman, Plan::Machine);
    }
    assert_eq!(engines::plan(&backend(EngineKind::Apple, &[])), Plan::Apple);
    let windows =
        engines::plan(&backend(EngineKind::WindowsContainers, &crate::engine::windows::docker_prefix().iter().map(String::as_str).collect::<Vec<_>>()));
    assert_eq!(windows, Plan::Service, "Windows containers rest by stopping their service");
    assert_eq!(windows.budget(), Some(engines::SERVICE_BUDGET));
    assert!(windows.how().contains("without an administrator"), "{}", windows.how());
    assert_eq!(engines::plan_for_kind(EngineKind::WindowsContainers), Plan::Service);
    assert_eq!(engines::plan(&backend(EngineKind::Docker, &["-d", "Ubuntu"])).budget(), Some(engines::DISTRO_BUDGET));
    assert_eq!(Plan::Machine.budget(), Some(engines::MACHINE_BUDGET));
    assert!(Plan::Release { idle_seconds: 30 }.how().contains("after 30 seconds idle"));
}

#[test]
fn a_remote_engine_never_rests() {
    let prefix: Vec<String> = ["--host", "ssh://dev@saver-test-box.lan"].iter().map(|s| s.to_string()).collect();
    let id = "5a7e7e57";
    crate::engine::remote::place(&prefix, crate::engine::remote::RemoteRef { id: id.into(), name: "saver-test-box".into(), host: "saver-test-box.lan".into() });
    let remote = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix };
    let plan = engines::plan(&remote);
    crate::engine::remote::unplace(id);
    assert!(matches!(&plan, Plan::Never { reason } if reason == "saver-test-box runs on saver-test-box.lan, which looks after it"), "{plan:?}");
}

#[test]
fn the_capability_says_why_an_engine_cant_rest() {
    let docker = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
    let cap = capability(Some(&docker), EngineKind::Docker);
    assert_eq!(cap.feature, "engine.rest");
    assert!(matches!(cap.support, crate::engine::model::Support::Unsupported { ref reason } if reason.ends_with('.')));
    let in_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: vec!["-d".into(), "Ubuntu".into(), "--exec".into(), "docker".into()] };
    assert!(matches!(capability(Some(&in_wsl), EngineKind::Docker).support, crate::engine::model::Support::Available));
}

#[test]
fn the_probe_counts_other_sessions_and_memory() {
    assert_eq!(engines::read_probe("1 734003200\n"), Some((0, 734_003_200)), "the probe's own session isn't another program");
    assert_eq!(engines::read_probe("warning: something\n3 1024\n"), Some((2, 1024)));
    assert_eq!(engines::read_probe("0 1024"), None, "no relay at all means WSL names them differently here");
    assert_eq!(engines::read_probe(""), None);
    assert_eq!(engines::read_probe("x y"), None);
    assert!(engines::PROBE.contains("Relay\\(*)"), "WSL names each session's relay Relay(<pid>)");
}

#[test]
fn waking_a_distro_lists_what_runs_in_the_same_call() {
    let web = r#"{"Command":"\"nginx\"","CreatedAt":"2026-12-16 13:53:24 -0600 CST","ID":"5fff471dbb7e","Image":"nginx","Labels":"","Names":"web","Ports":"","State":"running","Status":"Up 1 second"}"#;
    let cache = r#"{"Command":"\"redis\"","CreatedAt":"2026-12-16 13:53:24 -0600 CST","ID":"9a0b537bbd25","Image":"redis","Labels":"","Names":"cache","Ports":"","State":"exited","Status":"Exited (0) 2 minutes ago"}"#;
    assert_eq!(engines::listed(&format!("{web}\n{cache}\nquayside-listed\n")), Some(vec!["5fff471dbb7e".to_string()]));
    assert_eq!(engines::listed("quayside-listed\n"), Some(vec![]), "nothing runs");
    assert_eq!(engines::listed(""), None, "Docker Engine didn't answer yet, so Quayside asks it again");
}

#[test]
fn clients_go_by_the_names_people_know() {
    assert_eq!(program_name(r"C:\Program Files\Docker\Docker\resources\bin\docker.exe").as_deref(), Some("docker"));
    assert_eq!(program_name(r"C:\Users\you\AppData\Local\Programs\Microsoft VS Code\Code.exe").as_deref(), Some("Visual Studio Code"));
    assert_eq!(program_name("/usr/bin/docker-compose").as_deref(), Some("Docker Compose"));
    assert_eq!(program_name("dotnet").as_deref(), Some("dotnet"));
    assert_eq!(program_name(r"C:\Program Files\Quayside\quayside.exe"), None, "Quayside's own bridge says nothing about who's behind it");
    assert_eq!(program_name("evil\u{1b}[31m").as_deref(), Some("evil[31m"));
    assert_eq!(Waker::Client(None).label().as_deref(), Some("a Docker client"));
    assert_eq!(Waker::Quayside.label(), None);
}

#[test]
fn texts_read_naturally() {
    assert_eq!(minutes_text(1), "1 minute");
    assert_eq!(minutes_text(10), "10 minutes");
    assert_eq!(minutes_text(60), "1 hour");
    assert_eq!(minutes_text(120), "2 hours");
    assert_eq!(minutes_text(90), "90 minutes");
    assert_eq!(engines::seconds_text(30), "30 seconds");
    assert_eq!(engines::seconds_text(300), "5 minutes");
    assert_eq!(bytes_text(1_400_000_000), "1.4 GB");
    assert_eq!(bytes_text(300_000_000), "300 MB");
}

#[test]
fn with_the_flag_off_a_request_holds_nothing() {
    assert!(!on());
    assert!(request().is_none());
    assert!(!resting(EngineKind::Docker));
}

// ───────────── The saver, with an engine standing in ─────────────

#[derive(Default)]
struct Fake {
    plan: Option<Plan>,
    running: Mutex<Vec<String>>,
    calls: Mutex<Vec<String>>,
    skip: Mutex<Option<String>>,
    wake_fails: Mutex<Option<String>>,
    wake_takes: Duration,
    kept: Mutex<Option<String>>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        self.calls.lock_safe().clone()
    }

    fn count(&self, what: &str) -> usize {
        self.calls().iter().filter(|c| *c == what).count()
    }
}

#[async_trait::async_trait]
impl Engine for Fake {
    fn kind(&self) -> EngineKind {
        EngineKind::Docker
    }

    fn plan(&self) -> Plan {
        self.plan.clone().unwrap_or(Plan::Distro { distro: "Ubuntu".into() })
    }

    async fn running(&self) -> EngineResult<Vec<String>> {
        self.calls.lock_safe().push("running".into());
        Ok(self.running.lock_safe().clone())
    }

    async fn rest(&self) -> EngineResult<Result<Rested, Skip>> {
        self.calls.lock_safe().push("rest".into());
        Ok(match self.skip.lock_safe().clone() {
            Some(why) => Err(Skip(why)),
            None => Ok(Rested { freed_bytes: Some(1 << 30), machine: None }),
        })
    }

    async fn wake(&self) -> EngineResult<Option<Vec<String>>> {
        self.calls.lock_safe().push("wake".into());
        tokio::time::sleep(self.wake_takes).await;
        match self.wake_fails.lock_safe().clone() {
            Some(why) => Err(EngineError::Command { message: why, detail: None }),
            None => Ok(None),
        }
    }

    fn hold(&self, held: bool) {
        self.calls.lock_safe().push(if held { "hold" } else { "let go" }.into());
    }

    fn kept_awake(&self, _: &Settings) -> Option<String> {
        self.kept.lock_safe().clone()
    }
}

type Views = Arc<Mutex<Vec<View>>>;

fn saver_with(fake: Arc<Fake>, after: Duration) -> (Arc<Saver>, Views) {
    let views: Views = Arc::default();
    let seen = views.clone();
    let saver = Saver::new(Settings::default(), None, Box::new(move |view| seen.lock_safe().push(view)));
    saver.track(fake, 7);
    saver.with(7, |t| t.idle.set_after(after));
    saver.notify.notify_one();
    (saver, views)
}

async fn until(saver: &Saver, phase: Phase) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while saver.phase().map(|(_, p)| p) != Some(phase) {
        assert!(Instant::now() < deadline, "never became {phase:?}; it's {:?}", saver.phase());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn an_idle_engine_rests_then_wakes_for_whoever_needs_it() {
    let fake = Arc::new(Fake::default());
    let (saver, views) = saver_with(fake.clone(), Duration::from_millis(80));
    until(&saver, Phase::Resting).await;
    assert_eq!(fake.calls(), ["running", "running", "let go", "rest"], "it checks once when following and once before resting, and lets go first");
    let view = saver.view();
    assert_eq!(view.last_rest.as_ref().and_then(|r| r.freed_bytes), Some(1 << 30));
    assert_eq!(view.last_rest.as_ref().and_then(|r| r.idle_minutes), Some(0));
    assert!(
        views.lock_safe().iter().any(|v| v.active.as_ref().is_some_and(|a| a.phase == Phase::Stopping)),
        "the window hears it's going to rest before it stops"
    );

    saver.wake(Waker::Client(Some("docker".into()))).await.unwrap();
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    assert_eq!(&fake.calls()[4..], ["wake", "hold", "running"]);
    let view = saver.view();
    let woke = view.last_wake.expect("the wake is noted");
    assert_eq!(woke.by.as_deref(), Some("docker"));
    assert_eq!(woke.budget_ms, Some(5000));
    assert!(views.lock_safe().iter().any(|v| v.active.as_ref().is_some_and(|a| a.phase == Phase::Waking && a.waker.as_deref() == Some("docker"))));
}

#[tokio::test]
async fn callers_waiting_at_once_share_one_wake() {
    let fake = Arc::new(Fake { wake_takes: Duration::from_millis(60), ..Default::default() });
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(30));
    until(&saver, Phase::Resting).await;
    let (a, b, c) = tokio::join!(saver.wake(Waker::Quayside), saver.wake(Waker::CommandLine), saver.wake(Waker::Agent("GitHub Copilot".into())));
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(fake.count("wake"), 1);
}

#[tokio::test]
async fn a_wake_that_fails_says_why_and_the_next_one_tries_again() {
    let fake = Arc::new(Fake::default());
    *fake.wake_fails.lock_safe() = Some("The distro didn't start.".into());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(30));
    until(&saver, Phase::Resting).await;
    let error = saver.wake(Waker::Quayside).await.unwrap_err();
    assert!(error.to_string().contains("isn't ready") && error.detail() == Some("The distro didn't start."), "{error:?}");
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Resting)));
    assert_eq!(saver.view().active.and_then(|a| a.error).as_deref(), Some("The distro didn't start."));
    *fake.wake_fails.lock_safe() = None;
    saver.wake(Waker::Quayside).await.unwrap();
    assert_eq!(fake.count("wake"), 2);
}

#[tokio::test]
async fn a_running_container_keeps_it_awake_until_it_stops() {
    let fake = Arc::new(Fake::default());
    fake.running.lock_safe().push("4f6e2a1b9c0d".into());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(40));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    assert_eq!(saver.view().active.and_then(|a| a.in_use).as_deref(), Some("1 container is running"));
    fake.running.lock_safe().clear();
    let stop = EngineEvent {
        engine: EngineKind::Docker,
        generation: 7,
        object_type: "container".into(),
        action: "die".into(),
        id: "4f6e2a1b9c0d8e7f".into(),
        name: None,
        time: None,
        details: Default::default(),
    };
    let other = EngineEvent { generation: 6, ..stop.clone() };
    saver.event(&other);
    assert_eq!(saver.view().active.and_then(|a| a.in_use).as_deref(), Some("1 container is running"), "an event from an engine followed before doesn't count");
    saver.event(&stop);
    until(&saver, Phase::Resting).await;
}

#[tokio::test]
async fn a_request_keeps_it_awake_until_it_ends() {
    let fake = Arc::new(Fake::default());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(40));
    let busy = saver.request().expect("a request while followed holds it");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    drop(busy);
    until(&saver, Phase::Resting).await;
}

const ONE_DEVICE: &str = "A USB device is attached to WSL, and resting would detach it";

#[tokio::test]
async fn an_attached_usb_device_keeps_it_awake_and_says_so() {
    let fake = Arc::new(Fake::default());
    let (saver, views) = saver_with(fake.clone(), Duration::from_millis(40));
    let held = saver.device().expect("a device attached to WSL holds Docker Engine in a distro");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    assert_eq!(fake.count("rest"), 0);
    let active = saver.view().active.unwrap();
    assert_eq!((active.in_use.as_deref(), active.rests_at_ms), (Some(ONE_DEVICE), None));
    assert!(views.lock_safe().iter().any(|v| v.active.as_ref().is_some_and(|a| a.in_use.as_deref() == Some(ONE_DEVICE))), "the window hears it");

    let refused = saver.rest(7, Some(Waker::Quayside)).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "Docker Engine didn't rest because a USB device is attached to WSL, and resting would detach it. Detach it on the Devices page first."
    );
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));

    let second = saver.device().unwrap();
    assert_eq!(saver.view().active.unwrap().in_use.as_deref(), Some("2 USB devices are attached to WSL, and resting would detach them"));
    drop(second);
    assert_eq!(saver.view().active.unwrap().in_use.as_deref(), Some(ONE_DEVICE));
    drop(held);
    until(&saver, Phase::Resting).await;
}

#[tokio::test]
async fn a_running_container_is_named_before_an_attached_device() {
    let fake = Arc::new(Fake::default());
    fake.running.lock_safe().push("4f6e2a1b9c0d".into());
    let (saver, _) = saver_with(fake.clone(), Duration::from_secs(3600));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let _held = saver.device().unwrap();
    assert_eq!(saver.view().active.and_then(|a| a.in_use).as_deref(), Some("1 container is running"));
}

#[tokio::test]
async fn devices_hold_only_an_engine_whose_rest_would_detach_them() {
    for plan in [Plan::Release { idle_seconds: 30 }, Plan::Never { reason: "Docker Engine runs as a service on this computer".into() }, Plan::Apple] {
        let fake = Arc::new(Fake { plan: Some(plan.clone()), ..Default::default() });
        let (saver, _) = saver_with(fake, Duration::from_secs(3600));
        assert!(saver.device().is_none(), "{plan:?}");
    }
    let machine = Arc::new(Fake { plan: Some(Plan::Machine), ..Default::default() });
    let (saver, _) = saver_with(machine, Duration::from_secs(3600));
    assert!(saver.device().is_some(), "a Podman machine on Windows is a WSL distro too");
}

#[tokio::test]
async fn a_hold_on_an_engine_followed_before_counts_for_nothing() {
    let fake = Arc::new(Fake::default());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(40));
    let old = saver.device().unwrap();
    saver.track(Arc::new(Fake::default()), 8);
    saver.with(8, |t| t.idle.set_after(Duration::from_millis(40)));
    assert_eq!(saver.view().active.and_then(|a| a.in_use), None, "the new engine starts with nothing attached");
    drop(old);
    assert_eq!(saver.with(8, |t| t.idle.devices()), Some(0), "letting go of the old hold leaves the new engine alone");
}

#[tokio::test]
async fn kept_awake_starts_the_countdown_over_and_says_why() {
    let fake = Arc::new(Fake::default());
    *fake.kept.lock_safe() = Some("Watch is following an app.".into());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(30));
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    assert_eq!(saver.view().active.and_then(|a| a.skipped).as_deref(), Some("Watch is following an app."));
    assert_eq!(fake.count("rest"), 0);
    *fake.kept.lock_safe() = None;
    until(&saver, Phase::Resting).await;
}

#[tokio::test]
async fn an_engine_that_has_reason_to_stay_up_stays_awake_and_tries_again_later() {
    let fake = Arc::new(Fake::default());
    *fake.skip.lock_safe() = Some("Quayside left Ubuntu running because another program runs in it, such as a terminal.".into());
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(30));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.count("rest") == 0 {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    until(&saver, Phase::Awake).await;
    assert!(saver.view().active.and_then(|a| a.skipped).is_some_and(|s| s.contains("a terminal")));
    let calls = fake.calls();
    assert!(calls.windows(3).any(|w| w == ["let go", "rest", "hold"]), "it takes the engine up again: {calls:?}");
}

#[tokio::test]
async fn resting_now_is_refused_while_containers_run() {
    let fake = Arc::new(Fake::default());
    let (saver, _) = saver_with(fake.clone(), Duration::from_secs(3600));
    fake.running.lock_safe().extend(["a".to_string(), "b".to_string()]);
    let error = saver.rest(7, Some(Waker::Quayside)).await.unwrap_err();
    assert_eq!(error.to_string(), "Docker Engine didn't rest because 2 containers are running.");
    assert_eq!(saver.phase(), Some((EngineKind::Docker, Phase::Awake)));
    fake.running.lock_safe().clear();
    assert_eq!(saver.rest(7, Some(Waker::Agent("GitHub Copilot".into()))).await.unwrap(), None);
    let rest = saver.view().last_rest.unwrap();
    assert_eq!((rest.by.as_deref(), rest.idle_minutes), (Some("GitHub Copilot"), None));
    assert!(saver.rest(7, Some(Waker::Quayside)).await.unwrap_err().to_string().contains("already resting"));
    assert!(matches!(saver.rest(6, Some(Waker::Quayside)).await, Err(EngineError::EngineChanged)), "an engine no longer followed");
}

#[tokio::test]
async fn an_engine_that_cant_rest_is_followed_but_never_rested() {
    let fake = Arc::new(Fake { plan: Some(Plan::Never { reason: "Docker Engine runs as a service on this computer".into() }), ..Default::default() });
    let (saver, _) = saver_with(fake.clone(), Duration::from_millis(10));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(fake.calls().is_empty(), "nothing asks an engine that can't rest anything: {:?}", fake.calls());
    let view = saver.view();
    assert_eq!(view.active.and_then(|a| a.rests_at_ms), None);
    assert!(saver.rest(7, Some(Waker::Quayside)).await.unwrap_err().to_string().contains("runs as a service"));
}

#[tokio::test]
async fn following_another_engine_ends_the_last_ones_timer() {
    let first = Arc::new(Fake::default());
    let (saver, _) = saver_with(first.clone(), Duration::from_secs(3600));
    let second = Arc::new(Fake::default());
    saver.track(second.clone(), 8);
    saver.with(8, |t| t.idle.set_after(Duration::from_millis(20)));
    saver.notify.notify_one();
    until(&saver, Phase::Resting).await;
    assert_eq!(first.count("rest"), 0);
    assert_eq!(second.count("rest"), 1);
    saver.untrack();
    assert_eq!(saver.phase(), None);
    saver.wake(Waker::Quayside).await.unwrap();
    assert_eq!(second.count("wake"), 0, "nothing followed, nothing to wake");
}
