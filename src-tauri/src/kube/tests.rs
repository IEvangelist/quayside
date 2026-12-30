//! The mapping, pinned with `kubectl get -o json` output (`tests/fixtures/k8s`), plus the live
//! end-to-end checks against a throwaway cluster, which run only when asked for by name.

use serde_json::Value;

use super::{
    actions::{CanI, forwarding_port, read_can_i},
    map, objects, *,
};
use crate::{
    appmodel::{Edge, EdgeKind, Endpoint, Phase, Role},
    engine::{compose::MountKind, model::ContainerState, model::Health},
};

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path(&format!("k8s/{name}"))).unwrap()).unwrap()
}

fn events() -> Vec<objects::Event> {
    objects::events_from_list(&fixture("events.json"))
}

fn apps_in(list: &Value, forwards: &[Forward], hide_system: bool) -> Vec<AppModel> {
    map::apps(&objects::Objects::from_list(list), &events(), "kind-quayside-test", forwards, hide_system)
}

fn app<'a>(apps: &'a [AppModel], name: &str) -> &'a AppModel {
    apps.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("no app {name} in {:?}", apps.iter().map(|a| &a.name).collect::<Vec<_>>()))
}

fn container<'a>(app: &'a AppModel, name: &str) -> &'a crate::appmodel::AppContainer {
    app.workloads.iter().flat_map(|w| &w.containers).find(|c| c.name == name).unwrap_or_else(|| panic!("no container {name}"))
}

#[test]
fn workloads_group_into_an_app_by_part_of_with_roles_from_the_pod_spec() {
    let apps = apps_in(&fixture("shop.json"), &[], false);
    assert_eq!(apps.len(), 1);
    let shop = &apps[0];
    let kube = shop.kube.as_ref().unwrap();
    assert_eq!((kube.id.as_str(), kube.namespace.as_str(), kube.grouped_by.as_str()), ("k8s/shop/shop", "shop", map::PART_OF));
    assert_eq!(
        shop.workloads.iter().map(|w| (w.name.as_str(), w.kind.as_deref().unwrap())).collect::<Vec<_>>(),
        [("db", "StatefulSet"), ("seed", "Job"), ("web", "Deployment")]
    );

    let web = shop.workloads.iter().find(|w| w.name == "web").unwrap();
    assert_eq!((web.replicas, web.ready, web.pods.len()), (2, Some(2), 2));
    // The default-container annotation picks the main, though it's second in the list.
    assert_eq!(container(shop, "web").role, Role::Main);
    assert_eq!(container(shop, "web").container_name.as_deref(), Some("web"));
    assert_eq!((container(shop, "web/metrics").role, container(shop, "web/metrics").sidecar_of.as_deref()), (Role::Sidecar, Some("web")));
    // An init container with restartPolicy: Always is a native sidecar.
    assert_eq!((container(shop, "web/log-shipper").role, container(shop, "web/log-shipper").sidecar_of.as_deref()), (Role::Sidecar, Some("web")));
    let migrate = container(shop, "web/migrate");
    assert_eq!((migrate.role, migrate.state, migrate.exit_code), (Role::Init, Some(ContainerState::Exited), Some(0)));
    // A Job runs to completion: an init step of the app.
    let seed = container(shop, "seed");
    assert_eq!((seed.role, seed.state, seed.exit_code, seed.reason.as_deref()), (Role::Init, Some(ContainerState::Exited), Some(0), Some("Completed")));

    let w = container(shop, "web");
    assert_eq!((w.state, w.health, w.restarts), (Some(ContainerState::Running), Some(Health::Healthy), Some(1)));
    assert!(w.healthcheck);
    assert_eq!(w.ports[0].container_port, 8080);
    // emptyDir is scratch space; config maps and service account tokens aren't data.
    assert_eq!(w.mounts.iter().map(|m| (m.kind, m.target.as_str())).collect::<Vec<_>>(), [(MountKind::Volume, "/var/cache/nginx")]);

    assert!(shop.edges.contains(&Edge {
        from: "web/migrate".into(),
        to: "web".into(),
        kind: EdgeKind::DependsOn,
        condition: Some("service_completed_successfully".into())
    }));
    assert!(shop.edges.contains(&Edge { from: "web".into(), to: "web/log-shipper".into(), kind: EdgeKind::SharesNetwork, condition: None }));
    assert_eq!((shop.status.phase, shop.status.long_running, shop.status.long_running_up, shop.status.inits, shop.status.inits_done), (Phase::Up, 4, 4, 2, 2));
    assert_eq!(shop.running, 4);
}

#[test]
fn statefulset_claims_and_services_belong_to_the_app() {
    let apps = apps_in(&fixture("shop.json"), &[], false);
    let shop = &apps[0];
    let kube = shop.kube.as_ref().unwrap();
    let db = container(shop, "db");
    assert_eq!(db.mounts[0].kind, MountKind::Volume);
    assert_eq!(db.mounts[0].source.as_deref(), Some("data-db-0"));
    assert_eq!(shop.volumes.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["data-db-0"]);
    assert!(shop.edges.contains(&Edge { from: "db".into(), to: "data-db-0".into(), kind: EdgeKind::Volume, condition: None }));
    let claim = &kube.claims[0];
    assert_eq!((claim.phase.as_deref(), claim.capacity.as_deref(), claim.storage_class.as_deref()), (Some("Bound"), Some("1Gi"), Some("standard")));

    let names: Vec<&str> = kube.services.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["db", "web"]);
    let web = kube.services.iter().find(|s| s.name == "web").unwrap();
    // A named target port resolves to the container's port.
    assert_eq!((web.ports[0].port, web.ports[0].target_port, web.workloads.as_slice()), (80, Some(8080), &["web".to_string()][..]));
    assert_eq!(kube.services.iter().find(|s| s.name == "db").unwrap().cluster_ip, None, "a headless service has no cluster IP");
    // ClusterIP services aren't reachable from this PC without a port-forward.
    assert!(shop.endpoints.is_empty());

    // Events about the app's pods come along; those about pods that are gone don't.
    assert_eq!(kube.events.iter().map(|e| e.reason.as_str()).collect::<Vec<_>>(), ["Unhealthy"]);
}

#[test]
fn a_port_forward_is_an_endpoint_and_a_published_port() {
    let forward = Forward {
        id: "pf-1".into(),
        context: "kind-quayside-test".into(),
        namespace: "shop".into(),
        target: "service/web".into(),
        remote_port: 80,
        local_port: Some(18080),
        state: ForwardState::Running,
    };
    let apps = apps_in(&fixture("shop.json"), std::slice::from_ref(&forward), false);
    let shop = &apps[0];
    assert_eq!(
        shop.endpoints,
        [Endpoint { workload: "web".into(), host_ip: Some("127.0.0.1".into()), host_port: 18080, container_port: 8080, protocol: "tcp".into() }]
    );
    let port = &container(shop, "web").ports[0];
    assert_eq!((port.host_ip.as_deref(), port.host_port, port.container_port), (Some("127.0.0.1"), Some(18080), 8080));
    assert_eq!(shop.kube.as_ref().unwrap().forwards, [forward]);
}

#[test]
fn trouble_is_explained_by_waiting_reasons_and_events() {
    let apps = apps_in(&fixture("troubled.json"), &[], true);
    let default = app(&apps, "default");
    assert_eq!(default.kube.as_ref().unwrap().grouped_by, map::BY_NAMESPACE);
    assert_eq!(default.workloads.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["api", "big", "debug", "worker"]);

    let api = container(default, "api");
    assert_eq!((api.state, api.reason.as_deref()), (Some(ContainerState::Created), Some("ImagePullBackOff")));
    let worker = container(default, "worker");
    assert_eq!(
        (worker.state, worker.reason.as_deref(), worker.exit_code, worker.restarts),
        (Some(ContainerState::Restarting), Some("OOMKilled"), Some(137), Some(6))
    );
    let big = container(default, "big");
    assert_eq!((big.state, big.reason.as_deref()), (Some(ContainerState::Created), Some("Unschedulable")));
    // A pod with no controller is a workload of its own.
    assert_eq!(default.workloads.iter().find(|w| w.name == "debug").unwrap().kind.as_deref(), Some("Pod"));

    assert_eq!(default.status.phase, Phase::Unhealthy);
    let detail = default.status.detail.as_deref().unwrap();
    assert!(detail.starts_with("api can't pull its image ghcr.io/acme/api:nope: Failed to pull image"), "{detail}");

    // A LoadBalancer's address is reachable, and the kubernetes Service selects nothing here.
    let kube = default.kube.as_ref().unwrap();
    assert_eq!(kube.services.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["api"]);
    assert_eq!(
        default.endpoints,
        [Endpoint { workload: "api".into(), host_ip: Some("172.18.255.200".into()), host_port: 80, container_port: 3000, protocol: "tcp".into() }]
    );
    assert!(kube.events.iter().any(|e| e.reason == "FailedScheduling" && e.count == 3));
    assert!(kube.events.iter().any(|e| e.reason == "Failed" && e.object_name == "api-5f6d7c8b9-q7w8e"));
}

#[test]
fn each_reason_reads_as_a_sentence() {
    let mut list = fixture("troubled.json");
    // Leave only the worker, then only the pod the scheduler can't place.
    let keep = |list: &mut Value, names: &[&str]| {
        list["items"]
            .as_array_mut()
            .unwrap()
            .retain(|i| i["metadata"]["namespace"] == "default" && names.iter().any(|n| i["metadata"]["name"].as_str().unwrap().starts_with(n)));
    };
    keep(&mut list, &["worker"]);
    let apps = apps_in(&list, &[], true);
    assert_eq!(app(&apps, "default").status.detail.as_deref(), Some("worker ran out of memory (OOMKilled) and restarted 6 times."));

    let mut list = fixture("troubled.json");
    keep(&mut list, &["big"]);
    let apps = apps_in(&list, &[], true);
    let s = &app(&apps, "default").status;
    assert_eq!(s.phase, Phase::Partial);
    assert_eq!(
        s.detail.as_deref(),
        Some(
            "big can't be scheduled: 0/1 nodes are available: 1 Insufficient memory. preemption: 0/1 nodes are available: 1 No preemption victims found for incoming pod."
        )
    );
}

#[test]
fn a_failing_init_container_fails_the_app() {
    let mut list = fixture("shop.json");
    let pod = list["items"].as_array_mut().unwrap().iter_mut().find(|i| i["metadata"]["name"] == "web-7d9f8c6b5-p9m3z").unwrap();
    pod["status"]["initContainerStatuses"][0] = serde_json::json!({
        "name": "migrate", "ready": false, "restartCount": 3,
        "lastState": { "terminated": { "exitCode": 2, "reason": "Error" } },
        "state": { "waiting": { "reason": "CrashLoopBackOff", "message": "back-off 40s restarting failed container=migrate" } }
    });
    let apps = apps_in(&list, &[], false);
    let shop = &apps[0];
    assert_eq!(shop.status.phase, Phase::Failed);
    assert_eq!(shop.status.detail.as_deref(), Some("web/migrate keeps crashing: it exited with code 2 and restarted 3 times."));
}

#[test]
fn helm_releases_and_instances_group_and_scaled_to_zero_is_stopped() {
    let apps = apps_in(&fixture("troubled.json"), &[], true);
    let logging = app(&apps, "logging");
    assert_eq!((logging.kube.as_ref().unwrap().grouped_by.as_str(), logging.status.phase), (map::HELM_RELEASE, Phase::Up));
    let reports = app(&apps, "reports");
    assert_eq!(reports.kube.as_ref().unwrap().grouped_by, map::INSTANCE);
    assert_eq!((reports.status.phase, reports.status.detail.as_deref()), (Phase::Stopped, Some("Scaled to 0.")));
    // Listing every namespace leaves the cluster's own out, unless asked for.
    assert!(!apps.iter().any(|a| a.kube.as_ref().unwrap().namespace == "kube-system"));
    let all = apps_in(&fixture("troubled.json"), &[], false);
    assert!(all.iter().any(|a| a.name == "node-agent"));
}

#[test]
fn rbac_denials_are_reported_as_the_api_server_said_them() {
    let stderr = std::fs::read_to_string(crate::persist::fixtures::path("k8s/forbidden.txt")).unwrap();
    let partial =
        Captured { stdout: r#"{"apiVersion":"v1","items":[],"kind":"List","metadata":{"resourceVersion":""}}"#.into(), stderr: stderr.clone(), success: false };
    let (list, denied) = super::listed(&partial).unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    assert_eq!(denied.len(), 2);
    assert_eq!(
        denied[0],
        r#"deployments.apps is forbidden: User "system:serviceaccount:shop:viewer" cannot list resource "deployments" in API group "apps" in the namespace "shop""#
    );

    let refused = Captured { stdout: String::new(), stderr, success: false };
    let error = super::listed(&refused).unwrap_err();
    assert!(error.to_string().starts_with("deployments.apps is forbidden: User"), "{error}");
}

#[test]
fn kubectl_errors_skip_klog_noise() {
    let stderr = "E1220 16:00:00.123456   1234 memcache.go:265] couldn't get current server API group list: Get \"https://127.0.0.1:43521/api\": dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it.\nUnable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it.";
    let refused = kube_error(stderr, "");
    assert_eq!(refused.code(), "unreachable");
    assert_eq!(refused.to_string(), "Nothing answers at 127.0.0.1:43521. The cluster may be stopped, or this context points at an old address.");
    assert_eq!(
        refused.detail(),
        Some(
            "Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it."
        ),
        "kubectl's own words, without its klog lines"
    );
    let json = serde_json::to_value(&refused).unwrap();
    assert_eq!(json["reach"], serde_json::json!({ "kind": "refused", "address": "127.0.0.1:43521", "host": null }));
    let missing = "I1220 16:00:00.123456   1234 request.go:700] Waited for 1.04s due to client-side throttling, not priority and fairness\nerror: the server doesn't have a resource type \"psp\"";
    assert_eq!(kube_error(missing, "").to_string(), "The server doesn't have a resource type \"psp\"", "klog lines aren't the message");
    assert_eq!(kube_error("error: context \"nope\" does not exist", "").to_string(), "Context \"nope\" does not exist");
}

#[test]
fn kubectl_errors_with_only_warnings_keep_them() {
    let only = "Warning: policy/v1beta1 PodSecurityPolicy is deprecated in v1.21+, unavailable in v1.25+";
    assert!(kube_error(only, "").to_string().contains("PodSecurityPolicy is deprecated"), "not \"without details\"");
    assert_eq!(
        kube_error(&format!("{only}\nerror: the server doesn't have a resource type \"psp\""), "").to_string(),
        "The server doesn't have a resource type \"psp\""
    );
}

#[test]
fn contexts_come_from_the_config_without_credentials() {
    let (contexts, current) = parse_config(&fixture("config.json"));
    assert_eq!(current.as_deref(), Some("kind-quayside-test"));
    assert_eq!(contexts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["kind-quayside-test", "prod-admin"]);
    assert_eq!(contexts[0].server.as_deref(), Some("https://127.0.0.1:43521"));
    assert_eq!(contexts[1].namespace.as_deref(), Some("payments"));
    assert!(!serde_json::to_string(&contexts).unwrap().contains("REDACTED"));
}

#[test]
fn reads_the_kubernetes_settings_written_by_0_3_0() {
    let s: Settings = crate::persist::fixtures::load("v0.3.0/kube.json");
    assert_eq!(s, Settings { context: Some("kind-quayside-test".into()), namespace: Some("shop".into()) });
}

#[test]
fn can_i_reads_yes_no_and_errors() {
    let check = CanI { verb: "patch".into(), resource: "deployments.apps".into() };
    assert!(read_can_i(&check, "shop", true, "yes\n", "").allowed);
    let no = read_can_i(&check, "shop", false, "no\n", "");
    assert_eq!((no.allowed, no.reason.as_deref()), (false, Some("This account isn't allowed to patch deployments.apps in shop.")));
    let broken = read_can_i(&check, "shop", false, "", "error: You must be logged in to the server (Unauthorized)");
    assert_eq!(
        broken.reason.as_deref(),
        Some("The cluster refused this context's credentials, or they've expired. Sign in again with the tool that made the context."),
        "what kubectl's words mean"
    );
}

#[test]
fn diagnose_sees_reasons_pods_and_events() {
    let apps = apps_in(&fixture("troubled.json"), &[], true);
    let built = crate::ai::context::kube_app(app(&apps, "default"), &[("worker in worker-6c8d9e7f5-m4n5b".into(), vec!["MemoryError".into()])], &[]);
    assert_eq!(built.kind, crate::ai::context::AssistKind::KubeApp);
    for expected in [
        "App id (for the tools): k8s/default/default",
        "worker (main): restarting, OOMKilled, restarted 6 times",
        "big-7f8a9b6c4-z8x9c: Pending, 0 of 1 ready, 0 restarts, Unschedulable",
        "Pod/api-5f6d7c8b9-q7w8e Failed (x4)",
        "MemoryError",
    ] {
        assert!(built.prompt.contains(expected), "missing {expected:?} in\n{}", built.prompt);
    }
    assert!(built.system.contains("kubectl"));
}

#[test]
fn ids_and_forward_lines_parse() {
    assert_eq!(parse_app_id("k8s/shop/web"), Some(("shop", "web")));
    assert_eq!(parse_app_id("shop"), None);
    assert_eq!(parse_app_id("k8s//web"), None);
    assert_eq!(forwarding_port("Forwarding from 127.0.0.1:53817 -> 8080"), Some(53817));
    assert_eq!(forwarding_port("Forwarding from [::1]:53817 -> 8080"), None);
    assert_eq!(forwarding_port("Handling connection for 53817"), None);
}

#[test]
fn actions_only_take_kinds_they_know() {
    let op: actions::KubeOp =
        serde_json::from_value(serde_json::json!({ "action": "scale", "namespace": "shop", "workload": { "kind": "Job", "name": "seed" }, "replicas": 2 }))
            .unwrap();
    let k = Kubectl { exe: "kubectl.exe".into(), context: "kind-quayside-test".into(), global: Vec::new() };
    let token = tokio_util::sync::CancellationToken::new();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let error = rt.block_on(actions::run(&k, &op, &token, &mut |_| {})).unwrap_err();
    assert_eq!(error.to_string(), "A Job can't be scaled.");
    let op: actions::KubeOp =
        serde_json::from_value(serde_json::json!({ "action": "delete", "namespace": "shop", "objects": [{ "kind": "Secret", "name": "db" }] })).unwrap();
    assert!(rt.block_on(actions::run(&k, &op, &token, &mut |_| {})).unwrap_err().to_string().contains("doesn't act on Secret"));
    let op: actions::KubeOp =
        serde_json::from_value(serde_json::json!({ "action": "restart", "namespace": "--all", "workloads": [{ "kind": "Deployment", "name": "web" }] }))
            .unwrap();
    assert!(rt.block_on(actions::run(&k, &op, &token, &mut |_| {})).is_err(), "a namespace can't become a flag");
}

#[test]
fn the_terminal_names_its_namespace_before_the_shell_command() {
    let args = actions::terminal_args("shop", "web-1", "web").unwrap();
    let dashes = args.iter().position(|a| a == "--").unwrap();
    let n = args.iter().position(|a| a == "-n").unwrap();
    assert!(n < dashes && args[n + 1] == "shop", "{args:?}");
    assert!(actions::terminal_args("-x", "web-1", "web").is_err(), "a namespace can't become a flag");
}
// ───────────── Live, against a throwaway cluster ─────────────
//
// Run by name, against a cluster made for it (never one you use):
//   $env:QUAYSIDE_TEST_KUBECTL = "D:\tools\kubectl.exe"
//   $env:QUAYSIDE_TEST_KUBECONFIG = "D:\tools\kubeconfig"   # a file of its own, not ~/.kube/config
//   $env:QUAYSIDE_TEST_CONTEXT = "kind-quayside-test"
//   cargo test --lib kube::tests::live::live_ -- --ignored --test-threads=1
// It works in a namespace of its own and deletes it, and its volume, at the end.

mod live {
    use std::time::{Duration, Instant};

    use tokio_util::sync::CancellationToken;

    use super::super::{
        AppModel, Kubectl,
        actions::{self, CanI, KubeOp, Target},
        discover,
    };
    use crate::{
        appmodel::{Phase, Role},
        engine::{compose::MountKind, model::ContainerState},
    };

    fn kubectl() -> Kubectl {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the comment above"));
        Kubectl {
            exe: var("QUAYSIDE_TEST_KUBECTL").into(),
            context: var("QUAYSIDE_TEST_CONTEXT"),
            global: vec!["--kubeconfig".into(), var("QUAYSIDE_TEST_KUBECONFIG")],
        }
    }

    async fn run(k: &Kubectl, op: KubeOp) {
        let mut out = Vec::new();
        let result = actions::run(k, &op, &CancellationToken::new(), &mut |line| out.push(line)).await;
        eprintln!("{op:?}:\n  {}", out.join("\n  "));
        result.unwrap();
    }

    /// Polls until the app reads as `done` says, or fails with what it last saw.
    async fn wait_for(k: &Kubectl, ns: &str, what: &str, done: impl Fn(Option<&AppModel>) -> bool) -> Option<AppModel> {
        let start = Instant::now();
        loop {
            let found = discover(k, Some(ns), &[]).await.unwrap();
            let app = found.apps.into_iter().find(|a| a.name == "shop");
            if done(app.as_ref()) {
                eprintln!("{what} after {:?}", start.elapsed());
                return app;
            }
            if start.elapsed() > Duration::from_secs(300) {
                panic!(
                    "{what} didn't happen; last saw {:#?}",
                    app.map(|a| (
                        a.status,
                        a.workloads.iter().flat_map(|w| w.containers.iter().map(|c| (c.name.clone(), c.state, c.reason.clone()))).collect::<Vec<_>>()
                    ))
                );
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }

    fn container<'a>(app: &'a AppModel, name: &str) -> &'a crate::appmodel::AppContainer {
        app.workloads.iter().flat_map(|w| &w.containers).find(|c| c.name == name).unwrap_or_else(|| panic!("no {name}"))
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a throwaway cluster: QUAYSIDE_TEST_KUBECTL, QUAYSIDE_TEST_KUBECONFIG and QUAYSIDE_TEST_CONTEXT"]
    async fn live_sample_app_end_to_end() {
        let k = kubectl();
        let ns = format!("qs-live-{}", crate::engine::build::now_ms() % 1_000_000);
        k.run(["create".into(), "namespace".into(), ns.clone()], crate::engine::QUERY_TIMEOUT).await.unwrap();
        let pv = std::fs::read_to_string(crate::persist::fixtures::path("k8s/live-pv.yaml")).unwrap().replace("NAMESPACE", &ns);
        crate::engine::cli::run_with_input(&k.exe, &k.argv(["apply".to_string(), "-f".into(), "-".into()]), pv.as_bytes(), crate::engine::QUERY_TIMEOUT)
            .await
            .unwrap();
        let cleanup = || async {
            let _ = k.run(["delete".into(), "namespace".into(), ns.clone(), "--wait=false".into()], crate::engine::QUERY_TIMEOUT).await;
            let _ = k.run(["delete".into(), "persistentvolume".into(), format!("qs-live-{ns}"), "--wait=false".into()], crate::engine::QUERY_TIMEOUT).await;
        };
        let result = tokio::spawn({
            let (k, ns) = (k.clone(), ns.clone());
            async move { scenario(&k, &ns).await }
        })
        .await;
        cleanup().await;
        if let Err(e) = result {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    async fn scenario(k: &Kubectl, ns: &str) {
        let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("k8s").join("shop");
        run(k, KubeOp::Apply { path: samples.to_string_lossy().into_owned(), namespace: Some(ns.into()) }).await;

        // The sample app comes up as one app, with the roles its pod spec gives.
        let app = wait_for(k, ns, "shop is up", |a| a.is_some_and(|a| a.status.phase == Phase::Up && a.workloads.len() == 3)).await.unwrap();
        let kube = app.kube.as_ref().unwrap();
        assert_eq!(kube.grouped_by, super::super::map::PART_OF);
        assert_eq!(container(&app, "web").role, Role::Main);
        assert_eq!((container(&app, "web/migrate").role, container(&app, "web/migrate").exit_code), (Role::Init, Some(0)));
        assert_eq!((container(&app, "web/log-shipper").role, container(&app, "web/log-shipper").state), (Role::Sidecar, Some(ContainerState::Running)));
        assert_eq!(container(&app, "web/metrics").sidecar_of.as_deref(), Some("web"));
        assert_eq!((container(&app, "seed").role, container(&app, "seed").state), (Role::Init, Some(ContainerState::Exited)));
        let db = container(&app, "db");
        assert_eq!((db.mounts[0].kind, db.mounts[0].source.as_deref()), (MountKind::Volume, Some("data-db-0")));
        assert_eq!(kube.claims.iter().map(|c| (c.name.as_str(), c.phase.as_deref())).collect::<Vec<_>>(), [("data-db-0", Some("Bound"))]);
        let mut services: Vec<&str> = kube.services.iter().map(|s| s.name.as_str()).collect();
        services.sort();
        assert_eq!(services, ["db", "web"]);
        assert_eq!(kube.services.iter().find(|s| s.name == "web").unwrap().ports[0].target_port, Some(80));

        // The admin context may do everything; checks run per action.
        let checks = [CanI { verb: "patch".into(), resource: "deployments.apps".into() }, CanI { verb: "create".into(), resource: "pods/exec".into() }];
        assert!(actions::can_i(k, ns, &checks).await.unwrap().iter().all(|a| a.allowed));

        let web = Target { kind: "Deployment".into(), name: "web".into() };
        run(k, KubeOp::Restart { namespace: ns.into(), workloads: vec![web.clone()] }).await;
        run(k, KubeOp::Scale { namespace: ns.into(), workload: web.clone(), replicas: 3 }).await;
        let app = wait_for(k, ns, "web has 3 ready replicas", |a| {
            a.is_some_and(|a| a.workloads.iter().any(|w| w.name == "web" && w.ready == Some(3) && w.pods.len() == 3))
        })
        .await
        .unwrap();
        assert_eq!(app.status.phase, Phase::Up);
        run(k, KubeOp::Scale { namespace: ns.into(), workload: web.clone(), replicas: 0 }).await;
        wait_for(k, ns, "web is scaled to 0", |a| a.is_some_and(|a| a.workloads.iter().any(|w| w.name == "web" && w.pods.is_empty()))).await;
        run(k, KubeOp::Scale { namespace: ns.into(), workload: web, replicas: 1 }).await;

        // A pod no node can hold: the scheduler's Warning event explains the app's state.
        let big = format!(
            "apiVersion: v1\nkind: Pod\nmetadata:\n  name: big\n  namespace: {ns}\n  labels:\n    app.kubernetes.io/part-of: shop\nspec:\n  containers:\n    - name: big\n      image: busybox:1.37\n      resources:\n        requests:\n          memory: 100Ti\n"
        );
        crate::engine::cli::run_with_input(&k.exe, &k.argv(["apply".to_string(), "-f".into(), "-".into()]), big.as_bytes(), crate::engine::QUERY_TIMEOUT)
            .await
            .unwrap();
        let app = wait_for(k, ns, "the scheduler explains big", |a| {
            a.is_some_and(|a| a.status.detail.as_deref().is_some_and(|d| d.starts_with("big can't be scheduled")))
        })
        .await
        .unwrap();
        eprintln!("detail: {:?}", app.status.detail);
        assert!(app.kube.as_ref().unwrap().events.iter().any(|e| e.reason == "FailedScheduling" && e.object_name == "big"));
        assert_eq!(container(&app, "big").reason.as_deref(), Some("Unschedulable"));

        // An account that may only read pods and Services: denials come back as the API server said them.
        let role = format!(
            "apiVersion: v1\nkind: ServiceAccount\nmetadata:\n  name: viewer\n  namespace: {ns}\n---\napiVersion: rbac.authorization.k8s.io/v1\nkind: Role\nmetadata:\n  name: pod-reader\n  namespace: {ns}\nrules:\n  - apiGroups: [\"\"]\n    resources: [\"pods\", \"services\"]\n    verbs: [\"get\", \"list\"]\n---\napiVersion: rbac.authorization.k8s.io/v1\nkind: RoleBinding\nmetadata:\n  name: viewer\n  namespace: {ns}\nsubjects:\n  - kind: ServiceAccount\n    name: viewer\n    namespace: {ns}\nroleRef:\n  apiGroup: rbac.authorization.k8s.io\n  kind: Role\n  name: pod-reader\n"
        );
        crate::engine::cli::run_with_input(&k.exe, &k.argv(["apply".to_string(), "-f".into(), "-".into()]), role.as_bytes(), crate::engine::QUERY_TIMEOUT)
            .await
            .unwrap();
        let mut viewer = k.clone();
        viewer.global.push(format!("--as=system:serviceaccount:{ns}:viewer"));
        let seen = discover(&viewer, Some(ns), &[]).await.unwrap();
        eprintln!("viewer sees {} apps; denied: {:#?}", seen.apps.len(), seen.warnings);
        assert!(seen.warnings.iter().any(|w| w.starts_with("deployments.apps is forbidden: User \"system:serviceaccount:")), "{:?}", seen.warnings);
        let denied = actions::can_i(&viewer, ns, &checks[..1]).await.unwrap();
        assert!(!denied[0].allowed);
        eprintln!("can-i: {:?}", denied[0].reason);
        let error = actions::run(
            &viewer,
            &KubeOp::Restart { namespace: ns.into(), workloads: vec![Target { kind: "Deployment".into(), name: "web".into() }] },
            &CancellationToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap_err();
        eprintln!("restart as viewer: {error}");
        assert!(error.to_string().contains("forbidden"), "{error}");

        // Deleting the app's objects removes the app.
        let app = discover(k, Some(ns), &[]).await.unwrap().apps.into_iter().find(|a| a.name == "shop").unwrap();
        let mut objects: Vec<Target> =
            app.workloads.iter().map(|w| Target { kind: w.kind.clone().unwrap(), name: super::super::object_name(&w.name).into() }).collect();
        objects.extend(app.kube.as_ref().unwrap().services.iter().map(|s| Target { kind: "Service".into(), name: s.name.clone() }));
        run(k, KubeOp::Delete { namespace: ns.into(), objects }).await;
        wait_for(k, ns, "shop is gone", |a| a.is_none()).await;
    }

    /// The watch an app's page and the Apps page keep (`super::super::watch`): it comes up, stays
    /// quiet while nothing changes, and says so soon after a pod in its namespace does.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a throwaway cluster that runs containers: QUAYSIDE_TEST_KUBECTL, QUAYSIDE_TEST_KUBECONFIG and QUAYSIDE_TEST_CONTEXT"]
    async fn live_the_pods_watch_says_when_pods_change() {
        use super::super::watch::{self, AppsWatch};
        use std::sync::{Arc, Mutex};

        let k = kubectl();
        let ns = format!("qs-live-watch-{}", crate::engine::build::now_ms() % 1_000_000);
        k.run(["create".into(), "namespace".into(), ns.clone()], crate::engine::QUERY_TIMEOUT).await.unwrap();
        let heard: Arc<Mutex<Vec<(Instant, AppsWatch)>>> = Arc::default();
        let token = CancellationToken::new();
        let following = tokio::spawn({
            let (k, ns, token, heard) = (k.clone(), ns.clone(), token.clone(), heard.clone());
            async move {
                let mut tell = move |e: AppsWatch| heard.lock().unwrap().push((Instant::now(), e));
                watch::follow(&k, Some(&ns), &token, &mut tell).await
            }
        });
        let result = tokio::spawn({
            let (k, ns, heard) = (k.clone(), ns.clone(), heard.clone());
            async move { watch_scenario(&k, &ns, &heard).await }
        })
        .await;
        token.cancel();
        let ended = following.await;
        let _ = k.run(["delete".into(), "namespace".into(), ns.clone(), "--wait=false".into()], crate::engine::QUERY_TIMEOUT).await;
        if let Err(e) = result {
            std::panic::resume_unwind(e.into_panic());
        }
        assert!(matches!(ended, Ok(Ok(()))), "cancelling ends the watch: {ended:?}");
    }

    async fn watch_scenario(k: &Kubectl, ns: &str, heard: &std::sync::Mutex<Vec<(Instant, super::super::watch::AppsWatch)>>) {
        use super::super::watch::{AppsWatch, UP_AFTER};
        let seen = |kind: AppsWatch| heard.lock().unwrap().iter().find(|(_, e)| *e == kind).map(|(at, _)| *at);
        let started = Instant::now();
        while seen(AppsWatch::Watching).is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "the watch never came up: {:?}", heard.lock().unwrap());
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        eprintln!("watching after {:?}", started.elapsed());
        assert!(started.elapsed() >= UP_AFTER);
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(seen(AppsWatch::Changed), None, "nothing changed in an empty namespace");

        let created = Instant::now();
        k.run(
            ["-n".into(), ns.into(), "run".into(), "watched".into(), "--image=busybox:1.37".into(), "--restart=Never".into(), "--".into(), "sleep".into(), "300".into()],
            crate::engine::QUERY_TIMEOUT,
        )
        .await
        .unwrap();
        while seen(AppsWatch::Changed).is_none() {
            assert!(created.elapsed() < Duration::from_secs(30), "no change was heard: {:?}", heard.lock().unwrap());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let after = seen(AppsWatch::Changed).unwrap().saturating_duration_since(created);
        eprintln!("a new pod was heard {after:?} after kubectl run");
        assert!(after < Duration::from_secs(10), "{after:?}");
        assert_eq!(seen(AppsWatch::Lost), None, "{:?}", heard.lock().unwrap());
    }

    /// Logs, the `exec -it` terminal and port-forwards need real containers, which kwok doesn't run.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a throwaway cluster that runs containers: QUAYSIDE_TEST_KUBECTL, QUAYSIDE_TEST_KUBECONFIG and QUAYSIDE_TEST_CONTEXT"]
    async fn live_logs_terminal_and_port_forward() {
        let k = kubectl();
        let ns = format!("qs-live-io-{}", crate::engine::build::now_ms() % 1_000_000);
        let manifest = format!(
            "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: {ns}\n---\napiVersion: v1\nkind: Pod\nmetadata:\n  name: hello\n  namespace: {ns}\n  labels:\n    app: hello\nspec:\n  containers:\n    - name: hello\n      image: busybox:1.37\n      command: [\"sh\", \"-c\", \"mkdir -p /www && echo hello-from-pod > /www/index.html && for i in 1 2 3; do echo line-$i; done && exec httpd -f -p 8080 -h /www\"]\n      ports:\n        - containerPort: 8080\n      readinessProbe:\n        tcpSocket:\n          port: 8080\n---\napiVersion: v1\nkind: Service\nmetadata:\n  name: hello\n  namespace: {ns}\nspec:\n  selector:\n    app: hello\n  ports:\n    - port: 80\n      targetPort: 8080\n"
        );
        crate::engine::cli::run_with_input(&k.exe, &k.argv(["apply".to_string(), "-f".into(), "-".into()]), manifest.as_bytes(), crate::engine::QUERY_TIMEOUT)
            .await
            .unwrap();
        let result = tokio::spawn({
            let (k, ns) = (k.clone(), ns.clone());
            async move { io_scenario(&k, &ns).await }
        })
        .await;
        let _ = k.run(["delete".into(), "namespace".into(), ns.clone(), "--wait=false".into()], crate::engine::QUERY_TIMEOUT).await;
        if let Err(e) = result {
            std::panic::resume_unwind(e.into_panic());
        }
    }

    async fn io_scenario(k: &Kubectl, ns: &str) {
        k.run(["wait".into(), "--for=condition=Ready".into(), "pod/hello".into(), "-n".into(), ns.into(), "--timeout=180s".into()], Duration::from_secs(200))
            .await
            .unwrap();

        let lines = actions::recent_logs(k, ns, "hello", "hello", 10).await.unwrap();
        eprintln!("{lines:?}");
        assert_eq!(lines.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), ["line-1", "line-2", "line-3"]);
        assert!(lines.iter().all(|(stamp, _)| !stamp.is_empty()), "every line has its timestamp");

        let argv = k.argv(actions::terminal_args(ns, "hello", "hello").unwrap());
        let (output, code) = crate::live::drive_shell(k.exe.clone(), argv).await;
        assert!(output.contains("marker-42"), "{output}");
        assert!(output.contains("30 100"), "the shell sees the terminal size: {output}");
        assert_eq!(code, Some(7), "{output}");

        let forwards = actions::Forwards::default();
        let forward = forwards.start(k, ns, "service/hello", 80, None).await.unwrap();
        let port = forward.local_port.expect("kubectl picked a port");
        let (status, body) = crate::live::http_get(&format!("http://127.0.0.1:{port}/"), Duration::from_secs(20)).await;
        assert_eq!((status, body.trim()), (200, "hello-from-pod"));
        assert!(forwards.stop(&forward.id));
        assert!(forwards.list().is_empty());
    }
}
