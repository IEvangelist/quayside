//! Quayside's cluster in containers, live, through the same code Settings uses. Each engine gets a
//! throwaway k3d cluster of its own name and its own kubeconfig, and everything it makes is
//! removed when the test ends, passed or failed:
//!
//! ```text
//! cargo test --lib -- --ignored kube::cluster::live --test-threads=1
//! ```

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    dockertools::{self, Tool},
    engine::ObjectType,
    kube::{Kubectl, args, helm, metrics},
};

/// The engine the test drives, as the window would have it active.
struct Active(Backend);

impl Engines for Active {
    fn active(&self) -> Option<EngineKind> {
        Some(self.0.kind)
    }

    fn backend(&self, kind: EngineKind) -> Option<Backend> {
        (kind == self.0.kind).then(|| self.0.clone())
    }
}

/// Deletes the throwaway cluster and its volumes when the test ends, however it ends, and puts
/// `KUBECONFIG` back.
struct Cleanup {
    runner: Option<k3d::Runner>,
    engine: Backend,
    name: String,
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
        k3d::use_name(None);
        // SAFETY: the test is ending, and the live suite runs one test at a time.
        match self.kubeconfig.take() {
            Some(previous) => unsafe { std::env::set_var("KUBECONFIG", previous) },
            None => unsafe { std::env::remove_var("KUBECONFIG") },
        }
    }
}

fn free(from: u16) -> u16 {
    (from..from + 200).find(|p| port_free(*p)).expect("a free port")
}

/// What k3d and Quayside name from the cluster's name: what an earlier run left of them goes before
/// the cluster is made, and all of them go again when the test ends, after `Cleanup`.
async fn claim_cluster(b: &Backend, name: &str) {
    use crate::live::{Made, claim};
    for node in ["server-0", "agent-0", "agent-1", "serverlb", "tools"] {
        claim(b, Made::Container(format!("k3d-{name}-{node}"))).await;
    }
    claim(b, Made::Network(format!("k3d-{name}"))).await;
    for volume in ["images", "server-0-data", "server-0-node", "agent-0-data", "agent-0-node", "agent-1-data", "agent-1-node"] {
        claim(b, Made::Volume(format!("k3d-{name}-{volume}"))).await;
    }
}

async fn wait<F, Fut>(what: &str, limit: Duration, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let started = Instant::now();
    while !check().await {
        assert!(started.elapsed() < limit, "timed out after {limit:?} waiting for {what}");
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// A small chart with a values schema: a ConfigMap greeting and a Secret holding a password.
fn chart(dir: &Path) -> PathBuf {
    let chart = dir.join("qs-demo");
    std::fs::create_dir_all(chart.join("templates")).unwrap();
    std::fs::write(chart.join("Chart.yaml"), "apiVersion: v2\nname: qs-demo\nversion: 0.1.0\nappVersion: \"1.0\"\n").unwrap();
    std::fs::write(chart.join("values.yaml"), "greeting: hello\npassword: hunter2\n").unwrap();
    std::fs::write(
        chart.join("values.schema.json"),
        r#"{"type":"object","properties":{"greeting":{"type":"string"},"password":{"type":"string"}},"required":["greeting"]}"#,
    )
    .unwrap();
    std::fs::write(
        chart.join("templates").join("configmap.yaml"),
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: {{ .Release.Name }}-greeting\ndata:\n  greeting: {{ .Values.greeting | quote }}\n",
    )
    .unwrap();
    std::fs::write(
        chart.join("templates").join("secret.yaml"),
        "apiVersion: v1\nkind: Secret\nmetadata:\n  name: {{ .Release.Name }}-login\nstringData:\n  password: {{ .Values.password | quote }}\n",
    )
    .unwrap();
    chart
}

async fn node_versions(k: &Kubectl) -> Vec<String> {
    let out = k.run(args(["get", "nodes", "-o", "json"]), QUERY_TIMEOUT).await.unwrap_or_default();
    let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
    v.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| n.pointer("/status/nodeInfo/kubeletVersion").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// Every port the load balancer publishes binds 127.0.0.1.
async fn published_on_loopback_only(b: &Backend, name: &str) {
    let lb = format!("k3d-{name}-serverlb");
    let inspected = b.inspect(ObjectType::Container, &lb).await.unwrap();
    let c = inspected.get(0).unwrap_or(&inspected);
    let bindings = c.pointer("/HostConfig/PortBindings").and_then(Value::as_object).cloned().unwrap_or_default();
    assert!(!bindings.is_empty(), "{lb} publishes nothing: {c}");
    for (port, hosts) in bindings {
        for host in hosts.as_array().into_iter().flatten() {
            assert_eq!(host.get("HostIp").and_then(Value::as_str), Some("127.0.0.1"), "{lb} publishes {port} on {host}");
        }
    }
}

/// What the engine prints for `items`, stdout and stderr together, or why it couldn't run them.
async fn engine_says(b: &Backend, items: &[&str]) -> String {
    match cli::capture(&b.exe, &b.argv(strings(items)), QUERY_TIMEOUT).await {
        Ok(out) => format!("{}{}", out.stdout, out.stderr).trim().to_string(),
        Err(e) => format!("({e})"),
    }
}

/// Each node's address and how often the engine restarted it since it was last started.
async fn nodes_now(b: &Backend, spec: &k3d::Spec) -> Vec<(String, String, u32)> {
    let mut nodes = Vec::new();
    for node in spec.nodes() {
        let said = engine_says(b, &["inspect", "--format", "{{.RestartCount}} {{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", &node]).await;
        let mut words = said.split_whitespace();
        let restarts = words.next().and_then(|w| w.parse().ok()).unwrap_or(u32::MAX);
        nodes.push((node, words.next().unwrap_or_default().to_string(), restarts));
    }
    nodes
}

/// Why the API server doesn't answer through the kubeconfig: each container's state, restarts and
/// address, what publishes the API server's port, the end of the load balancer's log (nginx names
/// the address it couldn't reach) and k3s's last errors.
async fn explain(b: &Backend, spec: &k3d::Spec, failed: &str) {
    eprintln!("── {failed} ──");
    let format = "{{.State.Status}} restarts={{.RestartCount}} started={{.State.StartedAt}} address={{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}";
    for container in spec.containers() {
        eprintln!("  {container}: {}", engine_says(b, &["inspect", "--format", format, &container]).await);
    }
    let lb = format!("k3d-{}-serverlb", spec.name);
    eprintln!("  {lb} publishes {}", engine_says(b, &["port", &lb]).await);
    for line in engine_says(b, &["logs", "--tail", "12", &lb]).await.lines() {
        eprintln!("  {lb}: {line}");
    }
    let server = &spec.nodes()[0];
    let said = engine_says(b, &["logs", "--tail", "600", server]).await;
    let errors: Vec<&str> = said.lines().filter(|l| l.contains("level=error") || l.contains("level=fatal") || l.starts_with(['E', 'F'])).collect();
    for line in &errors[errors.len().saturating_sub(12)..] {
        eprintln!("  {server}: {line}");
    }
}

/// kubectl through the cluster's own kubeconfig, saying why first when the API server doesn't answer.
async fn ask(b: &Backend, spec: &k3d::Spec, k: &Kubectl, args: Vec<String>) -> String {
    match k.run(args.clone(), QUERY_TIMEOUT).await {
        Ok(out) => out,
        Err(e) => {
            let failed = format!("kubectl {}: {e:?}", args.join(" "));
            explain(b, spec, &failed).await;
            panic!("{failed}");
        }
    }
}

/// Runs the test on a thread of its own: in a debug build every await in it keeps its own copy of
/// a future on the stack, more than a test thread's 2 MiB holds by the time it resets the cluster.
/// It runs there as this test, so what it makes is named from it.
async fn k3d_end_to_end(b: Backend) {
    let live = crate::live::current();
    let run = std::thread::Builder::new()
        .name("k3d-live".into())
        .stack_size(16 << 20)
        .spawn(move || tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap().block_on(live.scope(end_to_end(b))))
        .unwrap();
    if let Err(panic) = tokio::task::spawn_blocking(move || run.join()).await.unwrap() {
        std::panic::resume_unwind(panic);
    }
}

async fn end_to_end(b: Backend) {
    let request = SetupRequest {
        kind: ClusterKind::K3d,
        version: "v1.36.8+k3s1".into(),
        metrics: true,
        add_context: true,
        location: None,
        agents: 1,
        ports: vec![PortMap { host: free(18_480), cluster: 80 }],
    };
    let data = crate::live::temp_dir(&format!("k3d-{}", b.kind.display_name().replace(' ', "")));
    if let Support::Unsupported { reason } = k3d::support(b.kind) {
        let p = plan(&data, &request, Some(b.kind), false);
        assert!(p.problems.iter().any(|x| x.contains("privileged containers")), "{:?}", p.problems);
        let refused = k3d::runner(&b, &data, &CancellationToken::new(), &mut |_| {}).await;
        assert!(refused.is_err_and(|e| e.to_string() == reason));
        return;
    }
    // The test's own name is longer than the 32 characters k3d takes.
    let name = format!("quayside-live-k3d-{:?}", b.kind).to_lowercase();
    claim_cluster(&b, &name).await;
    k3d::use_name(Some(&name));
    let previous = std::env::var_os("KUBECONFIG");
    // SAFETY: set before this test starts anything that reads the environment.
    unsafe { std::env::set_var("KUBECONFIG", data.join("kubeconfig")) };
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let mut cleanup = Cleanup { runner: None, engine: b.clone(), name: name.clone(), kubeconfig: previous };
    if super::super::locate().is_none() {
        install_kubectl(&data, &token, &mut log).await.unwrap();
        super::super::set_tools_dir(tools_dir(&data));
    }
    let engines = Active(b.clone());

    // Set up on k3s 1.36 with an agent, metrics-server, the context and a load balancer port.
    let mut events = Vec::new();
    let started = Instant::now();
    {
        let mut send = |e: SetupEvent| {
            eprintln!("  {e:?}");
            events.push(e);
        };
        let mut steps = Steps::new(&mut send);
        let release = versions::find(&request.version).unwrap();
        cleanup.runner = Some(k3d::runner(&b, &data, &token, &mut log).await.unwrap());
        let kc = setup_k3d(&data, &b, &request, release, free_port(), &token, &mut steps).await.unwrap();
        finish_setup(&data, &request, &kc, &token, &mut steps).await;
    }
    eprintln!("set up in {:.0?}", started.elapsed());
    let done = |id: &str| events.iter().any(|e| matches!(e, SetupEvent::Step { id: i, status: StepStatus::Done, .. } if *i == id));
    for step in ["tool", "create", "ready", "context", "metrics"] {
        assert!(done(step), "{step} didn't finish: {events:?}");
    }
    let s = saved(&data);
    assert_eq!((s.kind, s.engine, s.version(), s.agents, s.metrics), (ClusterKind::K3d, Some(b.kind), "v1.36.8+k3s1", 1, true));
    let st = current(&data, &engines).await;
    assert_eq!((st.state, st.kind, st.in_kubeconfig), (ClusterState::Running, Some(ClusterKind::K3d), true), "{st:?}");
    assert_eq!(st.upgrades.first().map(String::as_str), Some("v1.37.4+k3s1"));
    published_on_loopback_only(&b, &name).await;

    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    let k = kc.kubectl().unwrap();
    assert_eq!(node_versions(&k).await, ["v1.36.8+k3s1", "v1.36.8+k3s1"], "a server and an agent");
    let m = metrics::read(&k, None, metrics::Scope::All).await.unwrap();
    assert!(m.available && m.nodes.len() == 2 && m.nodes.iter().all(|n| n.cpu_millis > 0.0 && n.memory_bytes > 0), "{m:?}");
    assert!(m.pods.iter().any(|p| p.namespace == "kube-system"), "{m:?}");

    // An image from the engine runs in the cluster without a registry.
    crate::live::ensure_image(&b, crate::live::ALPINE).await;
    load_image_any(&data, &engines, &b, crate::live::ALPINE, &token, &mut log).await.unwrap();
    let image = format!("--image={}", crate::live::ALPINE);
    k.run(args(["run", "qs-loaded", &image, "--image-pull-policy=Never", "--restart=Never", "--", "sh", "-c", "echo loaded; sleep 600"]), ACTION_TIMEOUT)
        .await
        .unwrap();
    wait("the loaded image's pod to run", Duration::from_secs(120), || async {
        k.run(args(["get", "pod", "qs-loaded", "-o", "jsonpath={.status.phase}"]), QUERY_TIMEOUT).await.is_ok_and(|p| p == "Running")
    })
    .await;

    // Helm: install, a values check against the schema, an upgrade, a rollback and an uninstall.
    let helm_exe = dockertools::ensure_kube_tool(&data, Tool::Helm, false, &token, &mut log).await.unwrap();
    let h = helm::Helm { exe: helm_exe, context: Some(CONTEXT.into()), global: vec!["--kubeconfig".into(), kc.path().display().to_string()] };
    let chart = chart(&data).display().to_string();
    let mut change = helm::ChangeRequest {
        namespace: "qs-live".into(),
        release: "demo".into(),
        chart: chart.clone(),
        version: None,
        values: String::new(),
        create_namespace: true,
    };
    let install = helm::preview_install(&h, &change, &token).await.unwrap();
    assert_eq!(
        install.objects.iter().map(|o| (o.object.kind.as_str(), o.change)).collect::<Vec<_>>(),
        [("ConfigMap", helm::Change::Added), ("Secret", helm::Change::Added)]
    );
    assert!(install.objects.iter().all(|o| o.lines.iter().all(|l| !l.text.contains("hunter2"))), "a Secret's values stay hidden");
    assert_eq!(helm::install(&h, &change, &token, &mut log).await.unwrap(), 1);
    let refused = helm::check_values(&data, &h, &chart, None, "greeting: 5\n", &token).await.unwrap();
    assert!(!refused.ok && refused.problems.iter().any(|p| p.contains("greeting")), "{refused:?}");
    assert!(helm::check_values(&data, &h, &chart, None, "greeting: bonjour\n", &token).await.unwrap().ok);
    change.values = "greeting: bonjour\n".into();
    let up = helm::preview_upgrade(&h, &k, &change, &token).await.unwrap();
    let changed: Vec<(&str, helm::Change)> = up.objects.iter().map(|o| (o.object.kind.as_str(), o.change)).collect();
    assert_eq!(changed, [("ConfigMap", helm::Change::Changed), ("Secret", helm::Change::Unchanged)], "{up:?}");
    assert!(up.objects[0].lines.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Add && l.text.contains("bonjour")));
    assert_eq!(helm::upgrade(&h, &change, &token, &mut log).await.unwrap(), 2);
    let now = helm::release(&k, "qs-live", "demo", None).await.unwrap();
    assert_eq!((now.revision.revision, now.history.len()), (2, 2));
    assert!(now.values.contains("bonjour") && now.computed.contains("hunter2"), "{now:?}");
    let back = helm::preview_rollback(&k, "qs-live", "demo", 1).await.unwrap();
    assert!(back.objects.iter().any(|o| o.change == helm::Change::Changed && o.lines.iter().any(|l| l.text.contains("hello"))), "{back:?}");
    assert_eq!(helm::rollback(&h, &k, "qs-live", "demo", 1, &token, &mut log).await.unwrap(), 3);
    assert!(helm::release(&k, "qs-live", "demo", None).await.unwrap().manifest.contains("hello"));
    helm::uninstall(&h, "qs-live", "demo", &token, &mut log).await.unwrap();
    assert!(helm::release(&k, "qs-live", "demo", None).await.is_err(), "uninstalled");

    // Upgrading to 1.37 keeps what the cluster stores.
    k.run(args(["create", "configmap", "keep-me", "--from-literal=kept=yes"]), QUERY_TIMEOUT).await.unwrap();
    let started = Instant::now();
    {
        let mut send = |e: SetupEvent| eprintln!("  {e:?}");
        let mut steps = Steps::new(&mut send);
        upgrade(&data, &engines, "v1.37.4+k3s1", &token, &mut steps).await.unwrap();
    }
    eprintln!("upgraded in {:.0?}", started.elapsed());
    assert_eq!(saved(&data).version(), "v1.37.4+k3s1");
    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    let k = kc.kubectl().unwrap();
    assert_eq!(node_versions(&k).await, ["v1.37.4+k3s1", "v1.37.4+k3s1"]);
    assert!(
        k.run(args(["get", "configmap", "keep-me", "-o", "jsonpath={.data.kept}"]), QUERY_TIMEOUT).await.unwrap() == "yes",
        "the data survived the upgrade"
    );
    wait("metrics after the upgrade", Duration::from_secs(180), || async {
        metrics::read(&k, None, metrics::Scope::Nodes).await.is_ok_and(|m| m.available && m.nodes.len() == 2)
    })
    .await;

    // Stop, start, and both resets. Each node starts on the address it was made with: on Podman a
    // new one each time made k3s stop as it started, over and over.
    let spec = saved(&data).k3d_spec(cleanup.runner.as_ref().is_some_and(|r| r.rootless));
    let made = nodes_now(&b, &spec).await;
    eprintln!("nodes before stopping: {made:?}");
    stop_any(&data, &engines).await.unwrap();
    assert_eq!(current(&data, &engines).await.state, ClusterState::Stopped);
    let start = start_any(&data, &engines, &token, &mut log).await;
    if let Err(e) = &start {
        explain(&b, &spec, &format!("start: {e:?}")).await;
    }
    start.unwrap();
    assert_eq!(current(&data, &engines).await.state, ClusterState::Running);
    ask(&b, &spec, &k, args(["get", "configmap", "keep-me", "-o", "name"])).await;
    let started = nodes_now(&b, &spec).await;
    eprintln!("nodes started: {started:?}");
    reset_any(&data, &engines, ResetLevel::System, &token, &mut log).await.unwrap();
    ask(&b, &spec, &k, args(["get", "configmap", "keep-me", "-o", "name"])).await;
    let again = nodes_now(&b, &spec).await;
    eprintln!("nodes started again: {again:?}");
    // An agent whose address changed stopped again and again for a while, 15 seconds in.
    tokio::time::sleep(Duration::from_secs(20)).await;
    let later = nodes_now(&b, &spec).await;
    eprintln!("nodes 20 seconds on: {later:?}");
    let addresses = |nodes: &[(String, String, u32)]| nodes.iter().map(|(n, a, _)| (n.clone(), a.clone())).collect::<Vec<_>>();
    for nodes in [&started, &again, &later] {
        assert_eq!(addresses(nodes), addresses(&made), "each node starts on the address it was made with");
        assert!(nodes.iter().all(|(_, _, restarts)| *restarts == 0), "no node stopped as it started: {nodes:?}");
    }
    reset_any(&data, &engines, ResetLevel::Everything, &token, &mut log).await.unwrap();
    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    let k = kc.kubectl().unwrap();
    assert!(k.run(args(["get", "configmap", "keep-me", "-o", "name"]), QUERY_TIMEOUT).await.is_err(), "deleting everything deletes it");
    assert_eq!(node_versions(&k).await.len(), 2);

    // Removing takes the containers, the volumes and the context.
    remove_any(&data, &engines).await.unwrap();
    assert_eq!(k3d::containers(&b, &name).await.unwrap(), k3d::Containers::Missing);
    let volumes = b.volumes().await.unwrap();
    assert!(!volumes.iter().any(|v| v.name.starts_with(&format!("k3d-{name}-"))), "{volumes:?}");
    assert!(!saved(&data).k3d_set_up());
    assert!(!kubeconfig_path().and_then(|p| read_kubeconfig(&p).ok()).is_some_and(|t| has_context(&t)));
    drop(cleanup);
}

crate::live::on_every_engine!(k3d_end_to_end);

/// Takes the cluster's network away as a prune does. Docker Engine removes a stopped cluster's
/// network when asked. Podman refuses while a container names it, stopped or not, so the test
/// deletes the file Podman keeps it in: under its storage when rootless, in
/// /etc/containers/networks when not, and inside its VM for a Podman machine.
async fn remove_network(b: &Backend, network: &str) {
    if b.kind != EngineKind::Podman {
        crate::live::run(b, &["network", "rm", network]).await;
        return;
    }
    let info: Value = serde_json::from_str(&crate::live::run(b, &["info", "--format", "json"]).await).unwrap();
    let rootless = info.pointer("/host/security/rootless").and_then(Value::as_bool).unwrap_or(false);
    let dir = match info.pointer("/store/graphRoot").and_then(Value::as_str) {
        Some(root) if rootless => format!("{root}/networks"),
        _ => "/etc/containers/networks".into(),
    };
    let file = format!("{dir}/{network}.json");
    if cfg!(target_os = "linux") {
        std::fs::remove_file(&file).unwrap_or_else(|e| panic!("couldn't remove {file}: {e}"));
    } else {
        let out = std::process::Command::new(&b.exe).args(["machine", "ssh", "sudo", "rm", "-f", &file]).output().unwrap();
        assert!(out.status.success(), "couldn't remove {file} in the Podman machine: {}", String::from_utf8_lossy(&out.stderr));
    }
}

/// The labels a network carries, as Docker Engine (`Labels`) or Podman (`labels`) inspects it.
fn labels(network: &Value) -> Value {
    network.get("Labels").or_else(|| network.get("labels")).cloned().unwrap_or(Value::Null)
}

/// What the Kubernetes page and `quayside cluster start` do for a cluster in containers that lost
/// part of itself: Start makes a pruned network again as k3d made it and keeps what the cluster
/// stores; with its server and that node's data gone, Start refuses and Reset makes it again, empty.
async fn k3d_repair(b: Backend) {
    let run = std::thread::Builder::new()
        .name("k3d-repair".into())
        .stack_size(16 << 20)
        .spawn(move || tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap().block_on(repair(b)))
        .unwrap();
    if let Err(panic) = tokio::task::spawn_blocking(move || run.join()).await.unwrap() {
        std::panic::resume_unwind(panic);
    }
}

async fn repair(b: Backend) {
    if k3d::support(b.kind) != Support::Available {
        return;
    }
    let data = crate::live::temp_dir(&format!("k3d-repair-{}", b.kind.display_name().replace(' ', "")));
    let name = format!("quayside-repair-{}", std::process::id() % 100_000);
    k3d::use_name(Some(&name));
    let previous = std::env::var_os("KUBECONFIG");
    // SAFETY: set before this test starts anything that reads the environment.
    unsafe { std::env::set_var("KUBECONFIG", data.join("kubeconfig")) };
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let mut cleanup = Cleanup { runner: None, engine: b.clone(), name: name.clone(), kubeconfig: previous };
    if super::super::locate().is_none() {
        install_kubectl(&data, &token, &mut log).await.unwrap();
        super::super::set_tools_dir(tools_dir(&data));
    }
    let engines = Active(b.clone());
    let request = SetupRequest {
        kind: ClusterKind::K3d,
        version: versions::default_version().into(),
        metrics: false,
        add_context: false,
        location: None,
        agents: 0,
        ports: Vec::new(),
    };
    {
        let mut send = |e: SetupEvent| eprintln!("  {e:?}");
        let mut steps = Steps::new(&mut send);
        let release = versions::find(&request.version).unwrap();
        cleanup.runner = Some(k3d::runner(&b, &data, &token, &mut log).await.unwrap());
        let kc = setup_k3d(&data, &b, &request, release, free_port(), &token, &mut steps).await.unwrap();
        finish_setup(&data, &request, &kc, &token, &mut steps).await;
    }
    let st = current(&data, &engines).await;
    assert_eq!((st.state, st.damage), (ClusterState::Running, None), "{:?}", st.error);
    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    kc.kubectl().unwrap().run(args(["create", "configmap", "keep-me", "--from-literal=kept=yes"]), QUERY_TIMEOUT).await.unwrap();

    // A prune takes a stopped cluster's network and leaves its containers and volumes.
    let spec = saved(&data).k3d_spec(cleanup.runner.as_ref().is_some_and(|r| r.rootless));
    eprintln!("nodes before stopping: {:?}", nodes_now(&b, &spec).await);
    stop_any(&data, &engines).await.unwrap();
    let network = k3d::network_name(&name);
    remove_network(&b, &network).await;
    let st = current(&data, &engines).await;
    assert_eq!((st.state, st.damage.clone()), (ClusterState::Stopped, Some(Damage::Network { network: network.clone() })), "{:?}", st.error);
    assert!(st.error.as_deref().is_some_and(|e| e.contains("was removed")), "{:?}", st.error);

    let started = Instant::now();
    let mut events = Vec::new();
    {
        let mut send = |e: SetupEvent| {
            eprintln!("  {e:?}");
            events.push(e);
        };
        let recovered = recover(&data, &engines, Recovery::Start, &token, &mut Steps::new(&mut send)).await;
        if let Err(e) = &recovered {
            explain(&b, &spec, &format!("repair: {e:?}")).await;
        }
        recovered.unwrap();
    }
    eprintln!("repaired in {:.0?}", started.elapsed());
    let done = |id: &str| events.iter().any(|e| matches!(e, SetupEvent::Step { id: i, status: StepStatus::Done, .. } if *i == id));
    for step in ["network", "start", "ready"] {
        assert!(done(step), "{step} didn't finish: {events:?}");
    }
    let st = current(&data, &engines).await;
    assert_eq!((st.state, st.damage), (ClusterState::Running, None), "{:?}", st.error);
    let made = b.inspect(ObjectType::Network, &network).await.unwrap();
    assert_eq!(labels(&made).get("app").and_then(Value::as_str), Some("k3d"), "made as k3d makes it: {made}");
    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    let k = kc.kubectl().unwrap();
    eprintln!("nodes repaired: {:?}", nodes_now(&b, &spec).await);
    assert_eq!(ask(&b, &spec, &k, args(["get", "configmap", "keep-me", "-o", "jsonpath={.data.kept}"])).await, "yes", "what it stores stays");

    // With its server and that node's data gone, only a reset brings it back.
    stop_any(&data, &engines).await.unwrap();
    let server = format!("k3d-{name}-server-0");
    crate::live::run(&b, &["rm", "-f", &server]).await;
    crate::live::run(&b, &["volume", "rm", &format!("{server}-data")]).await;
    let st = current(&data, &engines).await;
    assert_eq!(st.state, ClusterState::Failed);
    assert_eq!(st.damage, Some(Damage::Parts { containers: vec![server.clone()], volumes: vec![format!("{server}-data")] }));
    let refused = start_any(&data, &engines, &token, &mut log).await.unwrap_err();
    assert!(refused.to_string().starts_with("It can't start: "), "{refused}");
    {
        let mut send = |e: SetupEvent| eprintln!("  {e:?}");
        recover(&data, &engines, Recovery::Reset, &token, &mut Steps::new(&mut send)).await.unwrap();
    }
    let st = current(&data, &engines).await;
    assert_eq!((st.state, st.damage), (ClusterState::Running, None), "{:?}", st.error);
    let kc = own_kubeconfig(&data, &engines).await.unwrap();
    assert!(kc.kubectl().unwrap().run(args(["get", "configmap", "keep-me", "-o", "name"]), QUERY_TIMEOUT).await.is_err(), "made again, empty");

    remove_any(&data, &engines).await.unwrap();
    assert_eq!(k3d::containers(&b, &name).await.unwrap(), k3d::Containers::Missing);
    drop(cleanup);
}

crate::live::on_every_engine!(k3d_repair);
