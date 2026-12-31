//! Live: a dev container built from `samples/devcontainers/hello` with the Dev Container CLI
//! (`npx @devcontainers/cli`, as VS Code builds one), found by its labels, then rebuilt, stopped,
//! started and removed through Quayside, on each engine. It needs Node.js for npx. Its folder is
//! named from the test, and what the CLI makes for the folder is removed afterwards, even when it
//! fails.
//!
//! ```text
//! cargo test --lib -- --ignored devcontainers::live --test-threads=1
//! ```

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use tokio_util::sync::CancellationToken;

use super::{
    actions::{self, Action, Op, Who},
    commands, paths,
    tool::{self, Cli, JobEvent, Reach, Route, StepStatus, Tracker},
};
use crate::{
    appmodel::Phase,
    engine::{ACTION_TIMEOUT, Backend, ObjectType, model::EngineKind, strings},
    live::on_every_engine,
    timeline::{Actor, same_id},
};

/// The CLI the tests run, pinned.
pub(crate) const CLI: &str = "@devcontainers/cli@0.93.0";

on_every_engine!(dev_container_lifecycle);

pub(crate) fn npx() -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let name = if cfg!(windows) { "npx.cmd" } else { "npx" };
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// The sample, in a folder of the test's own: `<name>-<engine>` in the temp folder.
pub(crate) fn sample(name: &str, engine: EngineKind) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{name}-{}", format!("{engine:?}").to_lowercase()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".devcontainer")).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/devcontainers/hello/.devcontainer/devcontainer.json");
    std::fs::copy(source, dir.join(".devcontainer").join("devcontainer.json")).unwrap();
    dir
}

/// How the CLI reaches the engine: its own CLI, or for WSL Containers, Quayside's Docker API on a
/// private pipe with the docker CLI on PATH.
pub(crate) async fn route(b: &Backend) -> Option<Route> {
    #[cfg(windows)]
    if b.kind == EngineKind::Wslc {
        let Some(docker) = crate::engine::cli::find_executable("docker", &[]) else {
            eprintln!("skipped: WSL Containers needs the docker CLI on PATH for this test");
            return None;
        };
        let (_, address) = crate::dockerapi::live::private_endpoint().await?;
        return Some(Route { docker, env: vec![("DOCKER_HOST".into(), crate::dockerapi::docker_host(&address))], via: "Quayside's Docker API".into() });
    }
    tool::route(b, &Reach { api: None, docker_cli: None }).inspect_err(|why| eprintln!("skipped: {why}")).ok()
}

/// Removes every container of the sample's folder, and any image the CLI built for it.
pub(crate) async fn clean(b: &Backend, folder: &str) {
    if let Ok(all) = b.containers().await {
        for c in all.iter().filter(|c| c.devcontainer.as_ref().is_some_and(|d| paths::same(&d.folder, folder))) {
            let _ = b.remove(ObjectType::Container, &c.id, true).await;
        }
    }
    let prefix = format!("vsc-{}-", paths::basename(folder).to_lowercase());
    if let Ok(images) = b.images().await {
        for i in images.iter().filter(|i| i.repository.as_deref().is_some_and(|r| r.starts_with(&prefix))) {
            let _ = b.remove(ObjectType::Image, &i.id, true).await;
        }
    }
}

async fn dev_container_lifecycle(b: Backend) {
    let Some(npx) = npx() else {
        eprintln!("skipped: npx (Node.js) isn't on PATH");
        return;
    };
    let dir = sample(&crate::live::name(), b.kind);
    let folder = paths::label_form(&dir.to_string_lossy());
    clean(&b, &folder).await;
    let Some(route) = route(&b).await else {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    };
    eprintln!("the Dev Container CLI reaches {} with {}", b.kind.display_name(), route.via);
    let cli = Cli { program: npx, prefix: vec!["-y".into(), CLI.into()] };
    // The test's scope goes with the task, so lifecycle can register the containers the CLI makes.
    let live = crate::live::current();
    let result = tokio::spawn(live.scope(lifecycle(b.clone(), cli, route, folder.clone(), dir.join("quayside-data")))).await;
    clean(&b, &folder).await;
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = result {
        if e.is_panic() {
            std::panic::resume_unwind(e.into_panic());
        }
        panic!("{e}");
    }
}

/// The last status each step reported.
fn finished(events: &[JobEvent]) -> Vec<(String, StepStatus)> {
    let mut out: Vec<(String, StepStatus)> = Vec::new();
    for e in events {
        if let JobEvent::Step { id, status, .. } = e {
            out.retain(|(i, _)| i != id);
            out.push((id.clone(), *status));
        }
    }
    out
}

async fn lifecycle(b: Backend, cli: Cli, route: Route, folder: String, data: PathBuf) {
    let token = CancellationToken::new();
    let config = paths::join(&folder, &[".devcontainer", "devcontainer.json"]);
    let key = super::key(&folder, Some(&config));

    // Built by the CLI, as VS Code builds it.
    let started = Instant::now();
    let mut events = Vec::new();
    let mut tracker = Tracker::new(tool::plan(None, false));
    let target = tool::Target { folder: &folder, config: &config, has_container: false };
    let built = tool::run(&b, &cli, &route, tool::up_args(&cli, &route, &target, false), &mut tracker, &token, &mut |e| events.push(e)).await;
    let first = built.unwrap_or_else(|e| panic!("devcontainer up: {e:?}\n{}", tracker.tail())).expect("the CLI names its container");
    crate::live::made(crate::live::Made::Container(first.clone()));
    eprintln!("built in {:.1} s", started.elapsed().as_secs_f64());

    // Found by its labels, with its config read.
    let dev = commands::find(&b, &data, &key).await.expect("listed from its labels");
    assert_eq!(dev.app.status.phase, Phase::Up, "{:?}", dev.app.status);
    assert!(dev.devcontainer.labeled && dev.devcontainer.problem.is_none());
    assert_eq!(dev.devcontainer.config.as_ref().and_then(|c| c.name.as_deref()), Some("Hello (Alpine)"));
    assert!(same_id(dev.containers()[0].0, &first), "{:?}", dev.containers());
    let created = b.run(strings(&["exec", &first, "cat", "/tmp/quayside-created"]), ACTION_TIMEOUT).await.expect("onCreateCommand ran");
    assert_eq!(created.trim(), "created");
    b.run(strings(&["exec", &first, "test", "-f", "/tmp/quayside-post-create"]), ACTION_TIMEOUT).await.expect("postCreateCommand ran");
    let inspect = b.inspect(ObjectType::Container, &first).await.unwrap();
    assert_eq!(commands::shell_for(&inspect).1, dev.devcontainer.workspace_folder, "the terminal starts where VS Code does");

    // Rebuild through Quayside: a new container replaces it, and every step finishes.
    let started = Instant::now();
    let mut events = Vec::new();
    let op = |action| Op { action, key: key.clone(), no_cache: false };
    let who = || Who { actor: Actor::You, tool: None };
    let said = actions::run(&b, &dev, &op(Action::Rebuild), who(), Some((&cli, &route)), None, &token, &mut |e| events.push(e)).await.unwrap();
    eprintln!("rebuilt in {:.1} s: {said}", started.elapsed().as_secs_f64());
    let steps = finished(&events);
    for id in ["remove", "create", "hook:onCreateCommand", "hook:postCreateCommand", "hook:postStartCommand"] {
        assert!(steps.contains(&(id.to_string(), StepStatus::Done)), "{id}: {steps:?}");
    }
    let dev = commands::find(&b, &data, &key).await.expect("still listed");
    let second = dev.containers()[0].0.to_string();
    crate::live::made(crate::live::Made::Container(second.clone()));
    assert!(!same_id(&second, &first), "a new container replaced the old one");
    assert!(b.inspect(ObjectType::Container, &first).await.is_err(), "the old one is gone");
    assert_eq!(dev.app.status.phase, Phase::Up);

    // Stop, then Start.
    actions::run(&b, &dev, &op(Action::Stop), who(), None, None, &token, &mut |_| {}).await.unwrap();
    let dev = commands::find(&b, &data, &key).await.unwrap();
    assert_eq!(dev.app.status.phase, Phase::Stopped);
    actions::run(&b, &dev, &op(Action::Start), who(), None, None, &token, &mut |_| {}).await.unwrap();
    let dev = commands::find(&b, &data, &key).await.unwrap();
    assert_eq!(dev.app.status.phase, Phase::Up);

    // Remove: its container goes, and with its folder never opened in Quayside, so does it.
    actions::run(&b, &dev, &op(Action::Remove), who(), None, None, &token, &mut |_| {}).await.unwrap();
    assert!(commands::find(&b, &data, &key).await.is_err(), "gone from the list");
}
