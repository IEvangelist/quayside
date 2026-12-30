use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use super::{facts::Cell, fix::Fix, *};
use crate::engine::{Backend, RunSpec, error::EngineError, model::EngineKind::*, remote::info::HostFacts};

/// A Windows PC with an x64 processor, a WSL whose restart policies all apply, and no detection.
fn windows() -> Context {
    Context { os: Os::Windows, arch: "amd64", wslc_restart: |_| None, detected: HashMap::new(), remotes: Vec::new(), images: HashMap::new() }
}

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-portability-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse_in(yaml: &str, dir: &Path) -> Project {
    compose::parse_lenient(yaml, &dir.join("compose.yaml"), dir, &HashMap::new()).unwrap().0
}

fn verdict(word: &str) -> Verdict {
    match word {
        "blocker" => Verdict::Blocker,
        "issue" => Verdict::Issue,
        "unchecked" => Verdict::Unchecked,
        "note" => Verdict::Note,
        "works" => Verdict::Works,
        other => panic!("{other} isn't a verdict"),
    }
}

fn inspect(name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(repo("tests/fixtures/container-ops").join(name)).unwrap()).unwrap()
}

/// The remote engine a fixture's second line describes (`# remote: podman linux/arm64 rootless`),
/// else Docker Engine on an x64 Linux host that applies limits and has no GPUs. `unread` is one
/// no test has read yet; `nvidia` lists NVIDIA's runtime; `no-limits` applies none.
fn remote_for(text: &str) -> RemoteTarget {
    let words: Vec<&str> = text.lines().nth(1).and_then(|l| l.strip_prefix("# remote: ")).map(|l| l.split_whitespace().collect()).unwrap_or_default();
    let kind = if words.contains(&"podman") { Podman } else { Docker };
    let has = |w: &str| words.contains(&w);
    let facts = (!has("unread")).then(|| HostFacts {
        os: "linux".into(),
        arch: words.iter().find_map(|w| w.strip_prefix("linux/")).unwrap_or("amd64").into(),
        rootless: has("rootless"),
        cgroup: Some(2),
        limits: Some(!has("no-limits")),
        runtimes: if has("nvidia") { vec!["nvidia".into(), "runc".into()] } else { vec!["runc".into()] },
        cdi_devices: Vec::new(),
        lists_gpus: kind == Docker,
        system: Some("Ubuntu 24.04.1 LTS".into()),
        read_ms: 1,
    });
    RemoteTarget { id: "3f9a0c1e".into(), name: "build-box".into(), label: "dev@build-box".into(), host: "build-box".into(), kind, facts }
}

/// Image platforms as Check Images would have found them.
fn looked_up() -> HashMap<String, Vec<String>> {
    HashMap::from([
        ("quayside-test/amd64-only:1".to_string(), vec!["linux/amd64".to_string()]),
        ("nginx:1.29-alpine".to_string(), vec!["linux/amd64".to_string(), "linux/arm64".to_string()]),
    ])
}

/// The Windows PC with a remote engine and what Check Images found.
fn with_remote(target: RemoteTarget) -> Context {
    Context { remotes: vec![target], images: looked_up(), ..windows() }
}

#[test]
fn each_fixture_reads_as_its_first_line_says() {
    let mut covered = BTreeSet::new();
    for entry in fs::read_dir(repo("tests/fixtures/portability")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let header = text.lines().next().unwrap().trim_start_matches("# ");
        let (key, cells) = header.split_once(": ").unwrap();
        let project = compose::parse_lenient(&text, &path, path.parent().unwrap(), &HashMap::new()).unwrap().0;
        let target = remote_for(&text);
        let column = target.column();
        let report = super::project(&project, &with_remote(target));
        assert_eq!(report.columns.last(), Some(&column), "{}: the remote engine's column comes last", path.display());
        let row = report.rows.iter().find(|r| r.key == key).unwrap_or_else(|| panic!("{}: no {key} row in {:?}", path.display(), report.rows));
        for cell in cells.split_whitespace() {
            let (engine, word) = cell.split_once('=').unwrap();
            let id = if engine == "remote" { column.clone() } else { engine.to_string() };
            let at = report.columns.iter().position(|c| *c == id).unwrap_or_else(|| panic!("{}: no {engine} column", path.display()));
            assert_eq!(row.verdicts[at], verdict(word), "{}: {engine}", path.display());
            let found = report.column(&id).unwrap().findings.iter().any(|f| f.key == key);
            assert_eq!(found, row.verdicts[at] != Verdict::Works, "{}: a finding on {engine} exactly when it isn't Works", path.display());
        }
        covered.insert(key.to_string());
    }
    let keys: BTreeSet<String> = FACTS.iter().map(|f| f.key.id().to_string()).collect();
    assert_eq!(covered, keys, "every fact has a fixture");
}

#[test]
fn the_docs_table_is_the_facts_table() {
    let doc = fs::read_to_string(repo("../docs/compatibility.md")).unwrap().replace("\r\n", "\n");
    let section = doc.split("\n## Portability\n").nth(1).expect("docs/compatibility.md has a Portability section");
    let table: Vec<&str> = section.lines().skip_while(|l| !l.starts_with('|')).take_while(|l| l.starts_with('|')).collect();
    assert_eq!(
        table.join("\n") + "\n",
        facts::markdown(),
        "docs/compatibility.md's Portability table differs from facts::FACTS; paste facts::markdown() there"
    );
}

#[test]
fn the_matrix_says_the_same_about_compose_options() {
    let doc = fs::read_to_string(repo("../docs/compatibility.md")).unwrap();
    let row = doc.lines().find(|l| l.starts_with("| Compose override files")).expect("the Compose options row");
    let cells: Vec<&str> = row.split('|').map(str::trim).collect();
    let except = |cell: &str| -> BTreeSet<String> {
        let list = cell.split("except ").nth(1).unwrap_or_default();
        list.replace(" and ", ", ")
            .split(", ")
            .map(|w| w.trim_matches('`').trim())
            .map(|w| match w {
                "restart policies" => "restart".to_string(),
                "health checks" => "healthcheck".to_string(),
                other => other.replace('_', "-"),
            })
            .collect()
    };
    let not_works = |engine: EngineKind, keys: &[Key]| -> BTreeSet<String> {
        keys.iter().filter(|k| facts::fact(**k).cell(engine).on(engine_os(engine, Os::Windows)).0 != Verdict::Works).map(|k| k.id().to_string()).collect()
    };
    let wslc = [Key::Privileged, Key::Init, Key::ReadOnly, Key::SecurityOpt, Key::Sysctls, Key::Devices, Key::Restart, Key::Healthcheck];
    assert_eq!(not_works(Wslc, &wslc), except(cells[2]), "WSL Containers' cell: {}", cells[2]);
    let apple = [Key::Privileged, Key::Init, Key::ReadOnly, Key::Sysctls, Key::Devices, Key::Restart, Key::Healthcheck];
    assert_eq!(not_works(Apple, &apple), except(cells[5]), "Apple's cell: {}", cells[5]);
}

#[test]
fn wsl_containers_refuses_what_the_facts_say_and_docker_and_podman_take_it() {
    let other = if cfg!(target_arch = "aarch64") { "linux/amd64" } else { "linux/arm64" };
    type Set = Box<dyn Fn(&mut RunSpec)>;
    let cases: [(Key, Set); 7] = [
        (Key::Privileged, Box::new(|s| s.privileged = true)),
        (Key::Init, Box::new(|s| s.init = true)),
        (Key::ReadOnly, Box::new(|s| s.read_only = true)),
        (Key::SecurityOpt, Box::new(|s| s.security_opt = vec!["no-new-privileges".into()])),
        (Key::Sysctls, Box::new(|s| s.sysctls = vec![("net.core.somaxconn".into(), "1024".into())])),
        (Key::Devices, Box::new(|s| s.devices = vec!["/dev/fuse".into()])),
        (Key::Platform, Box::new(move |s| s.platform = Some(other.into()))),
    ];
    for (key, set) in cases {
        let mut spec = RunSpec { image: "alpine:3.21".into(), ..Default::default() };
        set(&mut spec);
        for kind in [Wslc, Docker, Podman] {
            let built = Backend { kind, exe: "engine".into(), prefix: Vec::new() }.args_spec(&spec, false);
            let fact = facts::fact(key).cell(kind).on(engine_os(kind, Os::Windows)).0;
            assert_eq!(matches!(built, Err(EngineError::Unsupported(_))), fact == Verdict::Blocker, "{key:?} on {kind:?}: {built:?}");
        }
    }
}

#[test]
fn gpus_follow_what_the_engine_layer_gives() {
    use crate::engine::gpus::args;
    let blocks = |key: Key, engine: EngineKind| facts::fact(key).cell(engine).on(Os::Windows).0 == Verdict::Blocker;
    let devices = Gpus::Devices(vec!["0".into()]);
    for kind in facts::ENGINES {
        assert_eq!(args(kind, &devices, None).is_err(), blocks(Key::GpuDevices, kind), "GPUs by ID on {kind:?}");
        assert_eq!(args(kind, &Gpus::All, None).is_err(), blocks(Key::Gpus, kind), "every GPU on {kind:?}");
    }
}

#[test]
fn facts_that_follow_a_capability_agree_with_it() {
    for fact in FACTS.iter().filter(|f| f.capability.is_some()) {
        let (feature, _) = fact.capability.unwrap();
        for kind in facts::ENGINES {
            let capability =
                crate::engine::capabilities(kind).into_iter().find(|c| c.feature == feature).unwrap_or_else(|| panic!("{kind:?} has no {feature}"));
            if matches!(capability.support, Support::Unsupported { .. }) {
                for os in [Os::Windows, Os::Mac, Os::Linux] {
                    assert_ne!(fact.cell(kind).on(os).0, Verdict::Works, "{feature} is unsupported on {kind:?}, so {:?} can't say Works", fact.key);
                }
            }
        }
    }
}

#[test]
fn every_cell_explains_itself_in_one_plain_sentence() {
    for fact in FACTS {
        for cell in fact.cells {
            let texts = match cell {
                Cell::Always(_, why) => vec![why],
                Cell::ByOs { windows, mac, linux } => vec![windows.1, mac.1, linux.1],
            };
            for why in texts {
                assert!(why.ends_with('.') && why.chars().next().is_some_and(char::is_uppercase), "{:?}: {why}", fact.key);
                assert!(!why.contains(['—', '“', '”', '’', '…']), "{:?}: plain punctuation in {why}", fact.key);
            }
        }
    }
}

#[test]
fn a_clean_app_is_ready_everywhere_but_apples_name_lookups() {
    let dir = temp("clean");
    let project =
        parse_in("services:\n  web:\n    image: nginx:1.29-alpine\n    ports:\n      - \"127.0.0.1:8080:80\"\n  api:\n    image: node:22-alpine\n", &dir);
    let report = super::project(&project, &windows());
    assert_eq!(report.engines.iter().map(|e| e.engine).collect::<Vec<_>>(), [Wslc, Docker, Podman, Apple], "the engines this PC runs come first");
    for e in &report.engines[..3] {
        assert_eq!((e.status, e.findings.len()), (Status::Ready, 0), "{:?}", e.engine);
        assert!(e.here && e.caveat.is_none());
    }
    let apple = report.engine(Apple).unwrap();
    assert_eq!((apple.status, apple.counts.unchecked), (Status::Unchecked, 1));
    assert!(!apple.here && apple.caveat.as_deref().unwrap().contains("Macs with Apple silicon"));
    assert_eq!(report.checked, FACTS.len());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn findings_say_who_what_why_and_the_way_out() {
    let dir = temp("findings");
    let project = parse_in(
        "services:\n  web:\n    image: nginx:1.29-alpine\n    privileged: true\n    restart: always\n  worker:\n    image: alpine:3.21\n    privileged: true\n    depends_on:\n      db:\n        condition: service_healthy\n  db:\n    image: postgres:17-alpine\n    healthcheck:\n      test: [\"CMD-SHELL\", \"pg_isready\"]\n",
        &dir,
    );
    let report = super::project(&project, &windows());
    let wslc = report.engine(Wslc).unwrap();
    assert_eq!((wslc.status, wslc.counts.blockers), (Status::Blockers, 1), "{:#?}", wslc.findings);
    let privileged = &wslc.findings[0];
    assert_eq!((privileged.key, privileged.title.as_str()), ("privileged", "web and worker run privileged"));
    assert_eq!(privileged.detail, "WSL Containers has no way to run privileged containers.");
    assert_eq!(privileged.fix, "Remove privileged: true if web and worker work without it, or run the app on Docker Engine or Podman.");
    assert_eq!(privileged.fixes, ["remove:web:privileged", "remove:worker:privileged"]);
    assert_eq!(privileged.fix_title.as_deref(), Some("Remove privileged: true from web and worker"));

    let apple = report.engine(Apple).unwrap();
    let keys: Vec<(&str, Verdict)> = apple.findings.iter().map(|f| (f.key, f.verdict)).collect();
    assert_eq!(
        keys,
        [
            ("privileged", Verdict::Blocker),
            ("health-gate", Verdict::Blocker),
            ("restart", Verdict::Issue),
            ("healthcheck", Verdict::Issue),
            ("names", Verdict::Unchecked),
        ]
    );
    let gate = &apple.findings[1];
    assert_eq!(gate.title, "worker waits for db to be healthy");
    assert_eq!(gate.snippet.as_deref(), Some("depends_on:\n  db:\n    condition: service_started"));
    assert!(gate.fixes.is_empty(), "the snippet changes what happens on every engine, so Quayside doesn't make it itself");
    assert_eq!(apple.findings[2].detail, "web sets restart: always. Apple's containers don't restart on their own, so Quayside leaves the policy off.");
    let rows: Vec<(&str, Vec<Verdict>)> = report.rows.iter().map(|r| (r.key, r.verdicts.clone())).collect();
    use Verdict::{Blocker as B, Issue as I, Unchecked as U, Works as W};
    assert_eq!(
        rows,
        [
            ("privileged", vec![B, W, W, B]),
            ("restart", vec![W, W, W, I]),
            ("healthcheck", vec![W, W, W, I]),
            ("health-gate", vec![W, W, W, B]),
            ("names", vec![W, W, W, U]),
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

fn old_wsl(policy: &str) -> Option<(Option<&'static str>, String)> {
    Some((
        Some("always"),
        format!("WSL Containers 3.0.5 only supports restart: always, so restart: {policy} became always. WSL 3.1 or later supports {policy}."),
    ))
}

#[test]
fn an_older_wsl_says_what_it_does_with_a_restart_policy() {
    let dir = temp("restart");
    let project = parse_in("services:\n  web:\n    image: nginx:1.29-alpine\n    restart: unless-stopped\n", &dir);
    let report = super::project(&project, &Context { wslc_restart: old_wsl, ..windows() });
    let finding = &report.engine(Wslc).unwrap().findings[0];
    assert_eq!((finding.key, finding.verdict), ("restart", Verdict::Issue));
    assert!(finding.detail.ends_with("so restart: unless-stopped became always. WSL 3.1 or later supports unless-stopped."), "{}", finding.detail);
    assert_eq!(finding.fix, "Update WSL to 3.1 or later, which applies every policy.");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn detection_settles_what_the_facts_leave_unchecked() {
    let dir = temp("detected");
    let project = parse_in("services:\n  api:\n    image: node:22-alpine\n    mem_limit: 512m\n", &dir);
    let limits = |detected: &[Detected]| {
        let report = super::project(&project, &windows().with_detected(detected));
        report.engine(Podman).unwrap().findings.iter().find(|f| f.key == "limits").map(|f| (f.verdict, f.detail.clone()))
    };
    assert_eq!(limits(&[]).map(|f| f.0), Some(Verdict::Unchecked), "nothing detected: not checked");
    let rootless = Detected {
        kind: Podman,
        capabilities: vec![
            DetectedCapability {
                feature: "containers.limits".into(),
                support: "unsupported".into(),
                reason: Some(format!("This Podman machine runs rootless.{}", "!".repeat(1000))),
            },
            DetectedCapability { feature: "something.else".into(), support: "unsupported".into(), reason: Some("ignored".into()) },
        ],
    };
    let (verdict, detail) = limits(std::slice::from_ref(&rootless)).unwrap();
    assert_eq!(verdict, Verdict::Blocker);
    assert!(detail.starts_with("This Podman machine runs rootless.") && detail.chars().count() <= 400, "the window's reason, cut short: {detail}");
    let rootful =
        Detected { kind: Podman, capabilities: vec![DetectedCapability { feature: "containers.limits".into(), support: "available".into(), reason: None }] };
    assert_eq!(limits(&[rootful]), None, "a rootful machine applies them");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn engines_elsewhere_are_checked_for_their_own_os() {
    let dir = temp("elsewhere");
    let project =
        parse_in("services:\n  web:\n    image: nginx:1.29-alpine\n    volumes:\n      - C:\\site:/usr/share/nginx/html\n    network_mode: host\n", &dir);
    let mac = Context { os: Os::Mac, arch: "arm64", ..windows() };
    let report = super::project(&project, &mac);
    assert_eq!(report.engines.iter().map(|e| (e.engine, e.here)).collect::<Vec<_>>(), [(Docker, true), (Podman, true), (Apple, true), (Wslc, false)]);
    let verdict = |engine: EngineKind, key: &str| report.engine(engine).unwrap().findings.iter().find(|f| f.key == key).map(|f| f.verdict);
    assert_eq!(verdict(Docker, "windows-path"), Some(Verdict::Blocker), "Docker Engine on a Mac has no C: drive");
    assert_eq!(verdict(Wslc, "windows-path"), None, "WSL Containers runs on Windows, where it's a folder");
    assert_eq!(verdict(Docker, "network-host"), Some(Verdict::Issue), "the VM's network on a Mac");
    let linux = super::project(&project, &Context { os: Os::Linux, ..windows() });
    assert_eq!(linux.engine(Docker).unwrap().findings.iter().find(|f| f.key == "network-host"), None, "the host's own network on Linux");
    assert!(report.engine(Wslc).unwrap().caveat.as_deref().unwrap().starts_with("WSL Containers runs on Windows only"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn windows_paths_are_read_as_the_file_writes_them() {
    let dir = temp("paths");
    let inside = dir.join("web").to_string_lossy().into_owned();
    let yaml = format!(
        "services:\n  web:\n    image: nginx:1.29-alpine\n    volumes:\n      - ./site:/site\n      - C:\\elsewhere\\data:/data\n      - {inside}:/web:ro\n      - type: bind\n        source: D:/cache\n        target: /cache\n"
    );
    let project = parse_in(&yaml, &dir);
    let w = &subject::from_project(&project).workloads[0];
    let found: Vec<(&str, bool)> = w.windows_binds.iter().map(|(raw, _, inside)| (raw.as_str(), *inside)).collect();
    let mut want = vec![(r"C:\elsewhere\data", false)];
    if cfg!(windows) {
        want.push((inside.as_str(), true));
    }
    want.push(("D:/cache", false));
    assert_eq!(found, want, "./site works anywhere as written");
    let report = super::project(&project, &windows());
    let finding = report.engine(Apple).unwrap().findings.iter().find(|f| f.key == "windows-path").unwrap();
    let fixes: Vec<String> = if cfg!(windows) { vec!["relative:web:1".into()] } else { Vec::new() };
    assert_eq!(finding.fixes, fixes, "only a path inside the app's folder has a relative form");
    for (path, windows) in [
        ("/run/desktop/mnt/host/c/src", true),
        ("/mnt/d/data", true),
        (r"\\server\share", true),
        ("/mnt/wsl/x", false),
        ("/srv/data", false),
        ("./data", false),
    ] {
        assert_eq!(subject::windows_path(path), windows, "{path}");
    }
    for (text, may) in [
        ("      - C:\\data:/data\n", true),
        ("      - \"D:/x:/y\"\n", true),
        ("        source: 'e:\\x'\n", true),
        ("    volumes: [C:/x:/x]\n", true),
        ("      - \"\\\\\\\\server\\\\share:/s\"\n", true),
        ("      DATABASE_URL: postgres://app@db:5432/app\n      PEER: http://svc-001:8080\n    ports: [\"8080:80/tcp\"]\n      - ./data:/data\n", false),
    ] {
        assert_eq!(subject::may_hold_windows_path(text), may, "{text}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn containers_are_checked_from_their_inspect() {
    let inspect = inspect("docker-29.10.2-inspect.json");
    let report = container(&inspect, &windows(), false);
    assert_eq!((report.kind, report.name.as_str(), report.file.as_deref()), (SubjectKind::Container, "qsops-probe-full", None));
    let keys = |engine: EngineKind| report.engine(engine).unwrap().findings.iter().map(|f| (f.key, f.verdict)).collect::<Vec<_>>();
    use Verdict::{Blocker as B, Issue as I, Note as N};
    assert_eq!(keys(Wslc), [("init", B), ("security-opt", B), ("sysctls", B), ("extra-hosts", N)]);
    assert_eq!(
        keys(Apple),
        [
            ("sysctls", B),
            ("windows-path", B),
            ("security-opt", I),
            ("restart", I),
            ("healthcheck", I),
            ("hostname", I),
            ("anonymous-volume", I),
            ("fractional-cpus", N),
            ("extra-hosts", N),
        ]
    );
    assert!(report.engines.iter().flat_map(|e| &e.findings).all(|f| f.fixes.is_empty()), "a container has no file to fix");

    // Move recreates it without what it can't carry, and says so instead.
    let moving = container(&inspect, &windows(), true);
    let wslc = moving.engine(Wslc).unwrap();
    assert_eq!(wslc.findings.iter().map(|f| (f.key, f.verdict)).collect::<Vec<_>>(), [("left-out", I)]);
    assert_eq!(
        wslc.findings[0].detail,
        "Move recreates qsops-probe-full from its ports, environment, mounts, command, restart policy, limits, labels, health check and networks, so it leaves out init, security_opt, sysctls, hostname, extra_hosts, cap_add, dns, ulimits."
    );
    assert_eq!(moving.engine(Apple).unwrap().counts, Counts { blockers: 1, issues: 4, unchecked: 0, notes: 1 });
}

#[test]
fn wsl_containers_own_inspect_reads_too() {
    let inspect = inspect("wslc-3.1.0-inspect.json");
    let report = container(&inspect, &windows(), true);
    assert_eq!(report.name, "qsops-probe-m");
    assert_eq!(report.engine(Docker).unwrap().status, Status::Ready);
    let apple = report.engine(Apple).unwrap();
    assert!(
        apple.findings.iter().any(|f| f.key == "windows-path" && f.detail.contains(r"C:\quayside-builds\w1-container-ops\probe-bind")),
        "{:#?}",
        apple.findings
    );
    assert!(apple.findings.iter().all(|f| f.key != "hostname"), "Move doesn't carry a host name either way");

    // Run as it is, a host name it may have set can't be read from WSL Containers' details.
    let as_is = container(&inspect, &windows(), false);
    let host = as_is.engine(Apple).unwrap().findings.iter().find(|f| f.key == "hostname").unwrap();
    assert_eq!((host.verdict, host.title.as_str()), (Verdict::Unchecked, "qsops-probe-m's host name isn't known"));
    assert!(host.detail.starts_with("Its details don't include a host name"), "{}", host.detail);
    assert!(as_is.engine(Docker).unwrap().findings.iter().all(|f| f.key != "hostname"), "Docker Engine applies one, so it doesn't matter there");
}

#[test]
fn podmans_inspect_leaves_kernel_parameters_unknown() {
    // Podman's inspect has an OCIRuntime, and no sysctls whatever the container sets.
    let mut one = match inspect("docker-29.10.2-inspect.json") {
        Value::Array(mut items) => items.remove(0),
        other => other,
    };
    one["OCIRuntime"] = serde_json::json!("crun");
    one["HostConfig"].as_object_mut().unwrap().remove("Sysctls");
    let report = container(&one, &windows(), false);
    let wslc = report.engine(Wslc).unwrap().findings.iter().find(|f| f.key == "sysctls").unwrap();
    assert_eq!((wslc.verdict, wslc.title.as_str()), (Verdict::Unchecked, "qsops-probe-full's kernel parameters aren't known"));
    assert!(wslc.detail.starts_with("Podman doesn't report"), "{}", wslc.detail);
    assert!(report.engine(Docker).unwrap().findings.iter().all(|f| f.key != "sysctls"), "Docker Engine applies them, so it doesn't matter there");
    let moving = container(&one, &windows(), true);
    assert!(moving.engines.iter().flat_map(|e| &e.findings).all(|f| f.key != "sysctls"), "Move doesn't carry them either way");
}

// ───────────── Remote engines ─────────────

fn recorded(name: &str) -> String {
    fs::read_to_string(repo("tests/fixtures/remote-info").join(name)).unwrap()
}

fn target(kind: EngineKind, facts: Option<HostFacts>) -> RemoteTarget {
    RemoteTarget { id: "3f9a0c1e".into(), name: "build-box".into(), label: "dev@build-box".into(), host: "build-box".into(), kind, facts }
}

fn on_remote<'a>(report: &'a Report, key: &str) -> Option<&'a Finding> {
    report.column("remote:3f9a0c1e").unwrap().findings.iter().find(|f| f.key == key)
}

#[test]
fn a_remote_engine_is_a_column_after_this_computers() {
    let dir = temp("remote-columns");
    let project = parse_in("services:\n  web:\n    image: nginx:1.29-alpine\n    privileged: true\n", &dir);
    let facts = crate::engine::remote::info::from_docker(&recorded("docker-29-linux-arm64.json"));
    let report = super::project(&project, &with_remote(target(Docker, facts)));
    assert_eq!(report.columns, ["wslc", "docker", "podman", "apple", "remote:3f9a0c1e"]);
    let ids: Vec<&str> = report.engines.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["wslc", "docker", "podman", "apple", "remote:3f9a0c1e"], "this computer's engines first, then each remote engine");
    assert_eq!(report.rows[0].verdicts, [Verdict::Blocker, Verdict::Works, Verdict::Works, Verdict::Blocker, Verdict::Works]);
    let remote = report.column("remote:3f9a0c1e").unwrap();
    assert_eq!((remote.engine, remote.here, remote.status), (Docker, false, Status::Ready));
    let column = remote.remote.as_ref().unwrap();
    assert_eq!((column.name.as_str(), column.label.as_str(), column.summary.as_deref()), ("build-box", "dev@build-box", Some("linux/arm64, cgroup v2")));
    assert_eq!(remote.caveat.as_deref(), Some("From build-box's docker info: linux/arm64, cgroup v2."));
    assert_eq!(report.engine(Docker).map(|e| e.id.as_str()), Some("docker"), "Docker Engine here, not the one on build-box");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn what_a_recorded_host_said_decides_its_column() {
    let dir = temp("remote-facts");
    let project = parse_in(
        "services:\n  ollama:\n    image: ollama/ollama:0.13\n    gpus: all\n    privileged: true\n    mem_limit: 512m\n  tool:\n    image: alpine:3.21\n    platform: linux/amd64\n",
        &dir,
    );
    let check = |kind: EngineKind, file: &str| {
        let facts =
            if kind == Docker { crate::engine::remote::info::from_docker(&recorded(file)) } else { crate::engine::remote::info::from_podman(&recorded(file)) };
        super::project(&project, &with_remote(target(kind, facts)))
    };
    let verdict = |report: &Report, key: &str| on_remote(report, key).map(|f| f.verdict);

    // Docker Engine on an x64 host without NVIDIA's runtime.
    let plain = check(Docker, "docker-29-linux-amd64.json");
    assert_eq!(verdict(&plain, "gpus"), Some(Verdict::Blocker));
    let gpus = on_remote(&plain, "gpus").unwrap();
    assert!(gpus.detail.contains("build-box's docker info lists no NVIDIA runtime and no CDI device"), "{}", gpus.detail);
    assert!(gpus.fix.starts_with("Install NVIDIA's Container Toolkit on build-box"), "{}", gpus.fix);
    assert_eq!(verdict(&plain, "limits"), None, "it applies them");
    assert_eq!(verdict(&plain, "privileged"), None, "rootful: as written");
    assert_eq!(verdict(&plain, "platform"), None, "amd64 is its own processor");

    // With NVIDIA's runtime, or a GPU it found through CDI.
    assert_eq!(verdict(&check(Docker, "docker-29-linux-amd64-nvidia.json"), "gpus"), None);
    assert_eq!(verdict(&check(Docker, "docker-29-linux-amd64-cdi.json"), "gpus"), None);

    // On an arm64 host, an amd64 platform needs emulation, which isn't checked.
    let arm = check(Docker, "docker-29-linux-arm64.json");
    assert_eq!(verdict(&arm, "platform"), Some(Verdict::Unchecked));
    assert!(
        on_remote(&arm, "platform")
            .unwrap()
            .detail
            .ends_with("It starts only if build-box emulates that processor (QEMU through binfmt_misc), which isn't checked.")
    );

    // Rootless Podman: privileged means the user's rights, and its info lists no GPUs.
    let podman = check(Podman, "podman-5-linux-amd64-rootless.json");
    let privileged = on_remote(&podman, "privileged").unwrap();
    assert_eq!(privileged.verdict, Verdict::Note);
    assert!(
        privileged.detail.ends_with("Podman on build-box is rootless, so a privileged container gets only the rights of the user it runs as."),
        "{}",
        privileged.detail
    );
    assert_eq!(verdict(&podman, "gpus"), Some(Verdict::Unchecked));
    assert_eq!(verdict(&podman, "limits"), None, "systemd delegated cpu and memory");
    let mut info: Value = serde_json::from_str(&recorded("podman-5-linux-amd64-rootless.json")).unwrap();
    info["host"]["cgroupControllers"] = serde_json::json!(["memory", "pids"]);
    let undelegated = super::project(&project, &with_remote(target(Podman, crate::engine::remote::info::from_podman(&info.to_string()))));
    let limits = on_remote(&undelegated, "limits").unwrap();
    assert_eq!(limits.verdict, Verdict::Blocker, "Podman refuses what it can't apply");
    assert!(limits.fix.contains("Delegate the cpu and memory cgroup controllers"), "{}", limits.fix);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_remote_engine_saved_before_quayside_kept_its_hosts_details_says_not_checked() {
    let dir = crate::persist::fixtures::state_dir(&[("v0.12.0/remote-engines.json", "remote-engines.json")]);
    let saved = crate::engine::remote::load_from(&dir);
    let ctx = Context { images: looked_up(), ..windows() }.with_remotes(&saved);
    assert_eq!(ctx.remotes.len(), 2);
    let project_dir = temp("remote-unread");
    let project = parse_in("services:\n  ollama:\n    image: ollama/ollama:0.13\n    gpus: all\n    cpus: 2\n", &project_dir);
    let report = super::project(&project, &ctx);
    for column in ["remote:3f9a0c1e", "remote:77c2b9d0"] {
        let e = report.column(column).unwrap();
        assert!(
            e.caveat.as_deref().unwrap().contains("hasn't read") && e.caveat.as_deref().unwrap().ends_with("Test Connection reads them."),
            "{:?}",
            e.caveat
        );
        let keys: Vec<(&str, Verdict)> = e.findings.iter().map(|f| (f.key, f.verdict)).collect();
        assert_eq!(keys, [("image-platform", Verdict::Unchecked), ("gpus", Verdict::Unchecked), ("limits", Verdict::Unchecked)], "{column}");
        assert!(e.findings.iter().all(|f| f.fix.starts_with("Test Connection reads")), "{:#?}", e.findings);
        assert_eq!(e.status, Status::Unchecked);
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&project_dir);
}

#[test]
fn a_folder_on_this_computer_is_a_blocker_exactly_when_up_refuses_it() {
    let remote = crate::engine::remote::RemoteRef { id: "3f9a0c1e".into(), name: "build-box".into(), host: "build-box".into() };
    let ctx = with_remote(target(Docker, crate::engine::remote::info::from_docker(&recorded("docker-29-linux-amd64.json"))));
    let mut checked = 0;
    for entry in fs::read_dir(repo("tests/fixtures/portability")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let project = compose::parse_lenient(&text, &path, path.parent().unwrap(), &HashMap::new()).unwrap().0;
        let report = super::project(&project, &ctx);
        let blocked = ["local-bind", "windows-path"].iter().any(|k| on_remote(&report, k).is_some_and(|f| f.verdict == Verdict::Blocker));
        assert_eq!(crate::engine::remote::check_project_mounts(&remote, &project).is_err(), blocked, "{}", path.display());
        checked += 1;
    }
    assert!(checked > 20);
    let dir = temp("remote-binds");
    let on_host = parse_in(
        "services:\n  web:\n    image: nginx\n    volumes:\n      - /srv/site:/usr/share/nginx/html\n      - /var/run/docker.sock:/var/run/docker.sock\n",
        &dir,
    );
    let report = super::project(&on_host, &ctx);
    assert!(on_remote(&report, "local-bind").is_none(), "a path on the host is the host's");
    assert_eq!(on_remote(&report, "docker-socket").map(|f| f.verdict), Some(Verdict::Note), "build-box's own Docker");
    let local = parse_in("services:\n  web:\n    image: nginx\n    volumes:\n      - ./site:/site:ro\n      - ./conf:/etc/nginx/conf.d\n", &dir);
    let finding = on_remote(&super::project(&local, &ctx), "local-bind").unwrap().clone();
    assert_eq!(finding.title, "web mounts ./site, ./conf from this computer", "the ask before switching names them");
    assert!(finding.detail.starts_with("web mounts ./site, ./conf. Files and folders on this computer don't reach build-box"), "{}", finding.detail);
    assert_eq!(finding.fix, "Use a named volume, or a folder on build-box like /srv/app.");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn published_ports_say_where_they_open() {
    let path = repo("tests/fixtures/portability/ports-on-host.yaml");
    let project = compose::parse_lenient(&fs::read_to_string(&path).unwrap(), &path, path.parent().unwrap(), &HashMap::new()).unwrap().0;
    let report = super::project(&project, &with_remote(target(Docker, None)));
    let ports = on_remote(&report, "ports-on-host").unwrap();
    assert_eq!((ports.verdict, ports.title.as_str()), (Verdict::Note, "web and db publish ports on build-box"));
    assert_eq!(ports.detail, "web publishes build-box:8080. db publishes 127.0.0.1:5432. They open on build-box, not on this computer.");
    assert_eq!(
        ports.fix,
        "Open it at build-box:8080, or use Forward to This Computer on the Ports page to open it at localhost. 127.0.0.1:5432 opens on build-box's own loopback, which only build-box reaches; Forward to This Computer on the Ports page brings it here."
    );
    assert!(on_remote(&report, "port-default").is_none(), "one note about the ports, not two");
    assert!(report.engine(Docker).unwrap().findings.iter().any(|f| f.key == "port-default"), "here, the note stays");
}

#[test]
fn images_without_the_hosts_processor_block_and_unknown_ones_ask() {
    let dir = temp("remote-images");
    let project = parse_in(
        "services:\n  api:\n    image: quayside-test/amd64-only:1\n  web:\n    image: nginx:1.29-alpine\n  db:\n    image: postgres:17-alpine\n  built:\n    build: ./built\n    image: shop-built:1\n",
        &dir,
    );
    let arm = crate::engine::remote::info::from_docker(&recorded("docker-29-linux-arm64.json"));
    let report = super::project(&project, &with_remote(target(Docker, arm)));
    let e = report.column("remote:3f9a0c1e").unwrap();
    let images: Vec<(&str, Verdict, Vec<&str>)> =
        e.findings.iter().filter(|f| f.key == "image-platform").map(|f| (f.title.as_str(), f.verdict, f.services.iter().collect())).collect();
    assert_eq!(
        images,
        [
            ("api runs an image without linux/arm64", Verdict::Blocker, vec!["api"]),
            ("Whether db's image comes for arm64 isn't known", Verdict::Unchecked, vec!["db"]),
        ],
        "nginx comes for arm64, and a service built here is built there"
    );
    let blocker = e.findings.iter().find(|f| f.verdict == Verdict::Blocker).unwrap();
    assert!(
        blocker
            .detail
            .starts_with("api runs quayside-test/amd64-only:1 (linux/amd64). build-box runs linux/arm64, so such an image stops with exec format error"),
        "{}",
        blocker.detail
    );
    // A host with this computer's processor runs what runs here.
    let x64 = super::project(&project, &with_remote(target(Docker, crate::engine::remote::info::from_docker(&recorded("docker-29-linux-amd64.json")))));
    assert!(on_remote(&x64, "image-platform").is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn podman_on_another_computer_cant_build_a_folder_here() {
    let dir = temp("remote-build");
    let project = parse_in("services:\n  api:\n    build: ./api\n    image: shop-api:latest\n", &dir);
    let rootful = crate::engine::remote::info::from_podman(&recorded("podman-5-linux-amd64-rootful.json"));
    let finding = on_remote(&super::project(&project, &with_remote(target(Podman, rootful))), "build-here").unwrap().clone();
    assert_eq!((finding.verdict, finding.title.as_str()), (Verdict::Blocker, "api builds from a folder on this computer"));
    assert_eq!(finding.fix, "Build api here and push the image to a registry build-box pulls from, or use Docker Engine on build-box.");
    let docker = super::project(&project, &with_remote(target(Docker, None)));
    assert!(on_remote(&docker, "build-here").is_none(), "Docker Engine's CLI sends the folder");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn podman_containers_kernel_parameters_come_from_the_command_that_made_them() {
    // Podman 5.8.9 applies --sysctl, but neither its inspect nor its Docker-compatible API reports it.
    let compat = inspect("podman-5.8.9-compat-inspect-api.json");
    assert!(compat.pointer("/HostConfig/Sysctls").is_none(), "the compatible API leaves them out too, so Quayside doesn't ask it");
    let cli = inspect("podman-5.8.9-inspect-sysctl.json");
    let w = subject::from_inspect(&cli[0]);
    assert_eq!(w.sysctls, ["net.core.somaxconn", "net.ipv4.ip_unprivileged_port_start"]);
    assert!(!w.sysctls_unread);
    let report = container(&cli, &windows(), false);
    assert_eq!(
        report.engine(Wslc).unwrap().findings.iter().find(|f| f.key == "sysctls").map(|f| f.verdict),
        Some(Verdict::Blocker),
        "settled from the command"
    );
    let api = inspect("podman-5.8.9-inspect-api.json");
    assert!(subject::from_inspect(&api[0]).sysctls_unread, "made through the API, which keeps no command");
    let mut quoted = cli[0].clone();
    quoted["Config"]["CreateCommand"] =
        serde_json::json!(["podman", "run", "--sysctl=net.core.somaxconn=1024", "docker.io/library/alpine:3.21", "sh", "-c", "--sysctl kernel.x=1"]);
    assert_eq!(subject::create_command_sysctls(&quoted).unwrap(), ["net.core.somaxconn"], "the container's own command isn't read as flags");
}

#[test]
fn a_containers_findings_offer_duplicate_with_this_changed() {
    let inspect = inspect("docker-29.10.2-inspect.json");
    let report = container(&inspect, &windows(), false);
    let wslc = report.engine(Wslc).unwrap();
    let init = wslc.findings.iter().find(|f| f.key == "init").unwrap();
    assert_eq!(init.duplicate, ["drop:init"]);
    assert!(wslc.findings.iter().find(|f| f.key == "extra-hosts").unwrap().duplicate.is_empty(), "a note Duplicate can't change");
    let docker = report.engine(Docker).unwrap();
    if let Some(ports) = docker.findings.iter().find(|f| f.key == "port-default") {
        assert_eq!(ports.duplicate, ["loopback"]);
    }
    let moving = container(&inspect, &windows(), true);
    assert!(moving.engines.iter().flat_map(|e| &e.findings).all(|f| f.duplicate.is_empty()), "Move recreates it; it doesn't duplicate it");
    let dir = temp("duplicate-app");
    let app = super::project(&parse_in("services:\n  web:\n    image: nginx\n    init: true\n", &dir), &windows());
    assert!(app.engines.iter().flat_map(|e| &e.findings).all(|f| f.duplicate.is_empty()), "an app changes its compose file instead");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_engine_is_named_by_its_id_or_a_remote_engines_name() {
    let saved: Vec<crate::engine::remote::RemoteEngine> = serde_json::from_value(serde_json::json!([
        { "id": "3f9a0c1e", "name": "build-box", "kind": "docker", "host": "build-box.lan", "identity": { "kind": "agent" } }
    ]))
    .unwrap();
    assert_eq!(column_named("podman", &saved).unwrap(), "podman");
    assert_eq!(column_named("Build-Box", &saved).unwrap(), "remote:3f9a0c1e");
    assert_eq!(column_named("3f9a0c1e", &saved).unwrap(), "remote:3f9a0c1e");
    assert!(column_named("windows", &saved).unwrap_err().contains("Windows images only"));
    assert_eq!(column_named("nas", &saved).unwrap_err(), "nas isn't an engine. Use wslc, docker, podman or apple, or a remote engine: build-box.");
    assert_eq!(column_named("nas", &[]).unwrap_err(), "nas isn't an engine. Use wslc, docker, podman or apple.");
}

#[test]
fn agents_hear_remote_engines_by_name() {
    let dir = temp("remote-brief");
    let project = parse_in("services:\n  web:\n    image: nginx\n    volumes:\n      - ./site:/site\n", &dir);
    let report = super::project(&project, &with_remote(target(Docker, None)));
    let brief = brief(&report, Some("remote:3f9a0c1e"));
    let engines = brief["engines"].as_array().unwrap();
    assert_eq!(engines.len(), 1);
    assert_eq!((engines[0]["name"].as_str(), engines[0]["remote"]["host"].as_str()), (Some("build-box"), Some("dev@build-box")));
    assert_eq!(engines[0]["status"], "blockers");
    assert_eq!(super::brief(&report, None)["engines"].as_array().unwrap().len(), 5);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn remote_cells_explain_themselves_in_one_plain_sentence() {
    for fact in FACTS {
        if let facts::Remote::Always(_, why) = fact.remote {
            let why = why.replace("{host}", "build-box");
            assert!(why.ends_with('.') && why.chars().next().is_some_and(char::is_uppercase), "{:?}: {why}", fact.key);
            assert!(!why.contains(['—', '“', '”', '’', '…', '{']), "{:?}: plain punctuation in {why}", fact.key);
        }
    }
}

// ───────────── Fixes ─────────────

fn plan(dir: &Path, yaml: &str, ids: &[&str]) -> (fix::Preview, Option<String>) {
    let file = dir.join("compose.yaml");
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    fix::plan_text(&file, yaml, &ids, |text| compose::parse_lenient(text, &file, dir, &HashMap::new()).ok().map(|(p, _)| p)).unwrap()
}

#[test]
fn a_removal_takes_out_the_setting_and_nothing_else() {
    let dir = temp("remove");
    let yaml = "# VPN\r\nname: vpn\r\nservices:\r\n  tunnel:   # the tunnel\r\n    image: alpine:3.21\r\n    # Brings the VPN interface up.\r\n    privileged: true\r\n    sysctls:\r\n      net.ipv4.ip_forward: 1   # route\r\n      net.ipv4.conf.all.src_valid_mark: 1\r\n    devices:\r\n    - /dev/net/tun\r\n    command: [\"sleep\", \"infinity\"]\r\n\r\n  web:\r\n    image: nginx:1.29-alpine\r\n    platform: linux/arm64\r\n";
    let (preview, text) = plan(&dir, yaml, &["remove:tunnel:privileged", "remove:tunnel:sysctls", "remove:tunnel:devices", "remove:web:platform"]);
    assert!(preview.blocked.is_none() && preview.fixes.iter().all(|f| f.refused.is_none()), "{preview:#?}");
    assert_eq!(
        text.unwrap(),
        "# VPN\r\nname: vpn\r\nservices:\r\n  tunnel:   # the tunnel\r\n    image: alpine:3.21\r\n    # Brings the VPN interface up.\r\n    command: [\"sleep\", \"infinity\"]\r\n\r\n  web:\r\n    image: nginx:1.29-alpine\r\n",
        "comments, blank lines and CRLF stay; the indentless devices list goes with its key"
    );
    assert!(preview.diff.iter().any(|l| l.kind == crate::ai::fix::DiffKind::Remove && l.text == "    privileged: true"));
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn a_windows_path_inside_the_folder_becomes_relative() {
    let dir = temp("relative");
    let base = dir.to_string_lossy().into_owned();
    let escaped = base.replace('\\', "\\\\");
    let yaml = format!(
        "services:\n  web:\n    image: nginx:1.29-alpine\n    volumes:\n      - {base}\\site:/usr/share/nginx/html:ro   # the site\n      - \"{escaped}\\\\conf:/etc/nginx/conf.d\"\n      - type: bind\n        source: '{base}\\data'\n        target: /data\n      - C:\\elsewhere:/x\n"
    );
    let (preview, text) = plan(&dir, &yaml, &["relative:web:0", "relative:web:1", "relative:web:2"]);
    assert!(preview.blocked.is_none(), "{preview:#?}");
    assert_eq!(preview.fixes.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["relative:web:0", "relative:web:1", "relative:web:2"], "listed as asked");
    let text = text.unwrap();
    assert!(text.contains("      - ./site:/usr/share/nginx/html:ro   # the site\n"), "{text}");
    assert!(text.contains("      - \"./conf:/etc/nginx/conf.d\"\n"), "{text}");
    assert!(text.contains("        source: './data'\n"), "{text}");
    assert!(text.contains("      - C:\\elsewhere:/x\n"), "a path outside the folder stays");
    let (outside, none) = plan(&dir, &yaml, &["relative:web:3"]);
    assert!(none.is_none() && outside.fixes[0].refused.as_deref().unwrap().contains("isn't inside the app's folder"), "{outside:#?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn loopback_publishes_every_port_on_127_0_0_1() {
    let dir = temp("loopback");
    let yaml = "services:\n  web:\n    image: nginx:1.29-alpine\n    ports:\n      - \"8080:80\"   # site\n      - 3000\n      - '53:53/udp'\n      - \"127.0.0.1:9000:9000\"\n      - target: 443\n        published: \"8443\"\n";
    let (preview, text) = plan(&dir, yaml, &["loopback:web"]);
    assert!(preview.blocked.is_none(), "{preview:#?}");
    assert_eq!(
        text.unwrap(),
        "services:\n  web:\n    image: nginx:1.29-alpine\n    ports:\n      - \"127.0.0.1:8080:80\"   # site\n      - \"127.0.0.1::3000\"\n      - '127.0.0.1:53:53/udp'\n      - \"127.0.0.1:9000:9000\"\n      - target: 443\n        published: \"8443\"\n        host_ip: 127.0.0.1\n"
    );
    let (one_line, none) = plan(&dir, "services:\n  web:\n    image: nginx\n    ports: [\"8080:80\"]\n", &["loopback:web"]);
    assert!(none.is_none() && one_line.blocked.as_deref().unwrap().contains("on one line"), "a list on one line is left to the user");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fixes_refuse_what_they_cant_do_safely() {
    let dir = temp("refuse");
    let (preview, text) = plan(&dir, "services:\n  web: { image: nginx, privileged: true }\n", &["remove:web:privileged"]);
    assert!(text.is_none());
    assert_eq!(preview.blocked.as_deref(), Some("web is written on one line, so Quayside can't change it safely."));
    let (missing, _) = plan(&dir, "services:\n  web:\n    image: nginx\n", &["remove:web:privileged"]);
    assert!(missing.blocked.as_deref().unwrap().contains("may come from another one"), "{missing:#?}");
    for bad in ["remove:web:image", "drop:web:privileged", "relative:web:x", "loopback:", "remove:web"] {
        assert!(Fix::parse(bad).is_err(), "{bad}");
    }
    assert_eq!(Fix::parse("remove:web:read_only"), Ok(Fix::Remove { service: "web".into(), field: "read_only".into() }));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_fix_is_written_only_over_the_file_it_was_shown_and_undone_until_it_changes() {
    let dir = temp("apply");
    let file = dir.join("compose.yaml");
    let original = "services:\n  web:\n    image: nginx:1.29-alpine\n    init: true\n";
    fs::write(&file, original).unwrap();
    let ids = vec!["remove:web:init".to_string()];
    let preview = fix::preview(&file, &ids).unwrap();
    assert!(fix::apply(&file, &ids, "0000000000000000").unwrap_err().to_string().contains("changed since"), "a stale preview");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let applied = fix::apply(&file, &ids, &preview.hash).unwrap();
    assert_eq!((applied.fixed, applied.title.as_str()), (1, "Removed init: true from web in compose.yaml"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "services:\n  web:\n    image: nginx:1.29-alpine\n");
    let undone = fix::undo(&applied.undo).unwrap();
    assert_eq!(undone.title, "Undid “Removed init: true from web in compose.yaml”");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert!(fix::undo(&applied.undo).is_err(), "once");

    let again = fix::apply(&file, &ids, &fix::preview(&file, &ids).unwrap().hash).unwrap();
    fs::write(&file, "services:\n  web:\n    image: caddy\n").unwrap();
    assert!(fix::undo(&again.undo).unwrap_err().to_string().contains("changed since Quayside fixed it"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "services:\n  web:\n    image: caddy\n", "newer text stays");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_finding_about_many_services_names_a_few_and_counts_the_rest() {
    let dir = temp("many");
    let services: String = (1..=12).map(|n| format!("  svc-{n:02}:\n    image: nginx\n    volumes:\n      - ./site-{n:02}:/site\n")).collect();
    let project = parse_in(&format!("services:\n{services}"), &dir);
    let report = super::project(&project, &with_remote(target(Docker, None)));
    let finding = on_remote(&report, "local-bind").unwrap();
    assert_eq!(finding.title, "svc-01, svc-02, svc-03, svc-04, svc-05, svc-06, svc-07 and 5 more mount folders on this computer");
    assert_eq!(finding.services.iter().count(), 12, "every service is still in the finding");
    assert!(finding.detail.starts_with("svc-01 mounts ./site-01. svc-02 mounts ./site-02."), "{}", finding.detail);
    assert!(finding.detail.contains("svc-06 mounts ./site-06. 6 more services do the same. Files and folders on this computer"), "{}", finding.detail);
    assert!(!finding.detail.contains("site-07"), "{}", finding.detail);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_service_past_the_first_six_joins_the_sentence_of_one_that_asks_the_same() {
    let dir = temp("many-same");
    let mut services: String = (1..=7).map(|n| format!("  svc-{n:02}:\n    image: nginx\n    volumes:\n      - ./site-{n:02}:/site\n")).collect();
    services.push_str("  svc-08:\n    image: nginx\n    volumes:\n      - ./site-02:/site\n");
    let project = parse_in(&format!("services:\n{services}"), &dir);
    let finding = on_remote(&super::project(&project, &with_remote(target(Docker, None))), "local-bind").unwrap().clone();
    assert!(finding.detail.contains("svc-02 and svc-08 mount ./site-02."), "{}", finding.detail);
    assert!(finding.detail.contains("svc-06 mounts ./site-06. 1 more service does the same."), "{}", finding.detail);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn findings_and_rows_send_the_window_their_services_names() {
    let dir = temp("names");
    let project = parse_in(
        "services:\n  web:\n    image: nginx\n    privileged: true\n  db:\n    image: postgres\n    privileged: true\nvolumes:\n  media:\n    driver: nfs\n",
        &dir,
    );
    let report = super::project(&project, &with_remote(target(Docker, None)));
    let sent = serde_json::to_value(&report).unwrap();
    let wslc = sent["engines"].as_array().unwrap().iter().find(|e| e["id"] == "wslc").unwrap();
    let privileged = wslc["findings"].as_array().unwrap().iter().find(|f| f["key"] == "privileged").unwrap();
    assert_eq!(privileged["services"], serde_json::json!(["web", "db"]));
    let row = sent["rows"].as_array().unwrap().iter().find(|r| r["key"] == "volume-driver").unwrap();
    assert_eq!(row["services"], serde_json::json!(["media"]), "a volume's own name");
    // The same finding in every column is made once and copied, so each says the same.
    let drivers: Vec<&Finding> = report.engines.iter().filter_map(|e| e.findings.iter().find(|f| f.key == "volume-driver")).collect();
    assert_eq!(drivers.len(), 5, "every engine here and build-box");
    assert!(drivers.iter().all(|f| *f == drivers[0]), "{drivers:#?}");
    assert_eq!(drivers[0].title, "The media volume uses a volume driver");
    let _ = fs::remove_dir_all(&dir);
}

/// The demo's remote engines' columns and containers' reports (`demo/fixtures/features/portability-remote.json`)
/// are what the check finds for the demo's compose files (read from `world.ts`) and containers, so
/// the demo can't drift from the check. `QUAYSIDE_GOLDEN=update` writes the file again. The demo's
/// paths are Windows paths, so it runs on Windows.
#[cfg(windows)]
#[test]
fn the_demo_shows_what_the_check_finds() {
    let world = fs::read_to_string(repo("../demo/fixtures/world.ts")).unwrap().replace("\r\n", "\n");
    let compose = |name: &str| -> String {
        let head = format!("export const {name} = `");
        let start = world.find(&head).unwrap() + head.len();
        let end = start + world[start..].find("`;").unwrap();
        world[start..end].replace("\\$", "$")
    };
    let shop = compose("SHOP_COMPOSE");
    let blog = compose("BLOG_COMPOSE");
    let clean = shop
        .replace(
            "      - ./web/nginx.conf:/etc/nginx/conf.d/default.conf:ro\n      - ./web/public:/usr/share/nginx/html:ro\n",
            "      - web-content:/usr/share/nginx/html:ro\n",
        )
        .replace("volumes:\n  pgdata:\n", "volumes:\n  web-content:\n  pgdata:\n");
    assert_ne!(clean, shop);
    let project =
        |yaml: &str, dir: &str, file: &str| compose::parse_lenient(yaml, Path::new(&format!("{dir}\\{file}")), Path::new(dir), &HashMap::new()).unwrap().0;
    let build_box = RemoteTarget {
        id: "3f9a0c1e".into(),
        name: "build-box".into(),
        label: "dev@build-box".into(),
        host: "build-box".into(),
        kind: Docker,
        facts: Some(HostFacts {
            os: "linux".into(),
            arch: "arm64".into(),
            rootless: false,
            cgroup: Some(2),
            limits: Some(true),
            runtimes: vec!["io.containerd.runc.v2".into(), "runc".into()],
            cdi_devices: Vec::new(),
            lists_gpus: true,
            system: Some("Ubuntu 24.04.1 LTS".into()),
            read_ms: 1_767_000_000_000,
        }),
    };
    let gpu_lab = |read: bool| RemoteTarget {
        id: "b71d24a0".into(),
        name: "gpu-lab".into(),
        label: "ops@gpu-lab:2222".into(),
        host: "gpu-lab".into(),
        kind: Podman,
        facts: read.then(|| HostFacts {
            os: "linux".into(),
            arch: "amd64".into(),
            rootless: true,
            cgroup: Some(2),
            limits: Some(true),
            runtimes: vec!["crun".into(), "runc".into()],
            cdi_devices: Vec::new(),
            lists_gpus: false,
            system: Some("Fedora Linux 41 (Server Edition)".into()),
            read_ms: 1_767_000_000_000,
        }),
    };
    let many = |list: &[&str]| list.iter().map(|p| p.to_string()).collect::<Vec<_>>();
    let looked = HashMap::from([
        (
            "nginx:1.29-alpine".to_string(),
            many(&["linux/386", "linux/amd64", "linux/arm/v6", "linux/arm/v7", "linux/arm64/v8", "linux/ppc64le", "linux/riscv64", "linux/s390x"]),
        ),
        (
            "postgres:17-alpine".to_string(),
            many(&["linux/386", "linux/amd64", "linux/arm/v6", "linux/arm/v7", "linux/arm64/v8", "linux/ppc64le", "linux/riscv64", "linux/s390x"]),
        ),
        (
            "redis:8-alpine".to_string(),
            many(&["linux/386", "linux/amd64", "linux/arm/v6", "linux/arm/v7", "linux/arm64/v8", "linux/ppc64le", "linux/riscv64", "linux/s390x"]),
        ),
        ("ghost:6-alpine".to_string(), many(&["linux/amd64", "linux/arm64/v8"])),
        ("mysql:8.4".to_string(), many(&["linux/amd64", "linux/arm64/v8"])),
        ("mcr.microsoft.com/aspire/nightly/dashboard:latest".to_string(), many(&["linux/amd64", "linux/arm64"])),
    ]);
    let ctx = |read: bool, images: bool| Context {
        remotes: vec![build_box.clone(), gpu_lab(read)],
        images: if images { looked.clone() } else { HashMap::new() },
        ..windows()
    };
    // The demo's containers as their inspect has them (world.ts): name, image, published ports
    // (address, host port, container port), mounts (type, source, target, writable), restart
    // policy, a health check, limits, user and folder.
    type Def<'a> = (
        &'a str,
        &'a str,
        Vec<(&'a str, u16, u16)>,
        Vec<(&'a str, &'a str, &'a str, bool)>,
        &'a str,
        bool,
        Option<(f64, u64)>,
        Option<&'a str>,
        Option<&'a str>,
    );
    let defs: Vec<Def> = vec![
        (
            "shop-web-1",
            "nginx:1.29-alpine",
            vec![("", 8080, 80)],
            vec![
                ("bind", "C:\\Users\\dev\\src\\shop\\web\\nginx.conf", "/etc/nginx/conf.d/default.conf", false),
                ("bind", "C:\\Users\\dev\\src\\shop\\web\\public", "/usr/share/nginx/html", false),
            ],
            "unless-stopped",
            false,
            None,
            None,
            None,
        ),
        ("shop-api-1", "shop-api:latest", vec![("", 3000, 3000)], vec![], "unless-stopped", true, Some((1.5, 536_870_912)), Some("node"), Some("/app")),
        ("shop-worker-1", "shop-worker:latest", vec![], vec![], "unless-stopped", false, None, Some("worker"), Some("/srv/worker")),
        (
            "shop-db-1",
            "postgres:17-alpine",
            vec![],
            vec![("volume", "shop_pgdata", "/var/lib/postgresql/data", true)],
            "unless-stopped",
            true,
            None,
            None,
            None,
        ),
        ("shop-cache-1", "redis:8-alpine", vec![], vec![("volume", "shop_redis-data", "/data", true)], "unless-stopped", true, None, None, None),
        (
            "aspire-dashboard",
            "mcr.microsoft.com/aspire/nightly/dashboard:latest",
            vec![("", 18888, 18888), ("", 4317, 18889)],
            vec![("volume", "aspire-dashboard-keys", "/home/app/.aspnet/DataProtection-Keys", true)],
            "always",
            false,
            None,
            Some("1654"),
            Some("/app"),
        ),
        ("scratchpad", "ubuntu:24.04", vec![], vec![("volume", "scratch-home", "/root", true)], "no", false, None, None, None),
    ];
    let inspect_of = |d: &Def| -> Value {
        let (name, image, ports, mounts, restart, health, limits, user, workdir) = d;
        let id = format!("{:0>64}", name.bytes().map(|b| format!("{b:02x}")).collect::<String>());
        let id = &id[id.len() - 64..];
        let mut bindings = serde_json::Map::new();
        for (ip, host, container) in ports {
            bindings.insert(format!("{container}/tcp"), serde_json::json!([{ "HostIp": ip, "HostPort": host.to_string() }]));
        }
        let mounts: Vec<Value> = mounts
            .iter()
            .map(|(kind, source, target, rw)| match *kind {
                "bind" => serde_json::json!({ "Type": "bind", "Source": source, "Destination": target, "RW": rw }),
                _ => serde_json::json!({ "Type": "volume", "Name": source, "Source": format!("/var/lib/docker/volumes/{source}/_data"), "Destination": target, "RW": rw }),
            })
            .collect();
        let mut config = serde_json::json!({ "Image": image, "Hostname": &id[..12] });
        if let Some(user) = user {
            config["User"] = (*user).into();
        }
        if let Some(workdir) = workdir {
            config["WorkingDir"] = (*workdir).into();
        }
        if *health {
            config["Healthcheck"] = serde_json::json!({ "Test": ["CMD-SHELL", "true"], "Interval": 10_000_000_000u64 });
        }
        let mut host = serde_json::json!({ "RestartPolicy": { "Name": restart, "MaximumRetryCount": 0 }, "PortBindings": bindings, "NetworkMode": "bridge" });
        if let Some((cpus, memory)) = limits {
            host["NanoCpus"] = ((cpus * 1e9) as u64).into();
            host["Memory"] = (*memory).into();
        }
        serde_json::json!({ "Id": id, "Name": format!("/{name}"), "Config": config, "HostConfig": host, "Mounts": mounts, "NetworkSettings": { "Networks": { "bridge": {} } } })
    };
    // A report's remote parts: each remote engine's column, its verdict on each row the report has
    // without remote engines, and the rows only remote engines bring, whole.
    let parts = |with: Report, without: Report| {
        let local: BTreeSet<&str> = without.rows.iter().map(|r| r.key).collect();
        let n = without.columns.len();
        let rows: serde_json::Map<String, Value> =
            with.rows.iter().filter(|r| local.contains(r.key)).map(|r| (r.key.to_string(), serde_json::to_value(&r.verdicts[n..]).unwrap())).collect();
        let extra: Vec<&Row> = with.rows.iter().filter(|r| !local.contains(r.key)).collect();
        serde_json::json!({
            "columns": with.columns[n..],
            "engines": with.engines.iter().filter(|e| e.remote.is_some()).collect::<Vec<_>>(),
            "rows": rows,
            "extra": extra,
            "checked": with.checked,
        })
    };
    let mut out = serde_json::Map::new();
    for (read, images, variant) in [(true, false, "read"), (true, true, "readLooked"), (false, false, "unread"), (false, true, "unreadLooked")] {
        let c = ctx(read, images);
        let mut subjects = serde_json::Map::new();
        for (name, yaml, dir, file) in [
            ("shop", shop.as_str(), "C:\\Users\\dev\\src\\shop", "compose.yaml"),
            ("shopClean", clean.as_str(), "C:\\Users\\dev\\src\\shop", "compose.yaml"),
            ("blog", blog.as_str(), "C:\\Users\\dev\\src\\blog", "docker-compose.yml"),
        ] {
            let p = project(yaml, dir, file);
            subjects.insert(name.into(), parts(super::project(&p, &c), super::project(&p, &windows())));
        }
        for d in &defs {
            let inspect = inspect_of(d);
            subjects.insert(format!("container:{}", d.0), parts(super::container(&inspect, &c, false), super::container(&inspect, &windows(), false)));
        }
        let dashboard = inspect_of(defs.iter().find(|d| d.0 == "aspire-dashboard").unwrap());
        subjects.insert("moving:aspire-dashboard".into(), parts(super::container(&dashboard, &c, true), super::container(&dashboard, &windows(), true)));
        out.insert(variant.into(), Value::Object(subjects));
    }
    // Each container's whole report as its tab gets it, with no remote engines. How long the check
    // took varies from run to run, so the data says 0.
    let local: serde_json::Map<String, Value> = defs
        .iter()
        .map(|d| {
            let mut report = super::container(&inspect_of(d), &windows(), false);
            report.took_us = 0;
            (d.0.to_string(), serde_json::to_value(report).unwrap())
        })
        .collect();
    out.insert("local".into(), Value::Object(local));
    let path = repo("../demo/fixtures/features/portability-remote.json");
    let text = serde_json::to_string_pretty(&Value::Object(out)).unwrap() + "\n";
    if std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update") {
        fs::write(&path, &text).unwrap();
        return;
    }
    let want = fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(want == text, "{} is out of date with the check (QUAYSIDE_GOLDEN=update writes it)", path.display());
}
