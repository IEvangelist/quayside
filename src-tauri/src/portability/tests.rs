use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use super::{facts::Cell, fix::Fix, *};
use crate::engine::{Backend, RunSpec, error::EngineError, model::EngineKind::*};

/// A Windows PC with an x64 processor, a WSL whose restart policies all apply, and no detection.
fn windows() -> Context {
    Context { os: Os::Windows, arch: "amd64", wslc_restart: |_| None, detected: HashMap::new() }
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

#[test]
fn each_fixture_reads_as_its_first_line_says() {
    let mut covered = BTreeSet::new();
    for entry in fs::read_dir(repo("tests/fixtures/portability")).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let header = text.lines().next().unwrap().trim_start_matches("# ");
        let (key, cells) = header.split_once(": ").unwrap();
        let project = compose::parse_lenient(&text, &path, path.parent().unwrap(), &HashMap::new()).unwrap().0;
        let report = super::project(&project, &windows());
        let row = report.rows.iter().find(|r| r.key == key).unwrap_or_else(|| panic!("{}: no {key} row in {:?}", path.display(), report.rows));
        for cell in cells.split_whitespace() {
            let (engine, word) = cell.split_once('=').unwrap();
            let at = EngineKind::ALL.iter().position(|e| serde_json::to_value(e).unwrap() == engine).unwrap();
            assert_eq!(row.verdicts[at], verdict(word), "{}: {engine}", path.display());
            let found = report.engine(EngineKind::ALL[at]).unwrap().findings.iter().any(|f| f.key == key);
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
    for kind in EngineKind::ALL {
        assert_eq!(args(kind, &devices, None).is_err(), blocks(Key::GpuDevices, kind), "GPUs by ID on {kind:?}");
        assert_eq!(args(kind, &Gpus::All, None).is_err(), blocks(Key::Gpus, kind), "every GPU on {kind:?}");
    }
}

#[test]
fn facts_that_follow_a_capability_agree_with_it() {
    for fact in FACTS.iter().filter(|f| f.capability.is_some()) {
        let (feature, _) = fact.capability.unwrap();
        for kind in EngineKind::ALL {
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
