use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

use super::{
    kube::{AppPods, Documents, instance, pod_event, problem, since_text, stamp_ns, time_ns, watch_args},
    runner::{
        Counter, Covered, Follower, KubeWatch, NO_CONTEXT, Pending, Reader, Runtime, Target, Where, add_kube_follower, count_entries, dry_run, firing_of, plan,
        quiet_firings, reconcile_kube, set_kube_problem, set_rules, stop_everything,
    },
    webhook::{self, deliver},
    *,
};
use crate::{
    engine::{
        logs::Level,
        model::{Container, ContainerState, DevLabels, PodOf},
    },
    http::{
        Config, Purpose,
        settings::{Locks, Mode, NetworkSettings},
    },
    insights::{InsightKind, Observed, Severity, SubjectKind},
    kube::objects::{ContainerStatus, Objects, Pod},
};

const MIN: i64 = 60_000;

fn container(id: &str, name: &str, app: Option<&str>, service: Option<&str>, state: ContainerState) -> Container {
    Container {
        id: id.into(),
        name: name.into(),
        image: "img".into(),
        command: None,
        state,
        health: None,
        status: String::new(),
        created_at: None,
        ports: Vec::new(),
        compose_project: app.map(str::to_string),
        compose_service: service.map(str::to_string),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

/// A container VS Code or the Dev Container CLI made for a folder.
fn dev_container(id: &str, name: &str, folder: &str, config: Option<&str>, app: Option<(&str, &str)>) -> Container {
    Container {
        devcontainer: Some(DevLabels { folder: folder.into(), config: config.map(str::to_string) }),
        ..container(id, name, app.map(|a| a.0), app.map(|a| a.1), ContainerState::Running)
    }
}

fn rule(id: &str, scope: Scope, query: &str, when: When, enabled: bool) -> Rule {
    Rule { id: id.into(), name: format!("Rule {id}"), scope, query: query.into(), when, webhook: None, enabled, created_ms: 0 }
}

fn draft(query: &str, when: When) -> Draft {
    Draft { id: None, name: "API errors".into(), scope: Scope::app("shop"), query: query.into(), when, enabled: true, webhook: WebhookChange::None }
}

fn covered(rule: &str, source: &str) -> Covered {
    Covered { rule: rule.into(), source: source.into() }
}

fn target(id: &str, name: &str, rules: &[(&str, &str)]) -> Target {
    Target { id: id.into(), name: name.into(), rules: rules.iter().map(|(r, s)| covered(r, s)).collect() }
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-logalerts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

const STOREFRONT: &str = r"C:\Users\dev\src\storefront";
const STOREFRONT_CONFIG: &str = r"C:\Users\dev\src\storefront\.devcontainer\devcontainer.json";

fn storefront() -> Scope {
    Scope::DevContainer {
        name: "storefront".into(),
        folder: STOREFRONT.into(),
        config: Some(STOREFRONT_CONFIG.into()),
        key: crate::devcontainers::key(STOREFRONT, Some(STOREFRONT_CONFIG)),
    }
}

const PAYMENTS: &str = "k8s/payments/payments";

// ───────────── Counting ─────────────

#[test]
fn a_rule_fires_at_its_count_within_its_window_then_waits_it_out() {
    let when = When::AtLeast { count: 3, minutes: 5 };
    let mut c = Counter::default();
    assert_eq!(c.on_match(when, 0, None), None);
    assert_eq!(c.on_match(when, MIN, None), None);
    // The first match has left the window by the time the third arrives.
    assert_eq!(c.on_match(when, 5 * MIN + 1, None), None);
    assert_eq!(c.on_match(when, 5 * MIN + 2, Some("boom".into())), Some(3));
    // It waits out its window before it can fire again, however much matches.
    for i in 0..10 {
        assert_eq!(c.on_match(when, 6 * MIN + i, Some(format!("line {i}"))), None);
    }
    assert_eq!(c.on_match(when, 10 * MIN + 3, None), Some(4), "then the matches still in its window count");
    assert_eq!(c.sample.iter().map(String::as_str).collect::<Vec<_>>(), ["line 5", "line 6", "line 7", "line 8", "line 9"], "the last five lines");
}

#[test]
fn a_quiet_rule_fires_once_per_quiet_stretch() {
    let when = When::None { minutes: 10 };
    let mut c = Counter::default();
    c.start(0);
    assert!(!c.quiet(when, 9 * MIN));
    assert!(c.quiet(when, 10 * MIN));
    assert!(!c.quiet(when, 20 * MIN), "once for each stretch");
    assert_eq!(c.on_match(when, 21 * MIN, None), None, "a quiet rule never fires on a match");
    assert!(!c.quiet(when, 30 * MIN));
    assert!(c.quiet(when, 31 * MIN));
    assert!(!Counter::default().quiet(When::AtLeast { count: 1, minutes: 1 }, 99 * MIN));
}

#[test]
fn a_preview_says_how_often_a_rule_would_have_fired() {
    let at = |m: i64| m * MIN;
    let busy = dry_run(When::AtLeast { count: 2, minutes: 5 }, &[at(0), at(1), at(2), at(3), at(10), at(20), at(21)], Some((at(0), at(30))));
    assert_eq!((busy.firings.as_slice(), busy.count, busy.matches), ([at(1), at(21)].as_slice(), 2, 7));
    let quiet = dry_run(When::None { minutes: 5 }, &[at(1), at(3), at(12)], Some((at(0), at(20))));
    assert_eq!(quiet.firings, [at(8), at(17)]);
    let empty = dry_run(When::None { minutes: 5 }, &[], None);
    assert_eq!((empty.count, empty.from), (0, None));
}

// ───────────── What to follow on the engine ─────────────

#[test]
fn rules_follow_only_the_running_containers_they_name() {
    let rules = [
        rule("r1", Scope::app("shop"), "level>=error", When::AtLeast { count: 5, minutes: 5 }, true),
        rule("r2", Scope::container("aspire-dashboard"), "Unhandled", When::AtLeast { count: 1, minutes: 1 }, true),
        rule("r3", Scope::app("blog"), "boom", When::None { minutes: 10 }, false),
        rule("r4", Scope::container("shop-api-1"), "slow", When::AtLeast { count: 3, minutes: 1 }, true),
        // A Kubernetes app's rule follows its cluster, never a container on the engine.
        rule("r5", Scope::app(PAYMENTS), "boom", When::AtLeast { count: 1, minutes: 1 }, true),
    ];
    let containers = [
        container("a1", "shop-api-1", Some("shop"), Some("api"), ContainerState::Running),
        container("w1", "shop-worker-1", Some("shop"), Some("worker"), ContainerState::Exited),
        container("d1", "aspire-dashboard", None, None, ContainerState::Running),
        container("b1", "blog-web-1", Some("blog"), Some("web"), ContainerState::Running),
        container("o1", "other", None, None, ContainerState::Running),
        container("p1", "payments", None, None, ContainerState::Running),
    ];
    assert_eq!(
        plan(&rules, &containers, &HashMap::new()),
        [target("a1", "shop-api-1", &[("r1", "api"), ("r4", "api")]), target("d1", "aspire-dashboard", &[("r2", "aspire-dashboard")])],
        "stopped containers, disabled rules and containers no rule names are left alone"
    );
    assert!(plan(&[], &containers, &HashMap::new()).is_empty());
    assert!(plan(&rules[4..], &containers, &HashMap::new()).is_empty(), "only a Kubernetes rule: nothing on the engine is followed");
}

#[test]
fn a_dev_container_rule_follows_its_new_container_after_a_rebuild() {
    let rules = [
        rule("dev", storefront(), "level>=error", When::AtLeast { count: 1, minutes: 1 }, true),
        // Saved before rules named dev containers: it names the container, and stays a container rule.
        rule("old", Scope::container("vigorous_hopper"), "level>=error", When::AtLeast { count: 1, minutes: 1 }, true),
    ];
    // VS Code writes the folder with a lower-case drive letter.
    let config = Some(r"c:\Users\dev\src\storefront\.devcontainer\devcontainer.json");
    let before = [
        dev_container("old1", "vigorous_hopper", r"c:\Users\dev\src\storefront", config, None),
        dev_container("ml1", "focused_lamarr", r"c:\Users\dev\src\ml-lab", None, None),
    ];
    assert_eq!(plan(&rules, &before, &HashMap::new()), [target("old1", "vigorous_hopper", &[("dev", "vigorous_hopper"), ("old", "vigorous_hopper")])]);

    // Rebuild removes the container and makes a new one, named by the engine, with the same labels.
    let after =
        [dev_container("new1", "eloquent_lovelace", "c:/Users/dev/src/storefront", Some("c:/Users/dev/src/storefront/.devcontainer/devcontainer.json"), None)];
    assert_eq!(
        plan(&rules, &after, &HashMap::new()),
        [target("new1", "eloquent_lovelace", &[("dev", "eloquent_lovelace")])],
        "the old one isn't followed; the name rule stops"
    );
    // A container from before the CLI labeled the configuration is the folder's default one.
    let unlabeled = [dev_container("new2", "brave_hypatia", STOREFRONT, None, None)];
    assert_eq!(plan(&rules[..1], &unlabeled, &HashMap::new()), [target("new2", "brave_hypatia", &[("dev", "brave_hypatia")])]);
}

#[test]
fn a_compose_dev_container_rule_covers_every_container_in_its_project() {
    let folder = r"C:\Users\dev\src\inventory";
    let rules = [rule(
        "inv",
        Scope::DevContainer {
            name: "inventory".into(),
            folder: folder.into(),
            config: Some(format!(r"{folder}\.devcontainer\devcontainer.json")),
            key: String::new(),
        },
        "level>=error",
        When::AtLeast { count: 1, minutes: 1 },
        true,
    )];
    let containers = [
        dev_container("a1", "inventory_devcontainer-app-1", folder, None, Some(("inventory_devcontainer", "app"))),
        // Only the service VS Code opens is labeled.
        container("d1", "inventory_devcontainer-db-1", Some("inventory_devcontainer"), Some("db"), ContainerState::Running),
        container("s1", "shop-db-1", Some("shop"), Some("db"), ContainerState::Running),
    ];
    assert_eq!(
        plan(&rules, &containers, &HashMap::new()),
        [
            target("a1", "inventory_devcontainer-app-1", &[("inv", "inventory_devcontainer-app-1")]),
            target("d1", "inventory_devcontainer-db-1", &[("inv", "inventory_devcontainer-db-1")])
        ],
        "service: matches each container's name, as the dev container's Logs tab names them"
    );
}

fn podman_ps() -> (Vec<Container>, HashMap<String, PodOf>) {
    let ps = std::fs::read_to_string(crate::persist::fixtures::path("podman/ps-5.json")).unwrap();
    crate::engine::listed_containers(EngineKind::Podman, &ps)
}

#[test]
fn podman_says_which_pod_each_container_is_in() {
    let (containers, pods) = podman_ps();
    let of = |id: &str| pods.iter().find(|(k, _)| k.starts_with(id)).map(|(_, p)| p.clone());
    assert_eq!(pods.len(), 3, "the container outside a pod isn't listed");
    assert_eq!(of("5a4f3e2d"), Some(PodOf { pod: "shop".into(), infra: false }));
    assert_eq!(of("3f5d2c1b"), Some(PodOf { pod: "shop".into(), infra: false }));
    assert_eq!(of("9e8d7c6b"), Some(PodOf { pod: "shop".into(), infra: true }));
    assert_eq!(of("c0ffee12"), None);
    assert_eq!(containers.len(), 4, "the same listing still reads every container");
    assert!(crate::engine::listed_containers(EngineKind::Docker, "").1.is_empty(), "only Podman has pods");
}

#[test]
fn a_pod_rule_follows_every_running_container_in_the_pod_and_one_that_joins() {
    let (containers, mut pods) = podman_ps();
    let rules = [rule("pod", Scope::Pod { name: "shop".into() }, "service:shop-web level>=error", When::AtLeast { count: 1, minutes: 1 }, true)];
    let web = "5a4f3e2d1c0b9a8f7e6d5c4b3a2f1e0d9c8b7a6f5e4d3c2b1a0f9e8d7c6b5a4f";
    assert_eq!(plan(&rules, &containers, &pods), [target(web, "shop-web", &[("pod", "shop-web")])], "not the exited one, nor the infra container");

    // `podman pod create` from containers puts copies of them in the pod; the next listing says so.
    let cache = "c0ffee1234567890c0ffee1234567890c0ffee1234567890c0ffee1234567890";
    pods.insert(cache.into(), PodOf { pod: "shop".into(), infra: false });
    let joined = plan(&rules, &containers, &pods);
    assert_eq!(joined.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["shop-web", "cache"]);
    assert!(plan(&[rule("other", Scope::Pod { name: "ledger".into() }, "x", When::AtLeast { count: 1, minutes: 1 }, true)], &containers, &pods).is_empty());
}

#[test]
fn a_follow_reads_entries_with_their_traces() {
    let mut reader = Reader::default();
    reader.push(false, "2026-12-21T16:29:50.000000000Z ERROR Request failed");
    reader.push(false, "2026-12-21T16:29:50.000100000Z java.lang.NullPointerException: boom");
    reader.push(false, "2026-12-21T16:29:50.000200000Z \tat com.shop.Api.handle(Api.java:42)");
    reader.push(true, "2026-12-21T16:29:51.000000000Z level=warn msg=slow duration_ms=812");
    let done = reader.tick();
    assert_eq!(done.len(), 2);
    let (head, more) = done.iter().find(|(l, _)| l.stream == "stdout").unwrap();
    assert_eq!((head.level, more.len()), (Some(Level::Error), 2));
    assert!(reader.tick().is_empty(), "each entry once");
    reader.push(false, "2026-12-21T16:29:52.000000000Z INFO done");
    assert_eq!(reader.finish().len(), 1);
}

// ───────────── Kubernetes apps ─────────────

fn k8s_fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path(&format!("k8s/{name}"))).unwrap()).unwrap()
}

/// When following began in the tests: after everything in the fixtures' listing happened.
fn following_began() -> i128 {
    time_ns("2026-12-21T16:30:00Z").unwrap()
}

fn shop_pods() -> AppPods {
    let mut pods = AppPods::new(following_began());
    pods.listed(&Objects::from_list(&k8s_fixture("shop.json")), "shop", "shop");
    pods
}

/// Starts what the plan asks, as the app's loop does, with made-up serials.
fn start_all(pods: &mut AppPods, now: Instant) -> Vec<String> {
    let (starts, _) = pods.plan(now);
    for (i, s) in starts.iter().enumerate() {
        pods.started(&s.key, Some(100 + i as u64), now);
    }
    starts.into_iter().map(|s| s.key).collect()
}

#[test]
fn a_kubernetes_app_follows_each_running_container_of_its_pods() {
    let mut pods = shop_pods();
    assert_eq!(pods.members.selector.as_deref(), Some("app.kubernetes.io/part-of=shop"), "every pod of the app carries its label");
    assert_eq!(
        watch_args("shop", pods.members.selector.as_deref()).unwrap(),
        ["-n", "shop", "get", "pods", "-l", "app.kubernetes.io/part-of=shop", "--watch", "--output-watch-events", "-o", "json"]
    );
    let (starts, stops) = pods.plan(Instant::now());
    assert!(stops.is_empty());
    assert_eq!(
        starts.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        [
            "db-0/postgres",
            "web-7d9f8c6b5-p9m3z/log-shipper",
            "web-7d9f8c6b5-p9m3z/metrics",
            "web-7d9f8c6b5-p9m3z/web",
            "web-7d9f8c6b5-x2k4q/log-shipper",
            "web-7d9f8c6b5-x2k4q/metrics",
            "web-7d9f8c6b5-x2k4q/web",
        ],
        "init steps and the seed Job finished before following began, so they aren't read"
    );
    assert!(starts.iter().all(|s| s.floor_ns == following_began()), "lines from before following began aren't counted");
    assert_eq!(since_text(starts[0].floor_ns), "2026-12-21T16:30:00Z");
    assert!(pods.plan(Instant::now()).0.is_empty(), "each once");
}

#[test]
fn a_kubernetes_app_leaves_another_apps_pods_in_its_namespace_alone() {
    let mut list = k8s_fixture("shop.json");
    let mut cache = list["items"].as_array().unwrap().iter().find(|i| i["metadata"]["name"] == "db-0").unwrap().clone();
    cache["metadata"]["name"] = json!("cache-0");
    cache["metadata"]["labels"] = json!({ "app.kubernetes.io/part-of": "cache" });
    cache["metadata"]["ownerReferences"] = json!([]);
    list["items"].as_array_mut().unwrap().push(cache);
    let mut pods = AppPods::new(following_began());
    pods.listed(&Objects::from_list(&list), "shop", "shop");
    let keys = start_all(&mut pods, Instant::now());
    assert!(!keys.iter().any(|k| k.starts_with("cache-0/")), "{keys:?}");
    assert_eq!(keys.len(), 7);
    assert!(!pods.unplaced);
}

/// The documents `kubectl get pods --watch --output-watch-events -o json` printed for a rollout.
fn rollout() -> Vec<Value> {
    let text = std::fs::read_to_string(crate::persist::fixtures::path("k8s/watch-rollout.txt")).unwrap();
    let mut docs = Documents::default();
    // kubectl prints this when a namespace has no pods yet; it's no event.
    assert!(docs.push("No resources found in shop namespace.").is_none());
    text.lines().filter_map(|l| docs.push(l)).collect()
}

#[test]
fn a_rollout_replaces_the_pods_a_kubernetes_rule_follows() {
    let mut pods = shop_pods();
    let now = Instant::now();
    start_all(&mut pods, now);
    let events = rollout();
    assert_eq!(events.len(), 4);
    let mut steps = Vec::new();
    for e in &events {
        let (deleted, pod) = pod_event(e).unwrap();
        pods.update(deleted, pod);
        let (starts, stops) = pods.plan(now);
        for (i, s) in starts.iter().enumerate() {
            pods.started(&s.key, Some(200 + i as u64), now);
        }
        steps.push((starts.into_iter().map(|s| s.key).collect::<Vec<_>>(), stops));
    }
    assert_eq!(steps[0], (vec![], vec![]), "a pending pod has nothing to read yet");
    assert_eq!(
        steps[1].0,
        ["web-5b6c7d8e9f-k8s7d/log-shipper", "web-5b6c7d8e9f-k8s7d/metrics", "web-5b6c7d8e9f-k8s7d/migrate", "web-5b6c7d8e9f-k8s7d/web"],
        "the new pod's containers, and its init step, which ran after following began"
    );
    assert_eq!(steps[2], (vec![], vec![]), "a terminating pod is still read until it's gone");
    let mut stopped = steps[3].1.clone();
    stopped.sort();
    assert_eq!(stopped, ["web-7d9f8c6b5-x2k4q/log-shipper", "web-7d9f8c6b5-x2k4q/metrics", "web-7d9f8c6b5-x2k4q/web"]);
    assert!(!pods.unplaced, "the new ReplicaSet is the Deployment's, by its pod-template-hash, without another listing");
}

/// A pod of the payments app's worker Deployment, with its worker container's status.
fn worker_pod(status: Value) -> Pod {
    serde_json::from_value(json!({
        "metadata": {
            "name": "worker-6c8d9e7f5-m4n5b",
            "namespace": "payments",
            "labels": { "app.kubernetes.io/part-of": "payments", "pod-template-hash": "6c8d9e7f5" },
            "ownerReferences": [{ "kind": "ReplicaSet", "name": "worker-6c8d9e7f5", "controller": true }]
        },
        "spec": { "containers": [{ "name": "worker", "image": "python:3.12-slim" }] },
        "status": { "phase": "Running", "containerStatuses": [status] }
    }))
    .unwrap()
}

fn payments_listing() -> Objects {
    Objects::from_list(&json!({ "items": payments_items() }))
}

fn worker_status(state: Value, last: Value, id: &str, restarts: u32) -> Value {
    json!({ "name": "worker", "ready": false, "restartCount": restarts, "containerID": id, "state": state, "lastState": last })
}

#[test]
fn a_crash_looping_container_is_read_once_per_run() {
    let mut pods = AppPods::new(following_began());
    pods.listed(&payments_listing(), "payments", "payments");
    let key = "worker-6c8d9e7f5-m4n5b/worker";
    let now = Instant::now();
    let first = "containerd://a1";
    pods.update(false, worker_pod(worker_status(json!({ "running": { "startedAt": "2026-12-21T16:31:00Z" } }), json!({}), first, 6)));
    assert_eq!(start_all(&mut pods, now), [key]);
    // It ran out of memory: kubectl's follow ends with it, having read up to its last line.
    let last_line = time_ns("2026-12-21T16:31:02.5Z").unwrap();
    pods.ended(key, 100, last_line, false, now);
    let crashed = |id: &str, finished: &str| json!({ "terminated": { "containerID": id, "exitCode": 137, "reason": "OOMKilled", "finishedAt": finished } });
    pods.update(false, worker_pod(worker_status(json!({ "waiting": { "reason": "CrashLoopBackOff" } }), crashed(first, "2026-12-21T16:31:03Z"), first, 7)));
    assert!(pods.plan(now + Duration::from_secs(5)).0.is_empty(), "the run it read isn't read again");

    // The next run crashed before the watch saw it running: kubectl serves its lines once.
    let second = "containerd://b2";
    pods.update(false, worker_pod(worker_status(json!({ "waiting": { "reason": "CrashLoopBackOff" } }), crashed(second, "2026-12-21T16:31:20Z"), second, 8)));
    let (starts, _) = pods.plan(now + Duration::from_secs(6));
    assert_eq!(starts.iter().map(|s| (s.key.as_str(), s.floor_ns)).collect::<Vec<_>>(), [(key, last_line + 1)], "from just after the last line counted");
    assert!(pods.reading(key));
}

#[test]
fn a_follow_that_fails_while_its_container_runs_is_tried_again_later() {
    let mut pods = AppPods::new(following_began());
    pods.listed(&payments_listing(), "payments", "payments");
    let key = "worker-6c8d9e7f5-m4n5b/worker";
    pods.update(false, worker_pod(worker_status(json!({ "running": { "startedAt": "2026-12-21T16:31:00Z" } }), json!({}), "containerd://a1", 0)));
    let now = Instant::now();
    start_all(&mut pods, now);
    let seen = time_ns("2026-12-21T16:32:00Z").unwrap();
    pods.ended(key, 100, seen, true, now);
    assert!(pods.plan(now + Duration::from_secs(9)).0.is_empty(), "not straight away");
    assert_eq!(pods.next_due(), Some(now + Duration::from_secs(10)));
    let (again, _) = pods.plan(now + Duration::from_secs(10));
    assert_eq!(again.iter().map(|s| (s.key.as_str(), s.floor_ns)).collect::<Vec<_>>(), [(key, seen + 1)], "it carries on after the lines it counted");
    pods.started(key, Some(101), now);
    pods.ended(key, 101, seen, true, now);
    assert_eq!(pods.next_due(), Some(now + Duration::from_secs(20)), "the pause grows while it keeps failing");
    // A follow that the app's loop no longer owns says nothing.
    pods.ended(key, 7, seen, true, now);
}

#[test]
fn a_pod_of_a_new_workload_takes_another_listing() {
    let mut pods = AppPods::new(following_began());
    pods.listed(&payments_listing(), "payments", "payments");
    let migrate = json!({
        "kind": "Pod",
        "metadata": { "name": "migrate-x7k2p", "namespace": "payments", "labels": { "app.kubernetes.io/part-of": "payments" }, "ownerReferences": [{ "kind": "Job", "name": "migrate", "controller": true }] },
        "spec": { "containers": [{ "name": "migrate" }] },
        "status": { "phase": "Running", "containerStatuses": [{ "name": "migrate", "containerID": "containerd://c3", "state": { "running": {} }, "lastState": {} }] }
    });
    pods.update(false, serde_json::from_value(migrate.clone()).unwrap());
    assert!(pods.plan(Instant::now()).0.is_empty());
    assert!(pods.unplaced, "its Job wasn't in the listing");
    let job = json!({
        "kind": "Job",
        "metadata": { "name": "migrate", "namespace": "payments", "labels": { "app.kubernetes.io/part-of": "payments" } },
        "spec": { "template": { "metadata": { "labels": { "app.kubernetes.io/part-of": "payments" } }, "spec": { "containers": [{ "name": "migrate" }] } } }
    });
    let mut items = payments_items();
    items.extend([job, migrate]);
    pods.listed(&Objects::from_list(&json!({ "items": items })), "payments", "payments");
    let (starts, _) = pods.plan(Instant::now());
    assert_eq!(starts.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["migrate-x7k2p/migrate"]);
    assert!(!pods.unplaced);
}

/// The payments app as a listing has it: its worker Deployment.
fn payments_items() -> Vec<Value> {
    vec![json!({
        "kind": "Deployment",
        "metadata": { "name": "worker", "namespace": "payments", "labels": { "app.kubernetes.io/part-of": "payments" } },
        "spec": { "replicas": 1, "template": { "metadata": { "labels": { "app.kubernetes.io/part-of": "payments" } }, "spec": { "containers": [{ "name": "worker" }] } } }
    })]
}

#[test]
fn a_container_instance_is_the_one_kubectl_serves() {
    let status = |v: Value| -> ContainerStatus { serde_json::from_value(v).unwrap() };
    let running = status(json!({ "name": "web", "containerID": "containerd://1", "state": { "running": {} } }));
    assert_eq!(instance(&running).map(|i| (i.id, i.running)), Some(("containerd://1".into(), true)));
    let backoff = status(
        json!({ "name": "web", "state": { "waiting": { "reason": "CrashLoopBackOff" } }, "lastState": { "terminated": { "containerID": "containerd://0", "finishedAt": "2026-12-21T16:31:03Z" } } }),
    );
    assert_eq!(instance(&backoff).map(|i| (i.id, i.running, i.ended_ns)), Some(("containerd://0".into(), false, time_ns("2026-12-21T16:31:03Z"))));
    let pulling = status(json!({ "name": "web", "state": { "waiting": { "reason": "ImagePullBackOff" } } }));
    assert_eq!(instance(&pulling), None, "nothing to read yet");
    assert_eq!(stamp_ns("2026-12-21T16:30:01.123456789Z GET / 200"), Some(following_began() + 1_123_456_789));
    assert_eq!(stamp_ns("no time here"), None);
}

/// A runtime with these rules and a watch for the payments app, as reconciling leaves it.
fn runtime_with(rules: Vec<Rule>) -> Runtime {
    let mut rt = Runtime::default();
    set_rules(&mut rt, rules);
    rt.kube.insert(PAYMENTS.into(), KubeWatch { context: Some("kind-quayside".into()), token: CancellationToken::new(), serial: 7, problem: None });
    rt
}

#[test]
fn an_unreachable_cluster_stops_following_and_holds_quiet_rules() {
    let quiet = rule("quiet", Scope::app(PAYMENTS), "heartbeat", When::None { minutes: 5 }, true);
    let mut rt = runtime_with(vec![quiet]);
    let key = format!("{PAYMENTS}/api-5f6d7c8b9-q7w8e/api");
    assert!(add_kube_follower(&mut rt, PAYMENTS, 7, &key, "api-5f6d7c8b9-q7w8e", "api").is_some());
    assert!(add_kube_follower(&mut rt, PAYMENTS, 8, &key, "api-5f6d7c8b9-q7w8e", "api").is_none(), "only the app's watch now");
    let status = |rt: &Runtime| rt.status.get("quiet").cloned().unwrap();
    assert_eq!((status(&rt).following, status(&rt).context.as_deref()), (vec!["api-5f6d7c8b9-q7w8e/api".to_string()], Some("kind-quayside")));

    let refused = EngineError::Command {
        message:
            "Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it."
                .into(),
        detail: None,
    };
    assert!(set_kube_problem(&mut rt, PAYMENTS, 7, Some(problem(&refused))));
    assert_eq!(
        status(&rt).problem.as_deref(),
        Some(
            "Can't reach the cluster: Unable to connect to the server: dial tcp 127.0.0.1:43521: connectex: No connection could be made because the target machine actively refused it."
        )
    );
    assert!(status(&rt).following.is_empty() && rt.followers.is_empty(), "nothing of the app's is followed");
    let now = logquery::now_ms();
    assert!(quiet_firings(&mut rt, now + 60 * MIN).is_empty(), "a quiet rule doesn't fire while the cluster can't be reached");
    assert!(add_kube_follower(&mut rt, PAYMENTS, 7, &key, "api-5f6d7c8b9-q7w8e", "api").is_none());

    // It answers again: following starts over, and the quiet clock with it.
    assert!(set_kube_problem(&mut rt, PAYMENTS, 7, None));
    assert!(!set_kube_problem(&mut rt, PAYMENTS, 7, None), "nothing changed");
    add_kube_follower(&mut rt, PAYMENTS, 7, &key, "api-5f6d7c8b9-q7w8e", "api").unwrap();
    let now = logquery::now_ms();
    assert!(quiet_firings(&mut rt, now + 4 * MIN).is_empty());
    let fired = quiet_firings(&mut rt, now + 6 * MIN);
    assert_eq!(fired.iter().map(|p| (p.rule.id.as_str(), p.at.is_none())).collect::<Vec<_>>(), [("quiet", true)], "an app's quiet rule speaks for the app");
    assert_eq!(problem(&EngineError::Timeout(30)), "Can't reach the cluster: kubectl didn't answer within 30 seconds.");
    assert!(
        problem(&EngineError::Command { message: "pods is forbidden: User \"dev\" cannot watch resource \"pods\"".into(), detail: None })
            .starts_with("This account can't watch")
    );
    stop_everything(&mut rt);
}

#[test]
fn kubernetes_rules_get_one_watch_per_app_in_the_chosen_context() {
    let on = |enabled| rule("k", Scope::app(PAYMENTS), "boom", When::AtLeast { count: 1, minutes: 1 }, enabled);
    let mut rt = Runtime::default();
    set_rules(&mut rt, vec![on(true), rule("k2", Scope::app(PAYMENTS), "level>=error", When::AtLeast { count: 1, minutes: 1 }, true)]);
    let (starts, changed) = reconcile_kube(&mut rt, Some("kind-quayside".into()));
    assert_eq!(
        (starts.iter().map(|s| (s.0.as_str(), s.2.as_str())).collect::<Vec<_>>(), changed),
        (vec![(PAYMENTS, "kind-quayside")], true),
        "one watch for both rules"
    );
    assert_eq!(reconcile_kube(&mut rt, Some("kind-quayside".into())).0.len(), 0, "and only one");
    let (moved, _) = reconcile_kube(&mut rt, Some("staging".into()));
    assert_eq!(moved.iter().map(|s| s.2.as_str()).collect::<Vec<_>>(), ["staging"], "a new context, a new watch");
    assert!(starts[0].1.1.is_cancelled(), "the old one stops");
    let (none, _) = reconcile_kube(&mut rt, None);
    assert!(none.is_empty());
    assert_eq!(rt.status["k"].problem.as_deref(), Some(NO_CONTEXT));
    set_rules(&mut rt, vec![on(false)]);
    reconcile_kube(&mut rt, Some("kind-quayside".into()));
    assert!(rt.kube.is_empty(), "no enabled rule, no watch");
    stop_everything(&mut rt);
}

// ───────────── Firing ─────────────

/// What a follow reads, as entries.
fn entries(lines: &[&str]) -> Vec<(crate::engine::logs::LogLine, Vec<String>)> {
    let mut reader = Reader::default();
    for l in lines {
        reader.push(false, l);
    }
    reader.finish()
}

fn follower(name: &str, pod: Option<&str>, kube: Option<&str>, rules: &[(&str, &str)], serial: u64) -> Follower {
    Follower {
        name: name.into(),
        pod: pod.map(str::to_string),
        kube: kube.map(str::to_string),
        token: CancellationToken::new(),
        rules: rules.iter().map(|(r, s)| covered(r, s)).collect(),
        serial,
    }
}

#[test]
fn each_kind_of_rule_fires_on_the_container_it_follows_with_its_own_source() {
    let once = When::AtLeast { count: 1, minutes: 1 };
    let mut rt = runtime_with(vec![
        rule("app", Scope::app("shop"), "service:api level>=error", once, true),
        rule("pod", Scope::Pod { name: "ledger".into() }, "service:ledger-api level>=error", once, true),
        rule("pod-db", Scope::Pod { name: "ledger".into() }, "service:ledger-db level>=error", once, true),
        rule("dev", storefront(), "level>=error", once, true),
        rule("kube", Scope::app(PAYMENTS), "MemoryError", once, true),
    ]);
    rt.engine = Some(EngineKind::Podman);
    let worker = format!("{PAYMENTS}/worker-6c8d9e7f5-m4n5b/worker");
    rt.followers.insert("c1".into(), follower("shop-api-1", None, None, &[("app", "api")], 1));
    rt.followers.insert("c2".into(), follower("ledger-api", None, None, &[("pod", "ledger-api"), ("pod-db", "ledger-api")], 2));
    rt.followers.insert("c3".into(), follower("eloquent_lovelace", None, None, &[("dev", "eloquent_lovelace")], 3));
    rt.followers.insert(worker.clone(), follower("worker", Some("worker-6c8d9e7f5-m4n5b"), Some(PAYMENTS), &[("kube", "worker")], 4));
    let now = logquery::now_ms();
    let error = ["2026-12-21T16:30:01Z ERROR payment failed", "2026-12-21T16:30:02Z MemoryError"];
    let mut fired: Vec<Pending> = Vec::new();
    for (key, serial) in [("c1", 1), ("c2", 2), ("c3", 3), (worker.as_str(), 4)] {
        fired.extend(count_entries(&mut rt, key, serial, &entries(&error), now));
    }
    assert!(count_entries(&mut rt, "c1", 99, &entries(&error), now).is_empty(), "an old follow of a container counts nothing");
    let at: Vec<(&str, Option<Where>)> = fired.iter().map(|p| (p.rule.id.as_str(), p.at.clone())).collect();
    let on = |key: &str, name: &str, pod: Option<&str>| Some(Where { key: key.into(), name: name.into(), pod: pod.map(str::to_string) });
    assert_eq!(
        at,
        [
            ("app", on("c1", "shop-api-1", None)),
            ("pod", on("c2", "ledger-api", None)),
            ("dev", on("c3", "eloquent_lovelace", None)),
            ("kube", on(&worker, "worker", Some("worker-6c8d9e7f5-m4n5b"))),
        ],
        "service: is the Compose service for an app's rule and the container's name for a pod's; ledger-db's rule saw none of its lines"
    );

    let kube = firing_of(&fired[3], 1_797_870_600_000, None, Some("kind-quayside".into()), Vec::new());
    assert_eq!(
        (kube.container.as_deref(), kube.container_id.as_deref(), kube.pod.as_deref(), kube.engine),
        (Some("worker"), None, Some("worker-6c8d9e7f5-m4n5b"), None)
    );
    assert_eq!(webhook::sentence(&kube), "Rule kube: 1 line matched MemoryError within 1 minute on worker in pod worker-6c8d9e7f5-m4n5b.");
    let pod = firing_of(&fired[1], 1_797_870_600_000, Some(EngineKind::Podman), None, Vec::new());
    assert_eq!((pod.container.as_deref(), pod.container_id.as_deref(), pod.pod.as_deref()), (Some("ledger-api"), Some("c2"), None));
    let quiet_pod = Firing { container: None, container_id: None, kind: FiringKind::None, ..pod.clone() };
    assert_eq!(webhook::sentence(&quiet_pod), "Rule pod: no line matched service:ledger-api level>=error for 1 minute on pod ledger.");
    let dev = Firing { container: None, kind: FiringKind::None, ..firing_of(&fired[2], 0, Some(EngineKind::Podman), None, Vec::new()) };
    assert_eq!(webhook::place(&dev), "the storefront dev container");
    stop_everything(&mut rt);
}

// ───────────── Rules ─────────────

#[test]
fn rules_are_checked_before_they_are_saved() {
    let when = When::AtLeast { count: 5, minutes: 5 };
    let ok = checked(&draft(" service:api level>=error ", when), "id".into(), 7).unwrap();
    assert_eq!((ok.query.as_str(), ok.created_ms, ok.enabled), ("service:api level>=error", 7, true));
    let refused = |d: Draft| checked(&d, "id".into(), 0).unwrap_err().to_string();
    assert_eq!(refused(Draft { name: "  ".into(), ..draft("x", when) }), "Name the rule.");
    assert!(refused(Draft { name: "x".repeat(81), ..draft("x", when) }).contains("up to 80"));
    assert_eq!(refused(draft(" ", when)), "Write the query the rule looks for.");
    assert!(refused(draft("level>=", when)).contains("Add a value after level>=."));
    assert!(refused(draft("boom @-15m", when)).contains("leave @ times out"));
    assert!(refused(draft("boom", When::AtLeast { count: 0, minutes: 5 })).contains("from 1 to 10000"));
    assert!(refused(draft("boom", When::AtLeast { count: 5, minutes: 0 })).contains("1 minute to 24 hours"));
    assert!(refused(draft("boom", When::None { minutes: 1441 })).contains("1 minute to 24 hours"));
    assert!(refused(Draft { scope: Scope::container(" "), ..draft("boom", when) }).contains("Give the app's or container's name"));

    // Kubernetes apps are covered now, named by their id.
    let kube = checked(&Draft { scope: Scope::app(" k8s/payments/payments "), ..draft("boom", when) }, "id".into(), 0).unwrap();
    assert_eq!(kube.scope, Scope::app(PAYMENTS));
    assert_eq!(refused(Draft { scope: Scope::app("k8s/payments"), ..draft("boom", when) }), "A Kubernetes app is named k8s/<namespace>/<name>.");
    assert!(refused(Draft { scope: Scope::app("k8s/-n/x"), ..draft("boom", when) }).contains("can't start with a hyphen"));

    // A dev container is named from its folder, whatever the window sent, and keyed as the Apps list keys it.
    let (folder, config) = (r"C:\src\ml-lab", r"C:\src\ml-lab\.devcontainer\python\devcontainer.json");
    let python = Scope::DevContainer { name: "anything".into(), folder: folder.into(), config: Some(config.into()), key: "made-up".into() };
    let saved = checked(&Draft { scope: python, ..draft("boom", when) }, "id".into(), 0).unwrap().scope;
    assert_eq!(saved.name(), "ml-lab (python)");
    assert!(matches!(&saved, Scope::DevContainer { key, .. } if *key == crate::devcontainers::key(folder, Some(config))), "{saved:?}");
    let pod = checked(&Draft { scope: Scope::Pod { name: " ledger ".into() }, ..draft("boom", when) }, "id".into(), 0).unwrap();
    assert_eq!(pod.scope, Scope::Pod { name: "ledger".into() });
    assert_eq!(
        refused(Draft { scope: Scope::DevContainer { name: "x".into(), folder: " ".into(), config: None, key: String::new() }, ..draft("boom", when) }),
        "Give the dev container's folder."
    );
}

#[tokio::test]
async fn rules_save_edit_toggle_and_remove() {
    let dir = temp("store");
    let when = When::AtLeast { count: 5, minutes: 5 };
    let first = save_draft(&dir, draft("level>=error", when)).await.unwrap();
    assert_eq!(first.id.len(), 16);
    let edited =
        save_draft(&dir, Draft { id: Some(first.id.clone()), name: "API failures".into(), ..draft("level>=warn", When::None { minutes: 10 }) }).await.unwrap();
    assert_eq!(
        (edited.id.as_str(), edited.created_ms, edited.name.as_str()),
        (first.id.as_str(), first.created_ms, "API failures"),
        "an edit keeps its id and age"
    );
    assert_eq!(load(&dir).rules.len(), 1);
    let kept = save_draft(&dir, Draft { id: Some(first.id.clone()), webhook: WebhookChange::Keep { lines: true }, ..draft("x", when) }).await.unwrap_err();
    assert!(kept.to_string().contains("no webhook to keep"));
    let gone = save_draft(&dir, Draft { id: Some("nope".into()), ..draft("x", when) }).await.unwrap_err();
    assert!(gone.to_string().contains("That rule is gone"));
    assert!(
        save_draft(&dir, Draft { webhook: WebhookChange::Set { url: "http://hooks.example.com/x".into(), lines: false }, ..draft("x", when) }).await.is_err()
    );

    toggle(&dir, &first.id, false).unwrap();
    assert!(!load(&dir).rules[0].enabled);
    remove(&dir, &first.id).await.unwrap();
    assert!(load(&dir).rules.is_empty());
    remove(&dir, &first.id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_shipped_rules_file_still_reads() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/log-alerts.json");
    assert_eq!(store.rules.len(), 2);
    let api = &store.rules[0];
    assert_eq!((api.when, api.webhook.as_ref().map(|w| w.host.as_str())), (When::AtLeast { count: 5, minutes: 5 }, Some("hooks.slack.com")));
    assert!(!store.rules[1].enabled);
    assert_eq!(store.rules[1].when, When::None { minutes: 10 });
    for r in &store.rules {
        let d = Draft {
            id: None,
            name: r.name.clone(),
            scope: r.scope.clone(),
            query: r.query.clone(),
            when: r.when,
            enabled: r.enabled,
            webhook: WebhookChange::None,
        };
        checked(&d, r.id.clone(), r.created_ms).unwrap_or_else(|e| panic!("{}: {e}", r.name));
    }
    let text = std::fs::read_to_string(crate::persist::fixtures::path("v0.12.0/log-alerts.json")).unwrap();
    assert!(!text.contains("https://"), "a webhook's address is never in the file");
    // It reads back as it was written: a rule saved before every log had rules is the same rule.
    let again: Value = serde_json::to_value(&store).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(again["rules"][0]["scope"], file["rules"][0]["scope"]);
}

#[test]
fn rules_of_every_kind_read_back() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/log-alerts-every-kind.json");
    let scopes: Vec<&Scope> = store.rules.iter().map(|r| &r.scope).collect();
    assert_eq!(scopes[0].kube_app(), Some(("payments", "payments")));
    assert_eq!(scopes[1], &Scope::Pod { name: "ledger".into() });
    assert_eq!(scopes[2], &storefront_as_labeled());
    for r in &store.rules {
        let d = Draft {
            id: None,
            name: r.name.clone(),
            scope: r.scope.clone(),
            query: r.query.clone(),
            when: r.when,
            enabled: r.enabled,
            webhook: WebhookChange::None,
        };
        assert_eq!(checked(&d, r.id.clone(), r.created_ms).map(|c| c.scope).unwrap_or_else(|e| panic!("{}: {e}", r.name)), r.scope);
    }
    let text = std::fs::read_to_string(crate::persist::fixtures::path("v0.12.0/log-alerts-every-kind.json")).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(serde_json::to_value(&store).unwrap()["rules"], file["rules"], "every field reads back as written");

    // A dev container's name and key are worked out again as the rules load, so a file without them still links to it.
    let dir = temp("every-kind");
    std::fs::create_dir_all(&dir).unwrap();
    let mut bare = file.clone();
    bare["rules"][2]["scope"].as_object_mut().unwrap().retain(|k, _| k != "key" && k != "name");
    bare["rules"][2]["scope"]["name"] = json!("");
    std::fs::write(dir.join(FILE), serde_json::to_string(&bare).unwrap()).unwrap();
    assert_eq!(load(&dir).rules[2].scope, storefront_as_labeled());
    let _ = std::fs::remove_dir_all(&dir);
}

fn storefront_as_labeled() -> Scope {
    Scope::DevContainer {
        name: "storefront".into(),
        folder: r"c:\Users\dev\src\storefront".into(),
        config: Some(r"c:\Users\dev\src\storefront\.devcontainer\devcontainer.json".into()),
        key: "5da946c42726".into(),
    }
}

// ───────────── Firings ─────────────

fn firing(kind: FiringKind) -> Firing {
    Firing {
        rule: "r1".into(),
        rule_name: "API errors".into(),
        at: 1_797_870_600_000,
        engine: Some(EngineKind::Docker),
        context: None,
        scope: Scope::app("shop"),
        container: Some("shop-api-1".into()),
        container_id: Some("a1b2c3d4e5f6".into()),
        pod: None,
        kind,
        matches: 7,
        minutes: 5,
        query: "level>=error".into(),
        lines: vec!["checkout failed: card_declined".into(), "POST /checkout 402 Authorization: Bearer [redacted]".into()],
        changes: vec!["7:24 AM: Recreated api with a new image, by you".into()],
    }
}

fn kube_firing() -> Firing {
    Firing {
        rule: "r9".into(),
        rule_name: "Worker crash".into(),
        engine: None,
        context: Some("kind-quayside".into()),
        scope: Scope::app(PAYMENTS),
        container: Some("worker".into()),
        container_id: None,
        pod: Some("worker-6c8d9e7f5-m4n5b".into()),
        matches: 3,
        query: "MemoryError".into(),
        changes: Vec::new(),
        ..firing(FiringKind::AtLeast)
    }
}

#[test]
fn a_firing_reads_as_one_sentence_and_sends_its_lines_only_when_asked() {
    let f = firing(FiringKind::AtLeast);
    assert_eq!(webhook::sentence(&f), "API errors: 7 lines matched level>=error within 5 minutes on shop-api-1.");
    let quiet = Firing { kind: FiringKind::None, matches: 0, container: None, ..firing(FiringKind::None) };
    assert_eq!(webhook::sentence(&quiet), "API errors: no line matched level>=error for 5 minutes on shop.");

    let mut r = rule("r1", Scope::app("shop"), "level>=error", When::AtLeast { count: 5, minutes: 5 }, true);
    r.webhook = Some(Webhook { host: "hooks.slack.com".into(), lines: false });
    let body = webhook::payload(&r, &f);
    assert_eq!(body["text"], webhook::sentence(&f));
    assert_eq!((body["app"].as_str(), body["container"].as_str(), body["matches"].as_u64()), (Some("shop"), Some("shop-api-1"), Some(7)));
    assert_eq!((body["engine"].as_str(), body["firedAt"].as_str()), (Some("docker"), Some("2026-12-21T16:30:00Z")));
    assert_eq!(body["rule"]["when"], "at least 5 matches in 5 minutes");
    assert!(body.get("lines").is_none(), "no lines unless the rule asks");
    r.webhook = Some(Webhook { host: "hooks.slack.com".into(), lines: true });
    assert_eq!(webhook::payload(&r, &f)["lines"], json!(f.lines));
    let test = webhook::test_payload(&r, false);
    assert_eq!((test["test"].as_bool(), test.get("lines").is_none()), (Some(true), true));
}

#[test]
fn a_webhook_says_where_each_kind_of_rule_fired() {
    let kube = kube_firing();
    let r = rule("r9", Scope::app(PAYMENTS), "MemoryError", When::AtLeast { count: 3, minutes: 5 }, true);
    let body = webhook::payload(&r, &kube);
    assert_eq!(body["text"], "Worker crash: 3 lines matched MemoryError within 5 minutes on worker in pod worker-6c8d9e7f5-m4n5b.");
    assert_eq!(
        (body["app"].as_str(), body["namespace"].as_str(), body["context"].as_str(), body["pod"].as_str(), body["container"].as_str()),
        (Some("payments"), Some("payments"), Some("kind-quayside"), Some("worker-6c8d9e7f5-m4n5b"), Some("worker"))
    );
    assert!(body.get("engine").is_none(), "a cluster isn't an engine");
    let pod = Firing { scope: Scope::Pod { name: "ledger".into() }, container: Some("ledger-api".into()), ..firing(FiringKind::AtLeast) };
    assert_eq!(webhook::payload(&r, &pod)["pod"], "ledger");
    let dev = Firing { scope: storefront(), ..firing(FiringKind::AtLeast) };
    let dev_body = webhook::payload(&r, &dev);
    assert_eq!((dev_body["devContainer"].as_str(), dev_body["folder"].as_str()), (Some("storefront"), Some(STOREFRONT)));
}

#[test]
fn a_fired_rule_is_an_insight_with_what_changed_around_then() {
    let now = 1_797_870_600_000u64 + 3 * 60_000;
    let gathered = crate::insights::Gathered { log_alerts: vec![firing(FiringKind::AtLeast)], ..Default::default() };
    let found = crate::insights::detect::detect(EngineKind::Docker, &Observed::default(), &gathered, now);
    let i = found.iter().find(|i| i.kind == InsightKind::LogAlert).expect("an insight");
    assert_eq!((i.severity, i.subject.kind, i.subject.name.as_str()), (Severity::Warning, SubjectKind::App, "shop"));
    assert_eq!(i.title, "API errors fired on shop-api-1");
    assert_eq!(i.detail, "7 lines matched level>=error within 5 minutes, 3 minutes ago.");
    assert!(i.evidence.contains(&"Changes around then:".to_string()));
    assert!(i.evidence.iter().any(|e| e.starts_with("Matched: POST /checkout")));
    match &i.action {
        Some(crate::insights::Action::Open { href, .. }) => assert_eq!(href, "/apps/shop?tab=logs&q=level%3E%3Derror"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_fired_rule_opens_the_logs_tab_it_was_made_on() {
    let now = 1_797_870_600_000u64 + 60_000;
    let dev = Firing { rule: "r2".into(), scope: storefront(), container: Some("eloquent_lovelace".into()), ..firing(FiringKind::AtLeast) };
    let pod = Firing { rule: "r3".into(), scope: Scope::Pod { name: "ledger".into() }, container: Some("ledger-api".into()), ..firing(FiringKind::AtLeast) };
    let gathered = crate::insights::Gathered { log_alerts: vec![kube_firing(), dev, pod], ..Default::default() };
    let found = crate::insights::detect::detect(EngineKind::Docker, &Observed::default(), &gathered, now);
    let href = |i: &crate::insights::Insight| match &i.action {
        Some(crate::insights::Action::Open { href, .. }) => href.clone(),
        other => panic!("{other:?}"),
    };
    let alerts: Vec<_> = found.iter().filter(|i| i.kind == InsightKind::LogAlert).collect();
    let kube = alerts.iter().find(|i| i.subject.id == PAYMENTS).unwrap();
    assert_eq!(
        (kube.subject.kind, kube.subject.name.as_str(), kube.title.as_str()),
        (SubjectKind::App, "payments", "Worker crash fired on worker in pod worker-6c8d9e7f5-m4n5b")
    );
    assert_eq!(href(kube), "/apps/k8s/payments/payments?tab=logs&q=MemoryError");
    let key = crate::devcontainers::key(STOREFRONT, Some(STOREFRONT_CONFIG));
    let dev = alerts.iter().find(|i| i.subject.name == "storefront").unwrap();
    assert_eq!(
        (dev.subject.kind, dev.subject.id.clone(), href(dev)),
        (SubjectKind::App, format!("devcontainer/{key}"), format!("/apps/devcontainer/{key}?tab=logs&q=level%3E%3Derror"))
    );
    let pod = alerts.iter().find(|i| i.subject.kind == SubjectKind::Pod).unwrap();
    assert_eq!((pod.subject.name.as_str(), href(pod)), ("ledger", "/pods/ledger?tab=logs&q=level%3E%3Derror".to_string()));
}

// ───────────── Webhooks ─────────────

#[test]
fn webhooks_are_called_over_https_only() {
    let url = webhook::check(" https://hooks.slack.com/services/T000/B000/XXXX ").unwrap();
    assert_eq!(webhook::host(&url), "hooks.slack.com");
    assert_eq!(webhook::host(&webhook::check("https://127.0.0.1:8443/hook").unwrap()), "127.0.0.1:8443");
    for bad in ["", "http://hooks.example.com/x", "ftp://example.com", "hooks.example.com/x", "https://exa mple.com", "https://"] {
        assert!(webhook::check(bad).is_err(), "{bad}");
    }
    assert!(webhook::check(&format!("https://example.com/{}", "a".repeat(2100))).is_err());
}

/// An HTTPS server on 127.0.0.1 that answers /hook with 204 and passes on what it was sent, and
/// sends /moved somewhere else over plain HTTP.
async fn webhook_server() -> (SocketAddr, Vec<u8>, mpsc::UnboundedReceiver<String>) {
    let (root, _, leaf, leaf_key) = crate::http::certs::tests::root_and_leaf("Quayside Test Root", "127.0.0.1");
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into();
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der().clone(), root.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, tx) = (acceptor.clone(), tx.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                let mut seen = Vec::new();
                let mut buf = [0u8; 8192];
                // Headers, then as much body as they say.
                loop {
                    let Ok(n) = tls.read(&mut buf).await else { return };
                    if n == 0 {
                        break;
                    }
                    seen.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if seen.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&seen).to_string();
                let answer = if request.starts_with("POST /moved") {
                    format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{addr}/plain\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                } else {
                    "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n".to_string()
                };
                let _ = tx.send(request);
                let _ = tls.write_all(answer.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (addr, root.der().to_vec(), rx)
}

#[tokio::test]
async fn a_webhook_gets_the_body_and_a_redirect_is_returned_not_followed() {
    let (addr, root, mut seen) = webhook_server().await;
    let settings = NetworkSettings { mode: Mode::Off, ..Default::default() };
    let config = Arc::new(Config::new(settings, None, Locks::default(), vec![root], None, &|_| None));
    let client = crate::http::client_for(Purpose::Webhook, &config).unwrap();
    let url = |path: &str| reqwest::Url::parse(&format!("https://{addr}{path}")).unwrap();

    let delivered = deliver(&client, &url("/hook"), &json!({ "text": "API errors fired" })).await;
    assert_eq!((delivered.ok, delivered.status, delivered.error.as_deref()), (true, Some(204), None));
    let request = seen.recv().await.unwrap();
    assert!(request.starts_with("POST /hook HTTP/1.1"), "{request}");
    assert!(request.contains(r#"{"text":"API errors fired"}"#), "{request}");

    let moved = deliver(&client, &url("/moved"), &json!({ "text": "x" })).await;
    assert_eq!((moved.ok, moved.status), (false, Some(307)));
    assert!(moved.error.unwrap().contains("Quayside calls only the address you gave"));
    seen.recv().await.unwrap();
    assert!(seen.try_recv().is_err(), "the redirect wasn't followed");

    // A webhook's path is its secret, so an error never names it.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let failed = deliver(&client, &reqwest::Url::parse(&format!("https://{closed}/services/T000/B000/SECRET")).unwrap(), &json!({})).await;
    let error = failed.error.unwrap();
    assert!(!failed.ok && !error.contains("SECRET") && error.contains(&closed.to_string()), "{error}");
}
