//! Live checks for Bake, builders and BuildKit's history, generated per engine like the rest of
//! the live suite. What they make is named from the check (`quayside-live-<test>-<engine>`) and
//! removed afterwards, even when a check fails: a guard runs `docker buildx rm` and `docker rm -f -v`
//! as it drops, and a builder an earlier run left under the same name is removed before it's made
//! again. They never change a builder they didn't make, such as Docker Desktop's `desktop-linux`;
//! the one check that changes which builder is current puts the old one back. Engines without
//! Bake, builders or BuildKit's history are checked to say so.

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use tokio_util::sync::CancellationToken;

use super::{run, setup};
use crate::{
    builds::{self, BuildStatus},
    engine::{
        Backend, ObjectType,
        bake::{self, BakeSource, RunOptions},
        build::{BuildSpec, CacheKind, CacheOption, StepStatus},
        builders::{self, NewBuilder, NewDriver},
        buildkit_history,
        error::EngineError,
        model::Support,
    },
    live::{ALPINE, ensure_image, temp_dir},
    netdiag::trace::StepStatus as Check,
};

/// BuildKit v0.35.2, the image Buildx's docker-container driver runs (`buildx-stable-1`), pinned.
const BUILDKIT: &str = "docker.io/moby/buildkit:v0.35.2@sha256:806a47f64ca083ba5729962932a9a5221cce2caf09948e20e671161835091f0c";

/// Runs a docker command where the engine's CLI runs, without waiting on async code, for cleanup.
fn now(b: &Backend, args: &[&str]) {
    let _ = std::process::Command::new(&b.exe).args(&b.prefix).args(args).output();
}

/// Removes a builder and a container this check made, however it ends, and makes `restore` the
/// current builder again.
struct Cleanup {
    backend: Backend,
    builders: Vec<String>,
    containers: Vec<String>,
    images: Vec<String>,
    restore: Option<String>,
}

impl Cleanup {
    fn new(backend: &Backend) -> Self {
        Cleanup { backend: backend.clone(), builders: Vec::new(), containers: Vec::new(), images: Vec::new(), restore: None }
    }

    /// A builder the check is about to make: one an earlier run left under its name is removed now,
    /// and the builder is removed again when the check ends.
    fn builder(&mut self, name: &str) {
        now(&self.backend, &["buildx", "rm", name]);
        builders::forget_builders(&self.backend);
        self.builders.push(name.to_string());
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(previous) = &self.restore {
            now(&self.backend, &["buildx", "use", previous]);
        }
        // Only builders the checks made, whatever was pushed here.
        for name in self.builders.iter().filter(|n| n.starts_with("quayside-live-")) {
            now(&self.backend, &["buildx", "rm", name]);
        }
        for name in &self.containers {
            now(&self.backend, &["rm", "-f", "-v", name]);
        }
        for image in &self.images {
            now(&self.backend, &["rmi", "-f", image]);
        }
    }
}

async fn current_builder(b: &Backend) -> Option<String> {
    b.builders().await.ok()?.into_iter().find(|x| x.current).map(|x| x.name)
}

fn bake_definition(dir: &Path, stamp: &str, api_fails: bool) {
    let name = crate::live::name();
    std::fs::create_dir_all(dir.join("api")).unwrap();
    let api = if api_fails { format!("FROM {ALPINE}\nRUN echo api-{stamp} && exit 3\n") } else { format!("FROM {ALPINE}\nRUN echo api-{stamp} > /api\n") };
    std::fs::write(dir.join("api").join("Dockerfile"), api).unwrap();
    std::fs::write(
        dir.join("docker-bake.hcl"),
        format!(
            r#"variable "TAG" {{ default = "1" }}
group "default" {{ targets = ["api", "web"] }}
target "base" {{ dockerfile-inline = "FROM {ALPINE}\nRUN echo base-{stamp} > /base" }}
target "web" {{
  contexts = {{ base = "target:base" }}
  dockerfile-inline = "FROM base\nRUN echo web-{stamp} > /web"
  tags = ["{name}/bake-web:${{TAG}}"]
}}
target "api" {{
  context = "api"
  tags = ["{name}/bake-api:${{TAG}}"]
}}
"#
        ),
    )
    .unwrap();
}

/// A definition with a group, an inline Dockerfile and a `target:` context reads as Bake resolves
/// it; a run records each target in the build history with its steps and BuildKit's record; a
/// target that fails is the one the run names, and the others keep their own outcome.
async fn bake_runs_each_target(b: Backend) {
    let dir = temp_dir("bake");
    let stamp = std::process::id().to_string();
    bake_definition(&dir, &stamp, false);
    let source = BakeSource { folder: dir.display().to_string(), files: Vec::new() };
    let started = Instant::now();
    let read = run::read(&b, &source).await;
    if let Support::Unsupported { .. } = bake::bake_support(b.kind) {
        assert!(matches!(read, Err(EngineError::Unsupported(_))), "{read:?}");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let def = read.unwrap();
    eprintln!("read the definition in {:?}", started.elapsed());
    assert_eq!(def.targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["api", "base", "web"], "{def:#?}");
    assert_eq!(def.default_targets, ["api", "web"]);
    assert_eq!(def.targets[2].depends_on, ["base"]);
    assert!(def.targets[1].dockerfile_inline.as_deref().is_some_and(|d| d.contains("RUN echo base-")));
    assert!(def.variables.iter().any(|v| v.name == "TAG" && v.value.as_deref() == Some("1")), "{:?}", def.variables);

    let mut cleanup = Cleanup::new(&b);
    let web_image = format!("{}/bake-web:1", crate::live::name());
    cleanup.images = vec![web_image.clone(), format!("{}/bake-api:1", crate::live::name())];
    ensure_image(&b, ALPINE).await;
    let data = dir.join("data");
    let request = run::BakeRequest { source: source.clone(), targets: Vec::new(), options: RunOptions::default() };
    let plan = run::plan(&b, &request).await.unwrap();
    assert_eq!(plan.targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["api", "base", "web"], "base first for web");
    let ids: Vec<String> = (0..plan.targets.len()).map(|i| format!("bake-live-{i}")).collect();
    let mut reports = 0;
    let started = Instant::now();
    let report = run::execute(&b, &data, "bake-run", &plan, &ids, CancellationToken::new(), |_| reports += 1).await.unwrap();
    eprintln!("baked {} targets in {:?} with {reports} progress reports", report.targets.len(), started.elapsed());
    assert!(report.finished && report.targets.iter().all(|t| t.status == BuildStatus::Succeeded), "{report:#?}");
    for (id, name) in ids.iter().zip(["api", "base", "web"]) {
        let record = builds::get(&data, id, |_| false).unwrap();
        assert_eq!(record.status, BuildStatus::Succeeded, "{name}: {record:#?}");
        assert_eq!(record.bake.as_ref().map(|o| o.target.as_str()), Some(name));
        assert!(
            !record.progress.steps.is_empty() && record.progress.steps.iter().all(|s| matches!(s.status, StepStatus::Done | StepStatus::Cached)),
            "{name}: {:#?}",
            record.progress
        );
        assert!(builds::log(&data, id, 0).unwrap().text.contains(&format!("[{name}")), "{name}'s log has its own lines");
    }
    let web = builds::get(&data, &ids[2], |_| false).unwrap();
    assert!(web.image_id.is_some(), "the image web made is on the engine");
    assert!(web.buildkit_ref.as_deref().is_some_and(|r| r.split('/').count() == 3), "{:?}", web.buildkit_ref);
    assert_eq!(crate::live::run(&b, &["run", "--rm", &web_image, "cat", "/base", "/web"]).await.trim(), format!("base-{stamp}\nweb-{stamp}"));
    assert!(builds::dockerfile(&web).unwrap().inline);

    bake_definition(&dir, &stamp, true);
    let plan = run::plan(&b, &request).await.unwrap();
    let again: Vec<String> = (0..plan.targets.len()).map(|i| format!("bake-live-again-{i}")).collect();
    let failed = run::execute(&b, &data, "bake-run-again", &plan, &again, CancellationToken::new(), |_| {}).await;
    assert!(
        matches!(&failed, Err(EngineError::Command { message, .. }) if message.starts_with("api failed: ") && message.contains("exit code 3")),
        "{failed:?}"
    );
    let api = builds::get(&data, &again[0], |_| false).unwrap();
    assert_eq!(api.status, BuildStatus::Failed);
    assert!(api.progress.steps.iter().any(|s| s.status == StepStatus::Failed && s.instruction.contains("exit 3")), "{:#?}", api.progress);
    for id in &again[1..] {
        let other = builds::get(&data, id, |_| false).unwrap();
        assert!(matches!(other.status, BuildStatus::Succeeded | BuildStatus::Cancelled), "web and base aren't blamed: {other:#?}");
    }
    drop(cleanup);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A docker-container builder made the way the Create Builder dialog makes it runs, builds into the
/// engine, saves a build cache to a folder and reads it back, becomes the default and back again,
/// stops, starts and is removed with its cache.
async fn builders_are_made_used_and_removed(b: Backend) {
    let stamp = std::process::id();
    let name = crate::live::name();
    let spec = NewBuilder {
        name: name.clone(),
        driver: NewDriver::DockerContainer { image: Some(BUILDKIT.into()) },
        platforms: vec!["linux/amd64".into()],
        load: true,
        make_default: false,
    };
    if let Support::Unsupported { .. } = builders::manage_support(b.kind) {
        let made = setup::create(&b, &spec, CancellationToken::new(), |_| {}).await;
        assert!(matches!(made, Err(EngineError::Unsupported(_))), "{made:?}");
        return;
    }
    let mut cleanup = Cleanup::new(&b);
    cleanup.builder(&name);
    // Buildx names the builder's BuildKit container and the volume its cache is in after it.
    crate::live::claim(&b, crate::live::Made::Container(format!("buildx_buildkit_{name}0"))).await;
    crate::live::claim(&b, crate::live::Made::Volume(format!("buildx_buildkit_{name}0_state"))).await;
    let previous = current_builder(&b).await;
    let started = Instant::now();
    let report = setup::create(&b, &spec, CancellationToken::new(), |_| {}).await.unwrap();
    eprintln!("made and started {name} in {:?}", started.elapsed());
    assert_eq!(report.verdict.as_ref().map(|v| v.status), Some(Check::Pass), "{report:#?}");
    let made = report.builder.clone().unwrap();
    assert_eq!((made.driver.as_deref(), made.status.as_str()), (Some("docker-container"), "running"));
    assert!(made.platforms.iter().any(|p| p == "linux/amd64"));
    assert!(made.details[0].driver_opts.iter().any(|o| o.key == "default-load" && o.value == "true"));

    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("builder-cache");
    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN echo cached-{stamp} > /c\n")).unwrap();
    let data = dir.join("data");
    let cache = dir.join("cache");
    let tag = format!("{name}/on-builder:1");
    cleanup.images.push(tag.clone());
    let saving = BuildSpec {
        context: dir.display().to_string(),
        tags: vec![tag.clone()],
        builder: Some(name.clone()),
        cache_to: Some(CacheOption { kind: CacheKind::Local, location: cache.display().to_string(), all_stages: true }),
        ..Default::default()
    };
    builds::run(&b, &data, "builder-live-1", &saving, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(cache.join("index.json").is_file(), "the cache is in the folder");
    assert_eq!(crate::live::run(&b, &["run", "--rm", &tag, "cat", "/c"]).await.trim(), format!("cached-{stamp}"), "the image is in the engine");
    let reading = BuildSpec {
        cache_from: vec![CacheOption { kind: CacheKind::Local, location: cache.display().to_string(), all_stages: false }],
        cache_to: None,
        no_cache: false,
        ..saving
    };
    builds::run(&b, &data, "builder-live-2", &reading, CancellationToken::new(), |_| {}).await.unwrap();

    if let Some(previous) = previous {
        cleanup.restore = Some(previous.clone());
        b.run(b.args_use_builder(&name).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
        assert_eq!(current_builder(&b).await.as_deref(), Some(name.as_str()));
        b.run(b.args_use_builder(&previous).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
        assert_eq!(current_builder(&b).await.as_deref(), Some(previous.as_str()), "the old default is back");
    }

    let status = |list: Vec<builders::Builder>| list.into_iter().find(|x| x.name == name).map(|x| x.status);
    b.run(b.args_stop_builder(&name).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
    assert_eq!(status(b.builders().await.unwrap()).as_deref(), Some("stopped"));
    b.run(b.args_start_builder(&name).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
    assert_eq!(status(b.builders().await.unwrap()).as_deref(), Some("running"));
    b.run(b.args_remove_builder(&name).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
    assert_eq!(status(b.builders().await.unwrap()), None);
    drop(cleanup);
    let _ = std::fs::remove_dir_all(&dir);
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A remote builder over TCP reaches a BuildKit daemon published on 127.0.0.1 only, builds into
/// the engine and keeps a BuildKit history of its own; one that nothing answers says so.
async fn remote_buildkit_over_tcp(b: Backend) {
    let stamp = std::process::id();
    if let Support::Unsupported { .. } = builders::manage_support(b.kind) {
        let spec = NewBuilder {
            name: crate::live::named("remote"),
            driver: NewDriver::Remote { endpoint: "tcp://127.0.0.1:1234".into(), tls: None },
            platforms: Vec::new(),
            load: true,
            make_default: false,
        };
        assert!(matches!(setup::create(&b, &spec, CancellationToken::new(), |_| {}).await, Err(EngineError::Unsupported(_))));
        return;
    }
    ensure_image(&b, BUILDKIT).await;
    ensure_image(&b, ALPINE).await;
    let mut cleanup = Cleanup::new(&b);
    let container = crate::live::named("buildkitd");
    now(&b, &["rm", "-f", &container]);
    cleanup.containers.push(container.clone());
    let port = free_port();
    crate::live::run(
        &b,
        &["run", "-d", "--name", &container, "--privileged", "-p", &format!("127.0.0.1:{port}:1234"), BUILDKIT, "--addr", "tcp://0.0.0.0:1234"],
    )
    .await;

    let name = crate::live::named("remote");
    cleanup.builder(&name);
    let spec = NewBuilder {
        name: name.clone(),
        driver: NewDriver::Remote { endpoint: format!("tcp://127.0.0.1:{port}"), tls: None },
        platforms: Vec::new(),
        load: true,
        make_default: false,
    };
    let report = setup::create(&b, &spec, CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!(report.verdict.as_ref().map(|v| v.status), Some(Check::Pass), "{report:#?}");
    assert_eq!(report.builder.as_ref().and_then(|x| x.details.first()).and_then(|n| n.endpoint.as_deref()), Some(format!("tcp://127.0.0.1:{port}").as_str()));

    let dir = temp_dir("remote-build");
    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN echo remote-{stamp} > /r\n")).unwrap();
    let tag = format!("{}/remote:1", crate::live::name());
    cleanup.images.push(tag.clone());
    let spec_build = BuildSpec { context: dir.display().to_string(), tags: vec![tag.clone()], builder: Some(name.clone()), ..Default::default() };
    builds::run(&b, &dir.join("data"), "remote-live-1", &spec_build, CancellationToken::new(), |_| {}).await.unwrap();
    assert_eq!(crate::live::run(&b, &["run", "--rm", &tag, "cat", "/r"]).await.trim(), format!("remote-{stamp}"), "the remote build loaded into the engine");
    if let Ok(out) = b.run(b.args_history_list(Some(&name)).unwrap(), crate::engine::QUERY_TIMEOUT).await {
        assert!(!buildkit_history::parse_list(&out, 10).is_empty(), "the remote BuildKit kept a record: {out}");
    }

    // Nothing listens on this port, so the builder is made but never starts.
    let silent = crate::live::named("silent");
    cleanup.builder(&silent);
    let nowhere = NewBuilder { name: silent.clone(), driver: NewDriver::Remote { endpoint: format!("tcp://127.0.0.1:{}", free_port()), tls: None }, ..spec };
    let report = setup::create(&b, &nowhere, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(report.created, "{report:#?}");
    assert_eq!(report.verdict.as_ref().map(|v| v.status), Some(Check::Fail));
    let start = report.steps.iter().find(|s| s.id == "start").unwrap();
    assert!(start.status == Check::Fail && start.summary.starts_with("Nothing answered at tcp://127.0.0.1:"), "{start:#?}");
    drop(cleanup);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A build Quayside runs shows in BuildKit's history with its context and steps, exports to a
/// `.dockerbuild` file and can be removed from the history.
async fn buildkit_history_records(b: Backend) {
    if let Support::Unsupported { .. } = buildkit_history::history_support(b.kind) {
        assert!(matches!(b.args_history_list(None), Err(EngineError::Unsupported(_))));
        return;
    }
    let help = b.run(b.args_history_help().unwrap(), crate::engine::QUERY_TIMEOUT).await.unwrap();
    let ability = buildkit_history::parse_history_help(&help, false);
    if !ability.list {
        eprintln!("skipped: {}", ability.reason.unwrap_or_default());
        return;
    }
    // An engine whose own BuildKit could stop while its history is read (Docker Engine before
    // 29.4) is refused before any history command runs.
    if let Some(reason) = super::commands::history_refusal(&b, None).await.unwrap() {
        assert!(reason.contains("moby/moby#52257") && reason.contains("Docker Engine 29.4"), "{reason}");
        eprintln!("skipped: {reason}");
        return;
    }
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("history");
    let stamp = std::process::id();
    std::fs::write(dir.join("Dockerfile"), format!("FROM {ALPINE}\nRUN echo history-{stamp} > /h\n")).unwrap();
    let tag = format!("{}/history:1", crate::live::name());
    let mut cleanup = Cleanup::new(&b);
    cleanup.images.push(tag.clone());
    builds::run(
        &b,
        &dir.join("data"),
        "history-live-1",
        &BuildSpec { context: dir.display().to_string(), tags: vec![tag.clone()], ..Default::default() },
        CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap();
    let folder = dir.file_name().unwrap().to_string_lossy().into_owned();
    let list = buildkit_history::parse_list(&b.run(b.args_history_list(None).unwrap(), crate::engine::QUERY_TIMEOUT).await.unwrap(), 200);
    let record = list.iter().find(|r| r.name.as_deref() == Some(folder.as_str())).unwrap_or_else(|| panic!("no record named {folder}: {list:#?}"));
    assert_eq!(record.status, "completed");
    let detail =
        buildkit_history::parse_inspect(&b.run(b.args_history_inspect(None, &record.id).unwrap(), crate::engine::QUERY_TIMEOUT).await.unwrap()).unwrap();
    assert!(detail.total_steps > 0 && detail.context.as_deref().is_some_and(|c| c.contains(&folder)), "{detail:#?}");
    assert!(detail.materials.iter().any(|m| m.uri.contains("alpine")), "{detail:#?}");
    if ability.export {
        let out: PathBuf = dir.join("one.dockerbuild");
        b.run(b.args_history_export(None, std::slice::from_ref(&record.id), &out.display().to_string()).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
        assert!(std::fs::metadata(&out).is_ok_and(|m| m.len() > 0));
    }
    // Import isn't run here: it adds the record to Docker Desktop's Builds view, which the CLI
    // can't take out again.
    if ability.remove {
        b.run(b.args_history_remove(None, &record.id).unwrap(), crate::engine::ACTION_TIMEOUT).await.unwrap();
        let after = buildkit_history::parse_list(&b.run(b.args_history_list(None).unwrap(), crate::engine::QUERY_TIMEOUT).await.unwrap(), 200);
        assert!(!after.iter().any(|r| r.id == record.id));
    }
    let _ = b.remove(ObjectType::Image, &tag, true).await;
    drop(cleanup);
    let _ = std::fs::remove_dir_all(&dir);
}

crate::live::on_every_engine!(bake_runs_each_target, builders_are_made_used_and_removed, remote_buildkit_over_tcp, buildkit_history_records);
