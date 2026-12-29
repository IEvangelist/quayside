//! Live: Resource saver on real engines, through Quayside's Docker API endpoint. Ignored by default.
//!
//! ```text
//! cargo test --lib -- --ignored saver::live --test-threads=1
//! ```
//!
//! None of these stops an engine it didn't start. `rests_and_wakes_through_the_docker_api` runs on
//! each engine here: an engine that can't rest (Docker Desktop, and Docker Engine and Podman on
//! Linux, as CI's live runners have) must stay awake and keep answering; WSL Containers rests the
//! only way Quayside rests it, by letting go of it, then `docker ps` through the endpoint wakes it.
//! Docker Engine in a WSL distro and a Podman machine you use are skipped with a note. Windows
//! containers rest by stopping Quayside's own service: `windows_service_rests_and_wakes` does that
//! where they're set up (`engine::windows::live`). The tests after it stop an engine of their own:
//!
//! - `own_podman_machine_rests_and_wakes`, with `QUAYSIDE_LIVE_OWN_MACHINE=1`, creates the
//!   Podman machine `quayside-rest-<pid>`, which Podman runs beside the one you use (the WSL
//!   provider runs several at once), rests and wakes it, and removes it, also when it fails.
//! - `own_distro_rests_and_wakes`, with `QUAYSIDE_LIVE_REST_DISTRO=<name>`, stops and starts
//!   that WSL distro, which must have Docker Engine and must be one nothing else uses. A program
//!   it leaves running in the distro first has to keep the distro up. `docs/compatibility.md`
//!   says how to make a throwaway distro for it.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::{
    Engine, Phase, Saver, Settings, Waker,
    engines::{self, Plan, Rested, Skip},
};
use crate::{
    dockerapi::{Target, docker_host, proxy, upstream::Pool},
    engine::{Backend, cli, error::EngineResult, model::EngineKind},
    live::on_every_engine,
    locks::LockExt,
    mcp::pipe,
};

/// An engine for the saver, without an app around it: no event stream to let go of, only the
/// endpoint's ready connections.
struct Bare {
    backend: Backend,
    plan: Plan,
    pool: Option<Arc<Pool>>,
    rested: Mutex<Option<String>>,
}

#[async_trait::async_trait]
impl Engine for Bare {
    fn kind(&self) -> EngineKind {
        self.backend.kind
    }

    fn plan(&self) -> Plan {
        self.plan.clone()
    }

    async fn running(&self) -> EngineResult<Vec<String>> {
        engines::running(&self.backend).await
    }

    async fn rest(&self) -> EngineResult<Result<Rested, Skip>> {
        let result = engines::rest(&self.backend, &self.plan).await?;
        if let Ok(rested) = &result {
            *self.rested.lock_safe() = rested.machine.clone();
        }
        Ok(result)
    }

    async fn wake(&self) -> EngineResult<Option<Vec<String>>> {
        let machine = self.rested.lock_safe().clone();
        engines::wake(None, &self.backend, &self.plan, machine.as_deref()).await
    }

    fn hold(&self, held: bool) {
        if let Some(pool) = &self.pool {
            pool.rest(!held);
        }
    }

    fn kept_awake(&self, _: &Settings) -> Option<String> {
        None
    }
}

/// A saver following `backend`, without an endpoint: nothing of Quayside's holds the engine up.
fn saver_for(backend: &Backend, pool: Option<Arc<Pool>>) -> Arc<Saver> {
    let saver = Saver::new(Settings::default(), None, Box::new(|_| {}));
    let plan = engines::plan(backend);
    saver.track(Arc::new(Bare { backend: backend.clone(), plan, pool, rested: Mutex::new(None) }), 1);
    saver
}

/// Quayside's endpoint for `backend` on a private pipe, serving clients as the app does, and the
/// saver it wakes, put in place of the app's.
async fn endpoint(backend: &Backend) -> (Arc<Saver>, String) {
    let (target, pool) = Target::new(backend.clone(), 1).await.expect("the endpoint reaches the engine");
    let saver = saver_for(backend, pool.clone());
    super::install(Some(saver.clone()));
    let address = pipe::test_address(&format!("saver-{}", std::process::id()));
    let mut listener = pipe::Listener::bind_messages(&address).await.expect("the test endpoint listens");
    tokio::spawn(async move {
        let _pool = pool;
        while let Ok(accepted) = listener.accept().await {
            if let Some(stream) = accepted {
                tokio::spawn(proxy::serve_client(stream, Ok::<Arc<Target>, String>(target.clone())));
            }
        }
    });
    (saver, address)
}

/// A docker CLI: the one on the PATH, or on Windows the pinned one the Docker API's live tests download.
async fn docker_cli() -> PathBuf {
    match cli::find_executable("docker", &[]) {
        Some(docker) => docker,
        #[cfg(windows)]
        None => crate::dockerapi::live::tools().await.0,
        #[cfg(not(windows))]
        None => panic!("These tests run docker against Quayside's endpoint, and there's no docker on the PATH."),
    }
}

/// `docker ps` through the endpoint at `address`, as a client in a terminal would.
async fn docker_ps(address: &str) -> String {
    let config = std::env::temp_dir().join(format!("quayside-saver-live-{}", std::process::id()));
    std::fs::create_dir_all(&config).unwrap();
    let mut cmd = cli::command(&docker_cli().await, &["ps".to_string(), "--all".to_string()]);
    cmd.env("DOCKER_HOST", docker_host(address)).env("DOCKER_CONFIG", &config).env_remove("DOCKER_CONTEXT");
    let out = tokio::time::timeout(Duration::from_secs(90), cmd.output()).await.expect("docker ps timed out").expect("docker ran");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "docker ps through the endpoint failed:\n{text}");
    text
}

on_every_engine!(rests_and_wakes_through_the_docker_api);

async fn rests_and_wakes_through_the_docker_api(b: Backend) {
    let plan = engines::plan(&b);
    eprintln!("{}: {}", b.kind.display_name(), plan.how());
    if cfg!(target_os = "linux") {
        assert!(!plan.rests(), "native engines on Linux don't rest: {plan:?}");
    }
    match &plan {
        Plan::Never { .. } => stays_awake(&b).await,
        Plan::Release { .. } => {
            rest_then_wake(&b, 1).await;
        }
        Plan::Distro { distro } => eprintln!("skipped: resting would stop {distro}, which this test didn't start. See own_distro_rests_and_wakes."),
        Plan::Machine | Plan::Apple | Plan::Service => eprintln!("skipped: resting would stop the engine you use. See own_podman_machine_rests_and_wakes."),
    }
}

/// An engine that can't rest is followed but never stopped, and keeps answering.
async fn stays_awake(b: &Backend) {
    let (saver, address) = endpoint(b).await;
    saver.with(1, |t| t.idle.set_after(Duration::from_millis(100)));
    saver.notify.notify_one();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(saver.phase(), Some((b.kind, Phase::Awake)));
    let refused = saver.rest(1, Some(Waker::Quayside)).await.unwrap_err();
    assert!(refused.to_string().ends_with('.'), "{refused}");
    docker_ps(&address).await;
    super::install(None);
}

/// Rests the engine, then wakes it with `docker ps` through the endpoint, `cycles` times on one
/// endpoint, and times each wake. The median holds the budget: one wake on a busy computer can
/// take longer.
async fn rest_then_wake(b: &Backend, cycles: usize) -> Vec<u64> {
    let (saver, address) = endpoint(b).await;
    let running = engines::running(b).await.unwrap();
    if !running.is_empty() {
        eprintln!("skipped: {} containers run on {}, so it won't rest", running.len(), b.kind.display_name());
        super::install(None);
        return Vec::new();
    }
    let mut took = Vec::new();
    for _ in 0..cycles {
        assert_eq!(saver.rest(1, Some(Waker::Quayside)).await.unwrap(), None, "it rests");
        assert_eq!(saver.phase(), Some((b.kind, Phase::Resting)));
        let freed = saver.view().last_rest.and_then(|r| r.freed_bytes);
        eprintln!("{} rested{}", b.kind.display_name(), freed.map(|f| format!(", freeing {}", super::bytes_text(f))).unwrap_or_default());
        if let Plan::Distro { distro } = engines::plan(b) {
            stopped(&b.exe, &distro).await;
        }
        let listed = docker_ps(&address).await;
        assert!(listed.contains("CONTAINER ID"), "{listed}");
        assert_eq!(saver.phase(), Some((b.kind, Phase::Awake)), "docker ps woke it");
        let woke = saver.view().last_wake.expect("the wake is noted");
        assert_eq!(woke.by.as_deref(), Some("docker"), "the toast names the client");
        eprintln!("{} woke in {} ms for {}", b.kind.display_name(), woke.took_ms, woke.by.unwrap_or_default());
        took.push(woke.took_ms);
    }
    if let Some(budget) = engines::plan(b).budget().map(|d| d.as_millis() as u64) {
        let mut sorted = took.clone();
        sorted.sort_unstable();
        let median = sorted[sorted.len() / 2];
        assert!(median < budget, "waking took {took:?} ms; the median, {median} ms, is over the {budget} ms budget");
    }
    super::install(None);
    took
}

/// Waits until WSL reports `distro` stopped, so the wake after it starts the distro from cold, as
/// one minutes later would, rather than while WSL is still taking it down.
async fn stopped(wsl: &std::path::Path, distro: &str) {
    let args = ["--list", "--running", "--quiet"].map(str::to_string);
    for _ in 0..40 {
        let out = cli::capture(wsl, &args, Duration::from_secs(15)).await.expect("wsl lists distros");
        if !crate::engine::docker::parse_wsl_names(&out.stdout).iter().any(|d| d.eq_ignore_ascii_case(distro)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{distro} didn't stop");
}

/// Removes the test's machine when the test ends, however it ends.
struct OwnMachine {
    podman: PathBuf,
    name: String,
}

impl Drop for OwnMachine {
    fn drop(&mut self) {
        let mut rm = std::process::Command::new(&self.podman);
        rm.args(["machine", "rm", "--force", &self.name]);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut rm, 0x0800_0000);
        let _ = rm.output();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs Windows containers set up by Quayside"]
async fn windows_service_rests_and_wakes() {
    let Some(b) = crate::engine::windows::live::engine().await else { return };
    assert_eq!(engines::plan(&b), Plan::Service);
    let took = rest_then_wake(&b, 3).await;
    assert_eq!(took.len(), 3, "the service stopped and docker ps through Quayside's endpoint started it, three times");
    assert_eq!(crate::engine::windows::pipe().await, crate::engine::windows::Pipe::Open, "it's awake after");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: creates a Podman machine of its own; set QUAYSIDE_LIVE_OWN_MACHINE=1"]
async fn own_podman_machine_rests_and_wakes() {
    if std::env::var_os("QUAYSIDE_LIVE_OWN_MACHINE").is_none() {
        eprintln!("skipped: set QUAYSIDE_LIVE_OWN_MACHINE=1 to let this test create and remove a Podman machine");
        return;
    }
    if crate::engine::PODMAN_NATIVE {
        eprintln!("skipped: Podman runs without a machine here");
        return;
    }
    let Some(podman) = cli::find_executable("podman", &[r"C:\Program Files\RedHat\Podman\podman.exe", "/opt/podman/bin/podman", "/opt/homebrew/bin/podman"])
    else {
        eprintln!("skipped: Podman isn't installed");
        return;
    };
    let name = format!("quayside-rest-{}", std::process::id());
    let machine = OwnMachine { podman: podman.clone(), name: name.clone() };
    let run = |args: Vec<&str>| {
        let podman = podman.clone();
        let args: Vec<String> = args.into_iter().map(str::to_string).collect();
        async move { cli::run(&podman, &args, Duration::from_secs(1200)).await }
    };
    run(vec!["machine", "init", "--rootful", &name]).await.expect("podman machine init");
    if let Err(e) = run(vec!["machine", "start", &name]).await {
        eprintln!("skipped: Podman can't run a second machine beside yours here: {e}");
        return;
    }
    let backend = Backend { kind: EngineKind::Podman, exe: podman.clone(), prefix: vec!["--connection".into(), format!("{name}-root")] };
    assert_eq!(engines::connection_of(&backend.prefix), Some(format!("{name}-root").as_str()));
    let took = rest_then_wake(&backend, 3).await;
    assert_eq!(took.len(), 3, "the machine rested and woke");
    drop(machine);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: stops and starts a WSL distro; set QUAYSIDE_LIVE_REST_DISTRO=<a distro with Docker Engine nothing else uses>"]
async fn own_distro_rests_and_wakes() {
    let Some(distro) = std::env::var("QUAYSIDE_LIVE_REST_DISTRO").ok().filter(|d| !d.trim().is_empty()) else {
        eprintln!("skipped: set QUAYSIDE_LIVE_REST_DISTRO to a WSL distro with Docker Engine that this test may stop");
        return;
    };
    assert!(crate::distros::wsl::valid_name(&distro), "{distro} isn't a distro's name");
    let Some(wsl) = cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"]) else {
        eprintln!("skipped: WSL isn't here");
        return;
    };
    let backend = Backend { kind: EngineKind::Docker, exe: wsl.clone(), prefix: vec!["-d".into(), distro.clone(), "--exec".into(), "docker".into()] };
    engines::wake(None, &backend, &Plan::Distro { distro: distro.clone() }, None).await.expect("the distro and Docker Engine start");
    let run = |script: &'static str| {
        let (wsl, distro) = (wsl.clone(), distro.clone());
        async move {
            cli::capture(&wsl, &["-d", &distro, "-u", "root", "--exec", "sh", "-c", script].map(str::to_string), Duration::from_secs(30))
                .await
                .expect("wsl ran")
        }
    };
    // A program left running from a terminal that closed keeps the distro up, as a terminal does.
    run("setsid sleep 600 </dev/null >/dev/null 2>&1 & sleep 1").await;
    let kept = saver_for(&backend, None).rest(1, Some(Waker::Quayside)).await.unwrap();
    assert!(kept.as_deref().is_some_and(|k| k.contains("another program runs in it")), "{kept:?}");
    run("pkill -f 'sleep 600'").await;
    let took = rest_then_wake(&backend, 3).await;
    assert_eq!(took.len(), 3, "the distro rested and woke");
}
