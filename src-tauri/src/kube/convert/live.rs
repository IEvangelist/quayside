//! Compose to Kubernetes, live: the shop sample (`samples/compose/shop`) converted, its images built
//! and copied in, deployed to a throwaway k3d cluster through the same plan and deploy the window
//! uses, and checked running. The cluster is the test's own, with its own kubeconfig, and is
//! removed when the test ends, passed or failed:
//!
//! ```text
//! cargo test --lib -- --ignored kube::convert::live --test-threads=1
//! ```

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{Choices, commands, plan};
use crate::{
    engine::{Backend, QUERY_TIMEOUT, model::EngineKind},
    kube::{
        args,
        cluster::{self, ClusterKind, Engines, SetupEvent, SetupRequest, Steps},
        helm::Change,
        k3d,
    },
};

struct Active(Backend);

impl Engines for Active {
    fn active(&self) -> Option<EngineKind> {
        Some(self.0.kind)
    }

    fn backend(&self, kind: EngineKind) -> Option<Backend> {
        (kind == self.0.kind).then(|| self.0.clone())
    }
}

/// Deletes the throwaway cluster, its volumes and the images the test built, however the test
/// ends, and puts `KUBECONFIG` back.
struct Cleanup {
    runner: Option<k3d::Runner>,
    engine: Backend,
    name: String,
    images: Vec<String>,
    kubeconfig: Option<std::ffi::OsString>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(runner) = &self.runner {
            let mut k3d = std::process::Command::new(&runner.exe);
            k3d.args(&runner.prefix).args(["cluster", "delete", &self.name]).envs(runner.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
            let _ = k3d.output();
        }
        for role in ["server-0", "agent-0", "agent-1"] {
            for what in ["data", "node"] {
                let mut rm = std::process::Command::new(&self.engine.exe);
                rm.args(&self.engine.prefix).args(["volume", "rm", "-f", &format!("k3d-{}-{role}-{what}", self.name)]);
                let _ = rm.output();
            }
        }
        for image in &self.images {
            let mut rm = std::process::Command::new(&self.engine.exe);
            rm.args(&self.engine.prefix).args(["rmi", "-f", image]);
            let _ = rm.output();
        }
        k3d::use_name(None);
        // SAFETY: the test is ending, and the live suite runs one test at a time.
        match self.kubeconfig.take() {
            Some(previous) => unsafe { std::env::set_var("KUBECONFIG", previous) },
            None => unsafe { std::env::remove_var("KUBECONFIG") },
        }
    }
}

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/compose/shop/compose.yaml")
}

async fn wait<F, Fut>(what: &str, limit: Duration, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let started = Instant::now();
    while !check().await {
        assert!(started.elapsed() < limit, "timed out after {limit:?} waiting for {what}");
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// Runs on a thread of its own with a larger stack, as the cluster's live test does.
async fn compose_shop_deploys_to_k3d(b: Backend) {
    let run = std::thread::Builder::new()
        .name("convert-live".into())
        .stack_size(16 << 20)
        .spawn(move || tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap().block_on(end_to_end(b)))
        .unwrap();
    if let Err(panic) = tokio::task::spawn_blocking(move || run.join()).await.unwrap() {
        std::panic::resume_unwind(panic);
    }
}

async fn end_to_end(b: Backend) {
    if let crate::engine::model::Support::Unsupported { reason } = k3d::support(b.kind) {
        eprintln!("skipped: {reason}");
        return;
    }
    let data = crate::live::temp_dir(&format!("convert-{}", b.kind.display_name().replace(' ', "")));
    let name = format!("quayside-convert-{}", std::process::id() % 100_000);
    k3d::use_name(Some(&name));
    let previous = std::env::var_os("KUBECONFIG");
    // SAFETY: set before this test starts anything that reads the environment.
    unsafe { std::env::set_var("KUBECONFIG", data.join("kubeconfig")) };
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    // Images the test builds and tags, and only those: one this engine had before stays.
    let mut made = Vec::new();
    for image in ["shop-api:latest", "shop-worker:latest", "docker.io/library/shop-api:latest", "docker.io/library/shop-worker:latest"] {
        if b.inspect(crate::engine::ObjectType::Image, image).await.is_err() {
            made.push(image.to_string());
        }
    }
    let mut cleanup = Cleanup { runner: None, engine: b.clone(), name: name.clone(), images: made, kubeconfig: previous };
    if crate::kube::locate().is_none() {
        cluster::install_kubectl(&data, &token, &mut log).await.unwrap();
        crate::kube::set_tools_dir(crate::dockertools::bin_dir(&data));
    }
    let engines = Active(b.clone());

    // A cluster of one server, without metrics-server, kept out of your kubeconfig.
    let request = SetupRequest {
        kind: ClusterKind::K3d,
        version: crate::kube::versions::default_version().to_string(),
        metrics: false,
        add_context: false,
        location: None,
        agents: 0,
        ports: Vec::new(),
    };
    let started = Instant::now();
    cleanup.runner = Some(k3d::runner(&b, &data, &token, &mut log).await.unwrap());
    {
        let mut send = |e: SetupEvent| eprintln!("  {e:?}");
        let mut steps = Steps::new(&mut send);
        cluster::setup_throwaway(&data, &b, &request, &token, &mut steps).await.unwrap();
    }
    eprintln!("cluster set up in {:.0?}", started.elapsed());
    // From here on the data folder records this k3d cluster, so Quayside's own cluster calls reach it.
    let recorded = cluster::saved(&data);
    assert!(recorded.kind == ClusterKind::K3d && recorded.engine == Some(b.kind), "the test's data folder records its own k3d cluster");

    // Convert it for Quayside's cluster: built images are copied in, with nothing to push.
    let file = sample().display().to_string();
    let choices = Choices::default();
    let (conversion, project) = commands::convert_file(Some(&b), &file, &choices, Some(cluster::CONTEXT)).await.unwrap();
    assert!(conversion.images.iter().all(|i| i.how == super::ImageHow::Import), "{:?}", conversion.images);

    // The saved folder renders what deploying applies.
    let folder = data.join("k8s");
    commands::save_folder(conversion.clone(), &folder.display().to_string(), false).await.unwrap();
    let kc = cluster::own_kubeconfig(&data, &engines).await.unwrap();
    let k = kc.kubectl().unwrap();
    let rendered = k.run(vec!["kustomize".into(), folder.display().to_string()], QUERY_TIMEOUT).await.unwrap();
    same_objects(&rendered, &conversion);

    // The plan for a namespace that isn't there yet: everything is added.
    let first = commands::plan_for(&data, &engines, Some(&b), &conversion, &project, cluster::CONTEXT, &token).await.unwrap();
    assert_eq!(first.checked, plan::Checked::Local);
    assert!(
        first.objects.iter().all(|o| o.change == Change::Added),
        "{:?}",
        first.objects.iter().map(|o| (&o.object.kind, &o.object.name, o.change)).collect::<Vec<_>>()
    );
    assert!(!first.objects.iter().any(|o| o.lines.iter().any(|l| l.text.contains("dev-only-change-me"))), "a Secret's values stay hidden");
    let started = Instant::now();
    let deployed = plan::deploy(&first.id, &data, &engines, &token, &mut log).await.unwrap();
    eprintln!("deployed in {:.0?}", started.elapsed());
    assert!(deployed.ready, "still waiting for {:?}", deployed.waiting);
    assert_eq!(deployed.app_id, "k8s/shop/shop");

    // Through nginx, the page from ./web/public and the API behind it.
    wait("the shop to answer through nginx", Duration::from_secs(120), || async {
        let page = k.run(args(["exec", "-n", "shop", "deployment/web", "-c", "web", "--", "wget", "-qO-", "http://127.0.0.1/"]), QUERY_TIMEOUT).await;
        let api = k.run(args(["exec", "-n", "shop", "deployment/web", "-c", "web", "--", "wget", "-qO-", "http://127.0.0.1/api/health"]), QUERY_TIMEOUT).await;
        page.is_ok_and(|p| p.contains("<h1>Shop</h1>")) && api.is_ok_and(|a| a.trim() == "ok")
    })
    .await;
    // Postgres keeps its data in a claim of the db StatefulSet.
    let claims = k.run(args(["get", "pvc", "-n", "shop", "-o", "json"]), QUERY_TIMEOUT).await.unwrap();
    let claims: Value = serde_json::from_str(&claims).unwrap();
    assert!(
        plan::items(claims).iter().any(|c| c.pointer("/metadata/name").and_then(Value::as_str) == Some("pgdata-db-0")
            && c.pointer("/status/phase").and_then(Value::as_str) == Some("Bound")),
        "pgdata-db-0 is bound"
    );
    // The app shows on Quayside's Apps page as one Kubernetes app.
    let apps = crate::kube::discover(&k, Some("shop"), &[]).await.unwrap();
    let shop = apps.apps.iter().find(|a| a.name == "shop").expect("the shop app");
    assert_eq!(shop.workloads.len(), 5, "{:?}", shop.workloads.iter().map(|w| &w.name).collect::<Vec<_>>());

    // Deploying again with nothing changed changes nothing, checked by the server this time.
    let again = commands::plan_for(&data, &engines, Some(&b), &conversion, &project, cluster::CONTEXT, &token).await.unwrap();
    assert_eq!(again.checked, plan::Checked::Server);
    let changed: Vec<_> = again.objects.iter().filter(|o| o.change != Change::Unchanged).map(|o| (&o.object.kind, &o.object.name, o.change)).collect();
    assert!(changed.is_empty(), "{changed:?}");

    // A choice that changes the objects: a LoadBalancer for the published ports, one more Service.
    let mut lb = Choices::default();
    lb.picks.insert("ports".into(), "load-balancer".into());
    let (more, project) = commands::convert_file(Some(&b), &file, &lb, Some(cluster::CONTEXT)).await.unwrap();
    let third = commands::plan_for(&data, &engines, Some(&b), &more, &project, cluster::CONTEXT, &token).await.unwrap();
    let added: Vec<&str> = third.objects.iter().filter(|o| o.change == Change::Added).map(|o| o.object.name.as_str()).collect();
    assert!(added.contains(&"web-published") && added.contains(&"api-published"), "{added:?}");
    plan::deploy(&third.id, &data, &engines, &token, &mut log).await.unwrap();
    // And back: the Services it added are deleted as no longer part of the app.
    let back = commands::plan_for(&data, &engines, Some(&b), &conversion, &project, cluster::CONTEXT, &token).await.unwrap();
    let removed: Vec<&str> = back.objects.iter().filter(|o| o.change == Change::Removed).map(|o| o.object.name.as_str()).collect();
    assert!(removed.contains(&"web-published"), "{removed:?}");
    plan::deploy(&back.id, &data, &engines, &token, &mut log).await.unwrap();
    let services = k.run(args(["get", "services", "-n", "shop", "-o", "name"]), QUERY_TIMEOUT).await.unwrap();
    assert!(!services.contains("web-published"), "{services}");

    // The cluster goes with `cleanup`, by its own name: k3d deletes it and its volumes.
    drop(kc);
    drop(cleanup);
}

/// `kubectl kustomize` of the saved folder holds the same objects as the conversion.
fn same_objects(rendered: &str, c: &super::Conversion) {
    let docs: Vec<Value> = rendered.split("\n---\n").filter_map(|d| oneyaml::from_str::<Value>(d).ok()).filter(|v| !v.is_null()).collect();
    for o in &c.objects {
        let mine = serde_json::to_value(&o.value).unwrap();
        let theirs = docs
            .iter()
            .find(|d| d["kind"] == o.kind.as_str() && d["metadata"]["name"] == o.name.as_str())
            .unwrap_or_else(|| panic!("kustomize left out {} {}", o.kind, o.name));
        let mut theirs = theirs.clone();
        if let Some(meta) = theirs.get_mut("metadata").and_then(Value::as_object_mut) {
            meta.remove("namespace");
        }
        assert_eq!(theirs, mine, "{} {} renders differently", o.kind, o.name);
    }
    assert_eq!(docs.len(), c.objects.len());
}

crate::live::on_every_engine!(compose_shop_deploys_to_k3d);
