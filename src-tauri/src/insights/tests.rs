use super::*;
use crate::insights::{ObservedApp, ObservedEndpoint, ObservedPort, ObservedUsage, ReportFacts};

const NOW: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;

fn container(name: &str, state: &str, status: &str) -> ObservedContainer {
    ObservedContainer { id: format!("{name}-0123456789abcdef"), name: name.into(), image: "shop/api:1.2".into(), state: state.into(), status: status.into(), ..Default::default() }
}

fn with(containers: Vec<ObservedContainer>) -> Observed {
    Observed { containers, ..Default::default() }
}

fn run(engine: EngineKind, o: &Observed, g: &Gathered) -> Vec<Insight> {
    detect(engine, o, g, NOW)
}

fn kinds(list: &[Insight]) -> Vec<InsightKind> {
    list.iter().map(|i| i.kind).collect()
}

fn exits(id: &str, ages_ms: &[u64]) -> Vec<ExitEvent> {
    ages_ms.iter().map(|age| ExitEvent { id: id.into(), name: None, at_ms: NOW - age, oom: false }).collect()
}

fn inspected_as(id: &str, i: Inspected) -> Gathered {
    Gathered { inspected: [(id.to_string(), i)].into(), ..Default::default() }
}

// ───────────── Restart loops and crashes ─────────────

#[test]
fn three_unrequested_exits_in_ten_minutes_are_a_restart_loop() {
    let web = container("web", "running", "Up 4 seconds");
    let o = with(vec![web.clone()]);
    let g = Gathered { exits: exits(&web.id, &[MIN, 3 * MIN, 6 * MIN]), ..Default::default() };
    let found = run(EngineKind::Docker, &o, &g);
    assert_eq!(kinds(&found), [InsightKind::RestartLoop]);
    let i = &found[0];
    assert_eq!((i.id.as_str(), i.severity, i.subject.kind), ("restartLoop:web", Severity::Problem, SubjectKind::Container));
    assert!(i.detail.contains("exited 3 times in the last 10 minutes"), "{}", i.detail);
    assert_eq!(i.action, Some(Action::Open { href: format!("/containers/{}?tab=logs", web.id), label: "View Logs".into() }));

    let two = Gathered { exits: exits(&web.id, &[MIN, 2 * MIN]), ..Default::default() };
    assert!(run(EngineKind::Docker, &o, &two).is_empty(), "two exits aren't a loop yet");
    let old = Gathered { exits: exits(&web.id, &[11 * MIN, 12 * MIN, 13 * MIN]), ..Default::default() };
    assert!(run(EngineKind::Docker, &o, &old).is_empty(), "exits outside the window don't count");
}

#[test]
fn restart_counts_need_a_recent_start_and_engines_without_counts_rely_on_state() {
    let api = container("api", "restarting", "Restarting (1) 5 seconds ago");
    let o = with(vec![api.clone()]);
    let looping = inspected_as(&api.id, Inspected { restart_count: Some(5), restart_policy: Some("always".into()), exit_code: Some(1), ..Default::default() });
    let found = run(EngineKind::Podman, &o, &looping);
    assert_eq!(kinds(&found), [InsightKind::RestartLoop]);
    assert!(found[0].evidence.iter().any(|e| e == "Restart policy: always"));
    assert!(found[0].detail.contains("exit code 1 (an error in the application itself)"), "{}", found[0].detail);

    let once = inspected_as(&api.id, Inspected { restart_count: Some(1), ..Default::default() });
    assert!(run(EngineKind::Docker, &o, &once).is_empty(), "one restart isn't a loop");

    // A running container restarted many times long ago isn't looping now.
    let calm = container("calm", "running", "Up 3 days");
    let long_ago = inspected_as(&calm.id, Inspected { restart_count: Some(9), started_ms: Some(NOW - 3 * 86_400_000), ..Default::default() });
    assert!(run(EngineKind::Docker, &with(vec![calm]), &long_ago).is_empty());

    // WSL Containers may not report a restart count; the restarting state is the evidence.
    let found = run(EngineKind::Wslc, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::RestartLoop]);
    assert!(found[0].detail.contains("It's restarting again"));
}

#[test]
fn crashes_need_an_error_exit_code_and_age_lowers_them_to_info() {
    let recent = run(EngineKind::Docker, &with(vec![container("worker", "exited", "Exited (127) 3 minutes ago")]), &Gathered::default());
    assert_eq!(kinds(&recent), [InsightKind::Crashed]);
    assert_eq!((recent[0].severity, recent[0].title.as_str()), (Severity::Problem, "worker stopped with exit code 127"));
    assert!(recent[0].detail.contains("a command that isn't in the image"));
    assert!(recent[0].recommendation.contains("entrypoint"));

    let old = run(EngineKind::Podman, &with(vec![container("worker", "exited", "Exited (1) 3 weeks ago")]), &Gathered::default());
    assert_eq!(old[0].severity, Severity::Info);
    assert!(old[0].recommendation.contains("remove it"));

    // Clean exits, Ctrl+C and SIGTERM are stops, not crashes; an unknown code isn't claimed.
    for status in ["Exited (0) 1 minute ago", "Exited (143) 1 minute ago", "Exited (130) 1 minute ago", "Exited"] {
        assert!(run(EngineKind::Docker, &with(vec![container("job", "exited", status)]), &Gathered::default()).is_empty(), "{status}");
    }

    // Inspect's finish time decides recency when it's known.
    let c = container("batch", "exited", "Exited (2) 2 hours ago");
    let g = inspected_as(&c.id, Inspected { exit_code: Some(2), finished_ms: Some(NOW - 3 * 86_400_000), ..Default::default() });
    assert_eq!(run(EngineKind::Docker, &with(vec![c]), &g)[0].severity, Severity::Info);

    let dead = run(EngineKind::Docker, &with(vec![container("stuck", "dead", "Dead")]), &Gathered::default());
    assert_eq!(dead[0].title, "stuck is dead");
}

#[test]
fn out_of_memory_kills_replace_the_crash_and_say_whether_a_limit_is_set() {
    let c = container("api", "exited", "Exited (137) 1 minute ago");
    let o = with(vec![c.clone()]);
    let limited = inspected_as(&c.id, Inspected { oom_killed: true, exit_code: Some(137), memory_limit: Some(256 * MB), ..Default::default() });
    let found = run(EngineKind::Docker, &o, &limited);
    assert_eq!(kinds(&found), [InsightKind::OomKilled], "the OOM insight explains the 137");
    assert!(found[0].detail.contains("its limit is 256 MB"), "{}", found[0].detail);

    let unlimited = inspected_as(&c.id, Inspected { oom_killed: true, ..Default::default() });
    assert!(run(EngineKind::Docker, &o, &unlimited)[0].detail.contains("no memory limit of its own"));

    // The event stream's oom event counts on engines whose inspect has no flag.
    let running = container("cache", "running", "Up 1 minute");
    let g = Gathered { exits: vec![ExitEvent { id: running.id.clone(), name: None, at_ms: NOW - 5 * MIN, oom: true }], ..Default::default() };
    assert_eq!(kinds(&run(EngineKind::Wslc, &with(vec![running]), &g)), [InsightKind::OomKilled]);
}

#[test]
fn unhealthy_containers_carry_the_check_and_offer_a_restart() {
    let mut c = container("db", "running", "Up 10 minutes (unhealthy)");
    c.health = Some("unhealthy".into());
    let g = inspected_as(&c.id, Inspected { failing_streak: Some(7), last_check: Some("exit 1: pg_isready: no response".into()), healthcheck: Some("pg_isready -U shop".into()), ..Default::default() });
    let found = run(EngineKind::Podman, &with(vec![c.clone()]), &g);
    assert_eq!(kinds(&found), [InsightKind::Unhealthy]);
    assert!(found[0].detail.contains("failed 7 times in a row") && found[0].detail.contains("pg_isready: no response"));
    assert_eq!(found[0].action, Some(Action::Restart { id: c.id.clone(), name: "db".into() }));

    c.health = Some("healthy".into());
    assert!(run(EngineKind::Podman, &with(vec![c]), &Gathered::default()).is_empty());
}

// ───────────── Memory and CPU ─────────────

fn stats(id: &str, limit: u64, recent: Vec<Sample>, trend: Vec<Sample>) -> ObservedStats {
    ObservedStats { id: id.into(), memory_limit: limit, recent, trend }
}

fn samples(every_ms: u64, values: &[(f64, u64)]) -> Vec<Sample> {
    values.iter().enumerate().map(|(i, (cpu, memory))| Sample { t: NOW - (values.len() - 1 - i) as u64 * every_ms, cpu: *cpu, memory: *memory }).collect()
}

#[test]
fn memory_near_its_limit_must_be_sustained() {
    let c = container("api", "running", "Up 1 hour");
    let near = samples(3_000, &[(5.0, 930 * MB); 12]);
    let mut o = with(vec![c.clone()]);
    o.stats = vec![stats(&c.id, GB, near, Vec::new())];
    let g = inspected_as(&c.id, Inspected { memory_limit: Some(GB), ..Default::default() });
    let found = run(EngineKind::Docker, &o, &g);
    assert_eq!(kinds(&found), [InsightKind::MemoryNearLimit]);
    assert_eq!(found[0].severity, Severity::Warning);
    assert!(found[0].detail.contains("its 1.0 GB limit") && found[0].detail.contains("33 seconds"), "{}", found[0].detail);

    let mut dipped = samples(3_000, &[(5.0, 930 * MB); 12]);
    dipped[6].memory = 500 * MB;
    o.stats = vec![stats(&c.id, GB, dipped, Vec::new())];
    assert!(run(EngineKind::Docker, &o, &g).is_empty(), "a dip means it isn't stuck there");

    o.stats = vec![stats(&c.id, 0, samples(3_000, &[(5.0, 930 * MB); 12]), Vec::new())];
    assert!(run(EngineKind::Wslc, &o, &Gathered::default()).is_empty(), "no limit reported, nothing to compare");
}

#[test]
fn memory_that_keeps_growing_is_a_trend_over_minutes_not_a_blip() {
    let c = container("api", "running", "Up 1 hour");
    let mut o = with(vec![c.clone()]);
    let rising: Vec<(f64, u64)> = (0..12).map(|i| (5.0, (200 + i * 30) * MB)).collect();
    o.stats = vec![stats(&c.id, 2 * GB, Vec::new(), samples(2 * MIN, &rising))];
    let found = run(EngineKind::Podman, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::MemoryGrowing]);
    assert!(found[0].detail.contains("from 200 MB to 530 MB over 22 minutes"), "{}", found[0].detail);
    assert!(found[0].detail.contains("reaches 2.0 GB in about"), "{}", found[0].detail);

    let sawtooth: Vec<(f64, u64)> = (0..12).map(|i| (5.0, if i % 2 == 0 { 200 * MB } else { 400 * MB })).collect();
    o.stats = vec![stats(&c.id, 2 * GB, Vec::new(), samples(2 * MIN, &sawtooth))];
    assert!(run(EngineKind::Podman, &o, &Gathered::default()).is_empty(), "garbage collection isn't growth");

    o.stats = vec![stats(&c.id, 2 * GB, Vec::new(), samples(30_000, &rising))];
    assert!(run(EngineKind::Podman, &o, &Gathered::default()).is_empty(), "under ten minutes is too short to call");
}

#[test]
fn cpu_is_pegged_only_against_a_known_capacity() {
    let c = container("encoder", "running", "Up 1 hour");
    let busy = samples(3_000, &[(198.0, 100 * MB); 40]);
    let mut o = with(vec![c.clone()]);
    o.stats = vec![stats(&c.id, GB, busy.clone(), Vec::new())];
    assert!(run(EngineKind::Docker, &o, &Gathered::default()).is_empty(), "without a limit or the engine's CPUs, 198% means nothing");

    o.cpus = Some(2.0);
    let found = run(EngineKind::Docker, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::CpuPegged]);
    assert!(found[0].detail.contains("all 2 CPUs the engine has"), "{}", found[0].detail);

    let limited = inspected_as(&c.id, Inspected { cpu_limit: Some(0.5), ..Default::default() });
    o.stats = vec![stats(&c.id, GB, samples(3_000, &[(49.0, 100 * MB); 40]), Vec::new())];
    let found = run(EngineKind::Podman, &o, &limited);
    assert!(found[0].detail.contains("its limit of 0.5 CPUs"), "{}", found[0].detail);

    o.stats = vec![stats(&c.id, GB, samples(3_000, &[(198.0, 100 * MB); 20]), Vec::new())];
    assert!(run(EngineKind::Docker, &o, &Gathered::default()).is_empty(), "a minute isn't sustained");
}

// ───────────── Reclaimable space ─────────────

fn image(id: &str, repository: Option<&str>, tag: Option<&str>, size: u64) -> ObservedImage {
    ObservedImage { id: id.into(), repository: repository.map(str::to_string), tag: tag.map(str::to_string), size_bytes: Some(size), containers: None }
}

fn usage_of(kind: &str, count: u64, active: u64, reclaimable: Option<u64>) -> ObservedUsage {
    ObservedUsage { kind: kind.into(), count, active, size_bytes: reclaimable, reclaimable_bytes: reclaimable }
}

#[test]
fn unnamed_images_and_the_build_cache_offer_a_prune_where_the_engine_can() {
    let mut o = Observed { images: Some(vec![image("sha256:aaaa1111bbbb", None, None, 300 * MB), image("sha256:cccc2222dddd", Some("<none>"), Some("<none>"), 300 * MB), image("sha256:eeee", Some("nginx"), Some("1.29"), GB)]), ..Default::default() };
    o.disk = Some(vec![usage_of("buildCache", 40, 0, Some(3 * GB))]);
    let docker = run(EngineKind::Docker, &o, &Gathered::default());
    assert_eq!(kinds(&docker), [InsightKind::BuildCache, InsightKind::DanglingImages]);
    assert_eq!(docker[1].title, "2 unnamed images take 600 MB");
    assert_eq!(docker[1].action, Some(Action::Prune { target: PruneTargetName::DanglingImages }));
    assert_eq!(docker[0].action, Some(Action::Prune { target: PruneTargetName::BuildCache }));
    let podman = run(EngineKind::Podman, &o, &Gathered::default());
    assert_eq!(podman.iter().find(|i| i.kind == InsightKind::BuildCache).unwrap().action, None, "Podman has no BuildKit cache to clear");
    let wslc = run(EngineKind::Wslc, &o, &Gathered::default());
    assert_eq!(wslc.iter().find(|i| i.kind == InsightKind::BuildCache).unwrap().action, Some(Action::Prune { target: PruneTargetName::BuildCache }), "WSL Containers' session has BuildKit");

    o.images = Some(vec![image("sha256:aaaa1111bbbb", None, None, 20 * MB)]);
    o.disk = Some(vec![usage_of("buildCache", 4, 0, Some(200 * MB))]);
    assert!(run(EngineKind::Docker, &o, &Gathered::default()).is_empty(), "small amounts aren't worth a word");
}

#[test]
fn stopped_containers_unused_volumes_and_images_follow_the_engines_figures() {
    let stopped: Vec<ObservedContainer> = (0..12).map(|i| container(&format!("old{i}"), "exited", "Exited (0) 2 days ago")).collect();
    let found = run(EngineKind::Podman, &with(stopped), &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::StoppedContainers]);
    assert_eq!(found[0].title, "12 stopped containers are sitting idle");
    assert!(found[0].evidence[0].ends_with("and 4 more"));

    let mut o = Observed { disk: Some(vec![usage_of("volumes", 6, 2, Some(2 * GB)), usage_of("images", 30, 5, Some(8 * GB))]), ..Default::default() };
    let found = run(EngineKind::Docker, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::UnusedImages, InsightKind::UnusedVolumes]);
    assert_eq!(found[1].title, "4 unused volumes hold 2.0 GB");
    assert_eq!(found[1].subject.kind, SubjectKind::Volume);

    // WSL Containers reports volumes without sizes or use: nothing it can't back up is said.
    o.disk = Some(vec![usage_of("volumes", 6, 0, None)]);
    assert!(run(EngineKind::Wslc, &o, &Gathered::default()).is_empty());
    assert!(run(EngineKind::Docker, &Observed::default(), &Gathered::default()).is_empty(), "unknown disk use says nothing");
}

// ───────────── Vulnerabilities ─────────────

fn report(image: &str, id: Option<&str>, critical: usize, high: usize) -> ReportFacts {
    ReportFacts { image: image.into(), image_id: id.map(str::to_string), scanned_ms: NOW - 2 * 86_400_000, fixable_critical: critical, fixable_high: high, top: vec!["CVE-1 in openssl 3.0.1, fixed in 3.0.8 (critical)".into()] }
}

#[test]
fn fixable_vulnerabilities_need_the_scanned_image_to_still_be_here() {
    let mut api = container("api", "running", "Up 1 hour");
    api.image = "shop/api:1.2".into();
    let mut o = with(vec![api]);
    o.images = Some(vec![image("sha256:1234567890abcdef", Some("shop/api"), Some("1.2"), GB)]);
    let g = Gathered { reports: vec![report("shop/api:1.2", Some("sha256:1234567890abcdef"), 1, 2)], ..Default::default() };
    let found = run(EngineKind::Docker, &o, &g);
    assert_eq!(kinds(&found), [InsightKind::FixableVulnerabilities]);
    let i = &found[0];
    assert_eq!((i.severity, i.title.as_str()), (Severity::Problem, "shop/api:1.2 has 3 serious vulnerabilities with fixes available"));
    assert!(i.detail.contains("2 days ago") && i.detail.contains("Running containers use it: api"), "{}", i.detail);
    assert_eq!(i.action, Some(Action::Open { href: "/images/shop%2Fapi%3A1.2?tab=security".into(), label: "Review Findings".into() }));

    let rebuilt = Gathered { reports: vec![report("shop/api:1.2", Some("sha256:ffffffffffffffff"), 1, 2)], ..Default::default() };
    assert!(run(EngineKind::Docker, &o, &rebuilt).is_empty(), "the tag moved to a new build since the scan");
    let gone = Gathered { reports: vec![report("shop/old:1", None, 1, 0)], ..Default::default() };
    assert!(run(EngineKind::Docker, &o, &gone).is_empty());
    o.images = None;
    assert!(run(EngineKind::Docker, &o, &g).is_empty(), "without the image list there's no telling");

    // Not running and only high findings: worth knowing, not urgent.
    let idle = Observed { images: Some(vec![image("sha256:1234567890abcdef", Some("shop/api"), Some("1.2"), GB)]), ..Default::default() };
    let g = Gathered { reports: vec![report("shop/api:1.2", None, 0, 2)], ..Default::default() };
    assert_eq!(run(EngineKind::Podman, &idle, &g)[0].severity, Severity::Info);
}

// ───────────── Image updates ─────────────

fn update(reference: &str, id: &str) -> crate::insights::UpdateFacts {
    crate::insights::UpdateFacts { reference: reference.into(), image_id: id.into(), published: Some("2026-12-20T08:15:00Z".into()), ..Default::default() }
}

#[test]
fn updates_are_one_note_and_a_warning_for_each_that_fixes_criticals_or_drops_a_signature() {
    let o = Observed {
        images: Some(vec![image("sha256:1111111111111111", Some("postgres"), Some("17"), GB), image("sha256:2222222222222222", Some("redis"), Some("8"), GB)]),
        ..Default::default()
    };
    let mut fixes = update("postgres:17", "sha256:1111111111111111");
    fixes.fixes_critical = Some(2);
    fixes.new_critical = Some(1);
    let mut unsigned = update("redis:8", "sha256:2222222222222222");
    (unsigned.signed, unsigned.current_signed) = (Some(false), Some(true));
    let gone = update("nginx:1.29", "sha256:3333333333333333");
    let found = run(EngineKind::Docker, &o, &Gathered { updates: vec![fixes, unsigned, gone], ..Default::default() });
    assert_eq!(kinds(&found), [InsightKind::UpdateFixesCritical, InsightKind::UnsignedUpdate, InsightKind::ImageUpdates]);
    assert_eq!(found[0].title, "Updating postgres:17 fixes 2 critical vulnerabilities");
    assert!(found[0].detail.ends_with("and brings 1 new critical one."), "{}", found[0].detail);
    assert_eq!(found[1].action, Some(Action::Open { href: "/images/redis%3A8?tab=updates".into(), label: "Review Update".into() }));
    let note = &found[2];
    assert_eq!((note.severity, note.title.as_str()), (Severity::Info, "2 image updates are available"));
    assert_eq!(note.evidence, ["postgres:17: published 2026-12-20", "redis:8: published 2026-12-20"], "an image no longer here isn't mentioned");
    assert_eq!(note.action, Some(Action::Open { href: "/images?show=updates".into(), label: "View Updates".into() }));

    let one = run(EngineKind::Docker, &o, &Gathered { updates: vec![update("postgres:17", "sha256:1111111111111111")], ..Default::default() });
    assert_eq!(kinds(&one), [InsightKind::ImageUpdates]);
    assert_eq!(one[0].title, "An update is available for postgres:17");
    let unknown = Observed::default();
    assert!(
        run(EngineKind::Docker, &unknown, &Gathered { updates: vec![update("postgres:17", "sha256:1111111111111111")], ..Default::default() }).is_empty(),
        "without the image list there's no telling"
    );
}

// ───────────── Apps ─────────────

fn finding(severity: &str, title: &str) -> crate::insights::ObservedFinding {
    crate::insights::ObservedFinding { id: title.into(), kind: "bind".into(), severity: severity.into(), containers: vec!["web".into()], title: title.into(), detail: "The folder doesn't exist.".into(), fix: "Create the folder.".into() }
}

fn app(name: &str, phase: &str) -> ObservedApp {
    ObservedApp { name: name.into(), file: Some(format!("C:\\src\\{name}\\compose.yaml")), phase: phase.into(), ..Default::default() }
}

#[test]
fn apps_with_failing_checks_or_network_problems_point_to_the_right_tab() {
    let mut shop = app("shop", "notStarted");
    shop.checks = vec![finding("warning", "Port 80 needs admin"), finding("problem", "./data is missing"), finding("problem", ".env is missing")];
    let mut o = Observed { apps: Some(vec![shop]), ..Default::default() };
    let found = run(EngineKind::Wslc, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::AppChecks]);
    let i = &found[0];
    assert_eq!((i.severity, i.title.as_str(), i.recommendation.as_str()), (Severity::Problem, "shop's checks found 2 problems", "Create the folder."));
    assert!(i.detail.starts_with("./data is missing. The folder doesn't exist.") && i.detail.ends_with("And 1 more problem."), "{}", i.detail);
    assert_eq!(i.action, Some(Action::Open { href: "/apps/shop?tab=checks".into(), label: "Open Checks".into() }));

    let mut net = app("blog", "up");
    net.network = vec![finding("problem", "nginx proxies to a port nothing listens on")];
    o.apps = Some(vec![net]);
    let found = run(EngineKind::Docker, &o, &Gathered::default());
    assert_eq!((found[0].severity, found[0].title.as_str()), (Severity::Warning, "blog has 1 network problem"));

    let mut fine = app("fine", "up");
    fine.checks = vec![finding("warning", "Something minor")];
    o.apps = Some(vec![fine]);
    assert!(run(EngineKind::Docker, &o, &Gathered::default()).is_empty(), "warnings alone aren't problems");
}

#[test]
fn kubernetes_apps_in_trouble_say_why_with_the_clusters_events() {
    use crate::insights::{ObservedKube, ObservedKubeContainer, ObservedKubeEvent};
    let c = |workload: &str, name: &str, reason: Option<&str>, restarts: u32| ObservedKubeContainer {
        workload: workload.into(),
        name: name.into(),
        reason: reason.map(str::to_string),
        restarts: Some(restarts),
        exit_code: reason.filter(|r| *r == "CrashLoopBackOff").map(|_| 1),
    };
    let e = |name: &str, reason: &str, message: &str| ObservedKubeEvent { object_kind: "Pod".into(), object_name: name.into(), reason: reason.into(), message: message.into(), count: 4 };
    let payments = ObservedApp {
        name: "payments".into(),
        phase: "failed".into(),
        kube: Some(ObservedKube {
            id: "k8s/payments/payments".into(),
            context: "kind-dev".into(),
            containers: vec![
                c("worker", "worker", Some("OOMKilled"), 6),
                c("worker", "exporter", Some("OOMKilled"), 6),
                c("api", "api", Some("CrashLoopBackOff"), 3),
                c("web", "web", Some("ImagePullBackOff"), 0),
                c("db", "db", Some("Unschedulable"), 0),
                c("ok", "ok", None, 0),
            ],
            events: vec![
                e("api-7d9f8c6b5-x2k4q", "BackOff", "Back-off restarting failed container api"),
                e("db-0", "FailedScheduling", "0/1 nodes are available: 1 Insufficient memory."),
                e("web-5c6d7-abcde", "Failed", "Failed to pull image \"shop/web:9\": not found"),
            ],
        }),
        ..Default::default()
    };
    let found = run(EngineKind::Wslc, &Observed { apps: Some(vec![payments]), ..Default::default() }, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::RestartLoop, InsightKind::OomKilled, InsightKind::ImagePull, InsightKind::Unschedulable], "one per workload and kind");
    assert!(found.iter().all(|i| i.subject.kind == SubjectKind::App && i.subject.id == "k8s/payments/payments" && i.severity == Severity::Problem));
    let crash = &found[0];
    assert_eq!(crash.title, "api keeps crashing");
    assert!(crash.detail.contains("with code 1") && crash.detail.contains("restarted 3 times"), "{}", crash.detail);
    assert!(crash.evidence.iter().any(|l| l.contains("Back-off restarting failed container api")), "{:?}", crash.evidence);
    assert_eq!(crash.action, Some(Action::Open { href: "/apps/k8s/payments/payments?tab=events".into(), label: "View Events".into() }));
    assert!(found[3].evidence.iter().any(|l| l.contains("Insufficient memory")), "the scheduler's reason");
    assert_eq!(found[1].title, "worker ran out of memory");
}

// ───────────── Unpinned images ─────────────

#[test]
fn unpinned_images_are_running_ones_pulled_by_a_moving_tag() {
    let mut a = container("web", "running", "Up 1 hour");
    a.image = "nginx:latest".into();
    let mut b = container("web2", "running", "Up 1 hour");
    b.image = "nginx:latest".into();
    let mut bare = container("cache", "running", "Up 1 hour");
    bare.image = "docker.io/library/redis".into();
    let found = run(EngineKind::Docker, &with(vec![a, b, bare]), &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::UnpinnedImage, InsightKind::UnpinnedImage]);
    let nginx = found.iter().find(|i| i.id == "unpinnedImage:nginx:latest").unwrap();
    assert!(nginx.detail.starts_with("2 running containers use it with the latest tag"));
    assert!(nginx.recommendation.contains("nginx:1.2"));
    assert!(found.iter().any(|i| i.detail.contains("no tag, which means latest")));

    for image in ["nginx:1.29", "nginx@sha256:abc", "localhost/myapp:latest", "registry:5000/team/app:2.1", "0123456789abcdef0123"] {
        assert!(!unpinned_reference(image), "{image}");
    }
    let mut built = container("shop-web-1", "running", "Up 1 hour");
    (built.image, built.compose_project, built.compose_service) = ("shop-web".into(), Some("shop".into()), Some("web".into()));
    let mut stopped = container("old", "exited", "Exited (0) 1 day ago");
    stopped.image = "nginx:latest".into();
    assert!(run(EngineKind::Docker, &with(vec![built, stopped]), &Gathered::default()).is_empty(), "Compose builds and stopped containers aren't flagged");
}

// ───────────── Port conflicts ─────────────

fn port(host: u16, ip: Option<&str>) -> ObservedPort {
    ObservedPort { host_ip: ip.map(str::to_string), host_port: Some(host), container_port: 80, protocol: "tcp".into() }
}

#[test]
fn a_stopped_app_whose_port_another_container_holds_is_a_conflict() {
    let mut other = container("proxy", "running", "Up 1 hour");
    other.ports = vec![port(8080, Some("0.0.0.0"))];
    let mut shop = app("shop", "stopped");
    shop.endpoints = vec![ObservedEndpoint { workload: "web".into(), host_ip: None, host_port: 8080, protocol: "tcp".into() }];
    let mut o = with(vec![other.clone()]);
    o.apps = Some(vec![shop.clone()]);
    let found = run(EngineKind::Wslc, &o, &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::PortConflict]);
    assert_eq!(found[0].title, "shop can't publish port 8080: proxy is using it");
    assert!(found[0].recommendation.contains("8080:8080 becomes 8081:8080"));

    // Its own containers holding the port, a different address, or an app that's up aren't conflicts.
    let mut own = other.clone();
    own.compose_project = Some("shop".into());
    o.containers = vec![own];
    assert!(run(EngineKind::Wslc, &o, &Gathered::default()).is_empty());
    let mut elsewhere = other.clone();
    elsewhere.ports = vec![port(8080, Some("127.0.0.1"))];
    let mut pinned = shop.clone();
    pinned.endpoints[0].host_ip = Some("192.168.1.5".into());
    o.containers = vec![elsewhere];
    o.apps = Some(vec![pinned]);
    assert!(run(EngineKind::Wslc, &o, &Gathered::default()).is_empty());
    shop.phase = "up".into();
    o.containers = vec![other.clone()];
    o.apps = Some(vec![shop]);
    assert!(run(EngineKind::Wslc, &o, &Gathered::default()).is_empty());
}

#[test]
fn stopped_containers_show_port_conflicts_only_where_the_engine_lists_their_ports() {
    let mut running = container("api-new", "running", "Up 1 hour");
    running.ports = vec![port(5000, None)];
    // Podman lists a stopped container's ports.
    let mut stopped = container("api-old", "exited", "Exited (0) 1 hour ago");
    stopped.ports = vec![port(5000, None)];
    let found = run(EngineKind::Podman, &with(vec![running.clone(), stopped.clone()]), &Gathered::default());
    assert_eq!(kinds(&found), [InsightKind::PortConflict]);
    assert_eq!(found[0].title, "api-old can't start while api-new holds port 5000");
    // Docker Engine doesn't, so there's nothing to compare.
    stopped.ports.clear();
    assert!(run(EngineKind::Docker, &with(vec![running, stopped]), &Gathered::default()).is_empty());
}

fn drive(root: &str, free: u64, total: u64, engine: Option<EngineKind>) -> crate::insights::DriveUse {
    crate::insights::DriveUse { root: root.into(), free_bytes: free, total_bytes: total, engine, holds: vec![format!("data on {root}")] }
}

#[test]
fn a_nearly_full_drive_under_an_engines_data_is_a_warning_then_a_problem() {
    let g = Gathered { drives: vec![drive("C:\\", 3 * GB, 500 * GB, Some(EngineKind::Podman)), drive("D:\\", 40 * GB, 500 * GB, None)], ..Default::default() };
    let found = run(EngineKind::Podman, &Observed::default(), &g);
    assert_eq!(kinds(&found), [InsightKind::LowDisk]);
    assert_eq!((found[0].id.as_str(), found[0].severity, found[0].title.as_str()), ("lowDisk:C:\\", Severity::Warning, "C:\\ has 3.0 GB free"));
    assert!(found[0].detail.contains("Podman's disk can't grow"), "{}", found[0].detail);
    assert!(found[0].evidence.iter().any(|e| e == "data on C:\\"));

    let full = Gathered { drives: vec![drive("C:\\", GB, 500 * GB, None)], ..Default::default() };
    let found = run(EngineKind::Wslc, &Observed::default(), &full);
    assert_eq!(found[0].severity, Severity::Problem);
    assert!(found[0].detail.contains("builds, scans and downloads fail"));

    // 5% of a big drive is low; of a huge one, not once there's plenty left.
    let big = Gathered { drives: vec![drive("E:\\", 10 * GB, 256 * GB, None), drive("F:\\", 60 * GB, 4096 * GB, None)], ..Default::default() };
    assert_eq!(run(EngineKind::Docker, &Observed::default(), &big).iter().map(|i| i.subject.id.as_str()).collect::<Vec<_>>(), ["E:\\"]);
}

#[test]
fn a_data_disk_near_its_limit_says_to_raise_it() {
    let disk = |used: u64, free: u64, limit: u64| Gathered {
        data_disk: Some(crate::insights::DataDiskUse { label: "Docker Engine".into(), used_bytes: used, free_bytes: free, limit_bytes: limit }),
        ..Default::default()
    };
    let found = run(EngineKind::Docker, &Observed::default(), &disk(29 * GB, 3 * GB, 32 * GB));
    assert_eq!(kinds(&found), [InsightKind::DataDiskFull]);
    assert_eq!((found[0].severity, found[0].title.as_str()), (Severity::Warning, "Docker Engine's data disk has 3.0 GB free"));
    assert!(found[0].recommendation.starts_with("Raise its limit in Storage"));
    assert_eq!(run(EngineKind::Docker, &Observed::default(), &disk(31 * GB, GB, 32 * GB))[0].severity, Severity::Problem);
    // Under 10% of a big disk is low too; plenty left isn't.
    assert_eq!(kinds(&run(EngineKind::Docker, &Observed::default(), &disk(460 * GB, 40 * GB, 500 * GB))), [InsightKind::DataDiskFull]);
    assert!(run(EngineKind::Docker, &Observed::default(), &disk(10 * GB, 22 * GB, 32 * GB)).is_empty());
}

// ───────────── WSL disks and memory ─────────────

fn wsl_disk(on_disk: u64, used: u64) -> crate::insights::WslDisk {
    crate::insights::WslDisk {
        id: "docker:data".into(),
        name: "Docker Engine's data disk".into(),
        path: r"C:\wsl\ubuntu\quayside-data.vhdx".into(),
        on_disk_bytes: on_disk,
        used_bytes: used,
        reclaimable_bytes: crate::wsldoctor::measure::reclaimable(on_disk, Some(used)).unwrap_or(0),
    }
}

fn wsl(disks: Vec<crate::insights::WslDisk>, vm: Option<crate::insights::WslVm>) -> Gathered {
    Gathered { wsl: Some(crate::insights::WslFacts { disks, vm }), ..Default::default() }
}

#[test]
fn a_wsl_disk_several_times_its_data_offers_compact() {
    let found = run(EngineKind::Docker, &Observed::default(), &wsl(vec![wsl_disk(46_000_000_000, 12_000_000_000)], None));
    assert_eq!(kinds(&found), [InsightKind::WslDiskBloat]);
    assert_eq!(found[0].title, "Docker Engine's data disk takes 46 GB for 12 GB of data", "in the Storage page's units");
    assert!(found[0].recommendation.contains("to free about 33.1 GB"), "{}", found[0].recommendation);
    assert_eq!(found[0].severity, Severity::Warning, "over 20 GB to free");
    assert!(found[0].recommendation.contains("administrator approval"));
    assert_eq!(found[0].action, Some(Action::Open { href: "/storage?wsl=compact&disk=docker%3Adata".into(), label: "Compact…".into() }));
    assert_eq!(found[0].id, "wslDiskBloat:docker:data", "stable, so a dismissal sticks");
    // Twice its data, or little to free, isn't worth a word; a small but bloated disk is information.
    assert!(run(EngineKind::Docker, &Observed::default(), &wsl(vec![wsl_disk(24 * GB, 12 * GB)], None)).is_empty());
    assert!(run(EngineKind::Docker, &Observed::default(), &wsl(vec![wsl_disk(4 * GB, GB / 4)], None)).is_empty());
    assert_eq!(run(EngineKind::Docker, &Observed::default(), &wsl(vec![wsl_disk(10 * GB, GB)], None))[0].severity, Severity::Info);
}

#[test]
fn a_vm_holding_far_more_than_its_containers_says_how_to_give_it_back() {
    let vm = |held: u64, cache: Option<u64>| Some(crate::insights::WslVm { id: "wsl".into(), label: "WSL".into(), held_bytes: held, cache_bytes: cache });
    let api = container("api", "running", "Up 1 hour");
    let o = Observed { stats: vec![stats(&api.id, 0, samples(3_000, &[(1.0, 900 * MB)]), Vec::new())], ..with(vec![api.clone()]) };
    let found = run(EngineKind::Docker, &o, &wsl(Vec::new(), vm(12 * GB, Some(7 * GB))));
    assert_eq!(kinds(&found), [InsightKind::WslMemoryHeld]);
    assert_eq!(found[0].title, "WSL holds 12 GB of this PC's memory");
    assert_eq!(found[0].detail, "WSL holds 12 GB while 1 container uses 900 MB. 7.0 GB of it is file cache WSL hasn't given back yet.");
    assert_eq!(found[0].severity, Severity::Warning);
    // A running container without stats leaves what containers use unknown, so nothing is said.
    let unsampled = with(vec![api.clone()]);
    assert!(run(EngineKind::Docker, &unsampled, &wsl(Vec::new(), vm(12 * GB, None))).is_empty());
    // With nothing running, all of it is held for nothing; little cache left means there's little to give back.
    assert_eq!(kinds(&run(EngineKind::Docker, &Observed::default(), &wsl(Vec::new(), vm(6 * GB, None)))), [InsightKind::WslMemoryHeld]);
    assert!(run(EngineKind::Docker, &Observed::default(), &wsl(Vec::new(), vm(6 * GB, Some(GB / 2)))).is_empty());
    assert!(run(EngineKind::Docker, &o, &wsl(Vec::new(), vm(3 * GB, None))).is_empty(), "under 4 GB held isn't worth a word");
}

#[test]
fn wsl_insights_wait_for_the_storage_page() {
    assert!(run(EngineKind::Docker, &Observed::default(), &Gathered::default()).is_empty(), "no reading, no insight: nothing is measured for them");
}

// ───────────── Engines busy while idle ─────────────

fn idle_engine(engine: EngineKind, resource_saver: Option<bool>, shared: bool) -> Gathered {
    let label = if shared { "WSL's VM" } else { "WSL Containers' VM" };
    let facts = crate::insights::EnergyFacts {
        engine,
        label: label.into(),
        shared,
        measured: false,
        cpu: 0.06,
        watts: 0.21,
        minutes: 12,
        samples: 72,
        on_battery: true,
        draw_w: Some(11.4),
        rated_w: 28.0,
        laptop: true,
        rests: true,
        resource_saver,
    };
    Gathered { energy: vec![facts], ..Default::default() }
}

#[test]
fn an_engine_busy_with_nothing_running_suggests_resource_saver_once_its_in_labs() {
    let found = run(EngineKind::Wslc, &Observed::default(), &idle_engine(EngineKind::Wslc, Some(false), false));
    assert_eq!(kinds(&found), [InsightKind::EngineIdleCpu]);
    let i = &found[0];
    assert_eq!((i.id.as_str(), i.severity), ("engineIdleCpu:wslc", Severity::Warning), "a warning on battery");
    assert_eq!(i.title, "WSL Containers keeps a CPU busy with nothing running");
    assert_eq!(i.detail, "WSL Containers' VM used 6% of a CPU for 12 minutes while no container ran: about 0.21 W by Quayside's estimate.");
    assert_eq!(i.recommendation, "Turn on Resource saver in Settings > Labs.");
    assert_eq!(i.action, Some(Action::Open { href: "/settings?section=labs".into(), label: "Open Labs".into() }));
    assert_eq!(i.evidence.last().map(String::as_str), Some("On battery, drawing 11 W"));

    // Another engine idling beside the one in use is said too; before Resource saver is in Labs, the insight doesn't name it.
    let beside = run(EngineKind::Wslc, &Observed::default(), &idle_engine(EngineKind::Docker, None, true));
    assert_eq!((beside[0].id.as_str(), beside[0].subject.name.as_str()), ("engineIdleCpu:docker", "Docker Engine"));
    assert!(beside[0].detail.starts_with("WSL's VM, which Docker Engine shares with your other WSL distros, used 6% of a CPU"), "{}", beside[0].detail);
    assert!(!beside[0].recommendation.contains("Resource saver") && beside[0].recommendation.contains("another distro"));
    assert_eq!(beside[0].action, Some(Action::Open { href: "/settings?section=engines".into(), label: "Open Engines".into() }));

    assert!(run(EngineKind::Wslc, &Observed::default(), &idle_engine(EngineKind::Wslc, Some(true), false)).is_empty(), "Resource saver already stops it");
    let mut native = idle_engine(EngineKind::Docker, None, false);
    native.energy[0].rests = false;
    assert!(run(EngineKind::Docker, &Observed::default(), &native).is_empty(), "a native Linux engine has no VM to stop");
    let mut plugged_in = idle_engine(EngineKind::Wslc, None, false);
    plugged_in.energy[0].on_battery = false;
    assert_eq!(run(EngineKind::Wslc, &Observed::default(), &plugged_in)[0].severity, Severity::Info);
    let mut counted = idle_engine(EngineKind::Podman, None, false);
    counted.energy[0].measured = true;
    let mac = run(EngineKind::Podman, &Observed::default(), &counted);
    assert!(mac[0].detail.ends_with("while no container ran: 0.21 W, as macOS counts it."), "{}", mac[0].detail);
}

// ───────────── Pulls that fail on the network ─────────────

fn pulls(message: &str, network: crate::insights::NetworkFacts) -> Gathered {
    Gathered {
        pulls: vec![crate::insights::PullFailure { reference: "nginx:1.29".into(), message: message.into(), at_ms: NOW - MIN }],
        network,
        ..Default::default()
    }
}

fn engine_row(state: crate::engine::proxy::engines::ApplyState, name: &str, elsewhere: Option<&str>) -> Option<crate::engine::proxy::engines::EngineNetwork> {
    let mut row = crate::engine::proxy::engines::wslc_state();
    row.engine = EngineKind::Docker;
    row.state = state;
    row.name = name.into();
    row.summary = "Docker Engine pulls directly; Quayside uses proxy.contoso.com:8080.".into();
    row.elsewhere = elsewhere.map(str::to_string);
    Some(row)
}

#[test]
fn pull_errors_read_as_certificate_proxy_or_unreachable() {
    use super::PullTrouble::*;
    let cases = [
        (
            "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": tls: failed to verify certificate: x509: certificate signed by unknown authority",
            Some(Certificate),
        ),
        (
            "Error: initializing source docker://nginx:latest: pinging container registry registry-1.docker.io: Get \"https://registry-1.docker.io/v2/\": x509: certificate is not trusted",
            Some(Certificate),
        ),
        (
            "Error response from daemon: Get \"https://registry-1.docker.io/v2/\": proxyconnect tcp: dial tcp 10.0.0.5:8080: connect: connection refused",
            Some(Proxy),
        ),
        ("received unexpected HTTP status: 407 Proxy Authentication Required", Some(Proxy)),
        ("Get \"https://registry-1.docker.io/v2/\": dial tcp: lookup registry-1.docker.io on 10.255.255.254:53: no such host", Some(Unreachable)),
        (
            "Get \"https://registry-1.docker.io/v2/\": net/http: request canceled while waiting for connection (Client.Timeout exceeded while awaiting headers): context deadline exceeded",
            Some(Unreachable),
        ),
        ("Error response from daemon: manifest for nginx:nope not found: manifest unknown", None),
        ("pull access denied for contoso/private, repository does not exist or may require 'docker login'", None),
    ];
    for (message, want) in cases {
        assert_eq!(pull_trouble(message), want, "{message}");
    }
}

#[test]
fn a_pull_failing_on_a_certificate_says_how_to_trust_it() {
    use crate::engine::proxy::engines::ApplyState;
    let facts = crate::insights::NetworkFacts { proxy: None, certificates: 1, engine: engine_row(ApplyState::NotApplied, "Docker Engine in Ubuntu", None) };
    let found = run(EngineKind::Docker, &Observed::default(), &pulls("x509: certificate signed by unknown authority", facts));
    assert_eq!(kinds(&found), [InsightKind::PullNetwork]);
    let i = &found[0];
    assert_eq!((i.id.as_str(), i.severity, i.subject.kind), ("pullNetwork:certificate", Severity::Problem, SubjectKind::Engine));
    assert_eq!(i.title, "Pulls fail on a certificate Docker Engine in Ubuntu doesn't trust");
    assert!(
        i.detail.starts_with("Pulling nginx:1.29 failed: x509: certificate signed by unknown authority. The registry")
            && i.detail.contains("Quayside trusts 1 added certificate"),
        "{}",
        i.detail
    );
    assert_eq!(i.recommendation, "Apply Quayside's proxy and certificates to Docker Engine in Ubuntu in Settings > Network.");
    assert_eq!(i.action, Some(Action::Open { href: "/settings?section=network".into(), label: "Open Network Settings".into() }));
    assert!(i.evidence.iter().any(|e| e.starts_with("Settings > Network, Docker Engine in Ubuntu:")));
}

#[test]
fn a_pull_going_around_the_proxy_names_the_proxy_and_the_fix_for_each_engine() {
    use crate::engine::proxy::engines::ApplyState;
    let proxy = || Some("proxy.contoso.com:8080".to_string());
    let timeout = "dial tcp 54.236.113.205:443: i/o timeout";
    let desktop = crate::insights::NetworkFacts {
        proxy: proxy(),
        certificates: 0,
        engine: engine_row(ApplyState::ReadOnly, "Docker Desktop", Some("Docker Desktop's Settings > Resources > Proxies")),
    };
    let found = run(EngineKind::Docker, &Observed::default(), &pulls(timeout, desktop));
    assert_eq!(found[0].title, "Docker Desktop pulls around your proxy");
    assert!(found[0].detail.ends_with("Quayside's own connections go through proxy.contoso.com:8080."), "{}", found[0].detail);
    assert_eq!(found[0].recommendation, "Docker Desktop sets its own proxy and certificates. Change them in Docker Desktop's Settings > Resources > Proxies.");

    let waiting =
        crate::insights::NetworkFacts { proxy: proxy(), certificates: 0, engine: engine_row(ApplyState::NeedsRestart, "Docker Engine in Ubuntu", None) };
    assert!(run(EngineKind::Docker, &Observed::default(), &pulls(timeout, waiting))[0].recommendation.contains("Restart it from Settings > Network"));

    let wslc = crate::insights::NetworkFacts { proxy: proxy(), ..Default::default() };
    assert!(run(EngineKind::Wslc, &Observed::default(), &pulls(timeout, wslc))[0].recommendation.contains("40981"));

    // Without a proxy in Quayside, a registry that can't be reached isn't Settings > Network's to fix.
    assert!(run(EngineKind::Docker, &Observed::default(), &pulls(timeout, Default::default())).is_empty());
}

#[test]
fn a_pull_that_works_clears_the_failures_before_it() {
    use crate::insights::{pull_failures, record_pull_at};
    let refused =
        crate::engine::error::EngineError::Command { message: "proxyconnect tcp: dial tcp 10.0.0.5:8080: connect: connection refused".into(), detail: None };
    record_pull_at(EngineKind::Podman, "alpine:3.21", Some(&refused), NOW);
    let missing = crate::engine::error::EngineError::Command { message: "manifest unknown".into(), detail: None };
    record_pull_at(EngineKind::Podman, "alpine:nope", Some(&missing), NOW);
    let kept = pull_failures(EngineKind::Podman, NOW);
    assert_eq!(kept.iter().map(|p| p.reference.as_str()).collect::<Vec<_>>(), ["alpine:3.21"], "only network failures are kept");
    assert!(pull_failures(EngineKind::Podman, NOW + 31 * MIN).is_empty(), "and only for half an hour");
    record_pull_at(EngineKind::Podman, "alpine:3.21", None, NOW + MIN);
    assert!(pull_failures(EngineKind::Podman, NOW + MIN).is_empty());
}

#[test]
fn a_docker_pipe_another_account_or_a_sandbox_holds_is_a_warning() {
    use crate::dockerapi::holder::{Holder, TakenPipe};
    let pipe = |address: &str, own: bool, holder: Holder, instead: Option<&str>| TakenPipe {
        address: address.into(),
        own,
        holder,
        pid: Some(4120),
        instead: instead.map(str::to_string),
    };
    let g = Gathered {
        pipes: vec![
            pipe(r"\\.\pipe\docker_engine", false, Holder::Account { name: Some(r"PC\eve".into()) }, None),
            pipe(
                r"\\.\pipe\quayside-docker",
                true,
                Holder::Sandboxed { program: Some("steal.exe".into()) },
                Some(r"\\.\pipe\quayside-docker-0123456789abcdef0123456789abcdef"),
            ),
        ],
        ..Default::default()
    };
    let found = run(EngineKind::Wslc, &Observed::default(), &g);
    assert_eq!(found.len(), 2);
    let (account, sandboxed) = (&found[0], &found[1]);
    assert_eq!((account.kind, account.severity), (InsightKind::DockerPipeTaken, Severity::Warning));
    assert_eq!(account.id, r"dockerPipeTaken:\\.\pipe\docker_engine");
    assert_eq!(account.title, r"Another account holds \\.\pipe\docker_engine");
    assert!(
        account
            .detail
            .starts_with(r"Another account on this computer (PC\eve) holds it, so Docker tools with no context reach that program instead of Quayside."),
        "{}",
        account.detail
    );
    assert!(account.recommendation.contains("sign the other account out"));
    assert_eq!(account.evidence, [r"Process 4120 serves \\.\pipe\docker_engine", r"It runs as PC\eve"]);
    assert_eq!(account.action, Some(Action::Open { href: "/settings?section=docker-api".into(), label: "Open Docker API Settings".into() }));
    assert_eq!(sandboxed.title, r"A sandboxed program holds \\.\pipe\quayside-docker");
    assert!(sandboxed.detail.contains("Docker tools with DOCKER_HOST set to it reach that program"), "{}", sandboxed.detail);
    assert!(
        sandboxed
            .detail
            .ends_with(r"Quayside serves on \\.\pipe\quayside-docker-0123456789abcdef0123456789abcdef instead, and the quayside context follows it.")
    );
    assert!(sandboxed.recommendation.contains("or close steal.exe."));

    // Docker Desktop, Podman, Windows' services and holders Windows didn't describe aren't warned about.
    let calm = Gathered {
        pipes: [Holder::Yours { program: Some("Podman".into()) }, Holder::System { program: None }, Holder::Closed, Holder::Unknown, Holder::Quayside]
            .into_iter()
            .map(|h| pipe(r"\\.\pipe\docker_engine", false, h, None))
            .collect(),
        ..Default::default()
    };
    assert!(run(EngineKind::Docker, &Observed::default(), &calm).is_empty());
}

// ───────────── Plumbing ─────────────

#[test]
fn only_troubled_or_hot_containers_are_worth_an_inspect() {
    let o = Observed::default();
    assert!(!worth_inspecting(&container("a", "running", "Up 1 hour"), &[], &o));
    assert!(!worth_inspecting(&container("b", "exited", "Exited (0) 1 hour ago"), &[], &o));
    assert!(worth_inspecting(&container("c", "exited", "Exited (1) 1 hour ago"), &[], &o));
    assert!(worth_inspecting(&container("d", "restarting", "Restarting (1) 1 second ago"), &[], &o));
    let mut sick = container("e", "running", "Up");
    sick.health = Some("unhealthy".into());
    assert!(worth_inspecting(&sick, &[], &o));
    let hot = container("f", "running", "Up");
    let busy = Observed { stats: vec![stats(&hot.id, GB, samples(3_000, &[(150.0, MB); 5]), Vec::new())], ..Default::default() };
    assert!(worth_inspecting(&hot, &[], &busy));
    assert!(worth_inspecting(&hot, &exits(&hot.id, &[MIN]), &o));
}

#[test]
fn most_serious_first_with_stable_ids() {
    let mut o = with(vec![container("worker", "exited", "Exited (1) 1 minute ago"), container("old", "exited", "Exited (1) 3 weeks ago")]);
    let mut latest = container("web", "running", "Up");
    latest.image = "nginx".into();
    o.containers.push(latest);
    let found = run(EngineKind::Docker, &o, &Gathered::default());
    assert_eq!(found.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["crashed:worker", "crashed:old", "unpinnedImage:nginx"]);
    assert_eq!(found, run(EngineKind::Docker, &o, &Gathered::default()), "the same facts give the same insights");
    assert!(same_id("abcdef123456", "abcdef1234567890"));
    assert!(!same_id("abc", "abcdef"));
    assert_eq!(status_exit_code("Restarting (3) 2 seconds ago"), Some(3));
    assert_eq!(bytes(1536 * MB), "1.5 GB");
}
