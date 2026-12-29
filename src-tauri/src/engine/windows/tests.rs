use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{
    host::{self, Account, FeatureState, HostFacts, Probe},
    images::{self, Fit},
    setup::{self, AdminPlan, Ended, Input, Install, Lamp, StepId, Verdict},
    *,
};
use crate::engine::{Backend, Isolation, RunSpec, VolumeSpec, gpus::Gpus};

const SID: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
const DOCKERD: &str = "0d702ccb43a33d9dc6671e513194aa31cdaedb2a2661f0ae17910636a3defed2";
const SHIM: &str = "9f11959e036cd19a9df721347f993ab372949b34ac370d9c7d83ccb6f4db815b";

/// A path that's absolute on the OS running the test: CI runs these on Linux and macOS too.
fn abs(windows: &str, unix: &str) -> PathBuf {
    PathBuf::from(if cfg!(windows) { windows } else { unix })
}

fn pro(build: u32) -> HostFacts {
    HostFacts { product: "Windows 11 Pro".into(), edition: "Professional".into(), build, revision: 4652, arch: "x64".into(), ..HostFacts::default() }
}

fn pinned() -> String {
    crate::dockertools::windows_engine_version().to_string()
}

// ───────────── Detection ─────────────

#[test]
fn the_engine_reads_as_setup_record_registration_and_pipe_say() {
    let record = Record { version: pinned(), ..Record::default() };
    let docker_version = r#"{"Client":{"Version":"29.1.0"},"Server":{"Version":"29.1.0","Os":"windows"}}"#;
    let reason = |s: EngineState| match s {
        EngineState::SetupRequired { reason, .. } => reason,
        other => panic!("{other:?}"),
    };
    assert_eq!(reason(state(&Record::default(), false, false, false, Pipe::Missing, None)), SETUP_REASON, "nothing set up");
    assert_eq!(reason(state(&record, true, false, false, Pipe::Missing, None)), SETUP_REASON, "the CLI went missing");
    let waiting = Record { restart_pending: true, ..record.clone() };
    assert_eq!(reason(state(&waiting, true, true, true, Pipe::Missing, None)), RESTART_REASON);
    assert!(matches!(state(&waiting, true, true, false, Pipe::Missing, None), EngineState::Stopped { .. }), "Windows has restarted since");
    assert!(matches!(state(&record, true, true, false, Pipe::Missing, None), EngineState::Stopped { machine, .. } if machine == SERVICE_LABEL));
    assert!(matches!(state(&record, true, true, false, Pipe::Denied, None), EngineState::Unreachable { reason, .. } if reason.contains("another account")));
    assert!(matches!(state(&record, true, true, false, Pipe::Open, Some((docker_version, ""))), EngineState::Ready { .. }));
    assert!(matches!(state(&record, true, true, false, Pipe::Open, None), EngineState::Unreachable { .. }), "its pipe is open but it didn't answer");
    let taken = state(&record, true, true, false, Pipe::Taken(r"Another account on this computer (PC\eve)".into()), None);
    assert!(
        matches!(&taken, EngineState::Unreachable { reason, .. } if reason.starts_with(r"Another account on this computer (PC\eve) holds \\.\pipe\quayside_windows_engine") && reason.contains("sends it nothing")),
        "not ready, with who holds the name: {taken:?}"
    );
}

#[test]
fn only_the_services_own_process_serves_the_engine() {
    const SYSTEM: &str = "S-1-5-18";
    const ADMINS: &str = "S-1-5-32-544";
    assert!(trusted_server(Some(4120), Some(4120), Some(SYSTEM), None), "the service, as SYSTEM");
    assert!(trusted_server(Some(4120), Some(4120), None, Some(ADMINS)), "its process can't be opened, but an administrator owns the pipe");
    assert!(!trusted_server(Some(5300), Some(4120), Some(SYSTEM), None), "another process, even SYSTEM's");
    assert!(!trusted_server(Some(5300), None, None, Some(SID)), "another account's pipe while the service rests");
    assert!(!trusted_server(Some(4120), Some(4120), Some(SID), Some(SID)), "the service's PID, but not running as SYSTEM");
    assert!(!trusted_server(None, Some(4120), Some(SYSTEM), None), "Windows didn't say who serves it");
    assert!(!trusted_server(Some(0), Some(0), Some(SYSTEM), None));
    assert!(
        is_engine_pipe(r"\\.\pipe\quayside_windows_engine") && is_engine_pipe("//./pipe/Quayside_Windows_Engine") && !is_engine_pipe(r"\\.\pipe\docker_engine")
    );
}

/// A stand-in for the engine's pipe, served by this test as another account could serve it while
/// the service rests: detection, the Docker API endpoint's route and Resource saver's wake each
/// refuse it and send it nothing. Skipped where the real engine holds the name.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_stand_in_for_the_engines_pipe_is_refused_everywhere() {
    use tokio::net::windows::named_pipe::ServerOptions;
    let Ok(first) = ServerOptions::new().first_pipe_instance(true).create(PIPE) else {
        eprintln!("skipped: {PIPE} is in use here");
        return;
    };
    // An instance for each connection the checks make.
    let mut instances = vec![first];
    for _ in 0..4 {
        instances.push(ServerOptions::new().create(PIPE).unwrap());
    }

    let found = pipe().await;
    assert_eq!(found, Pipe::Taken("Quayside itself".into()), "detection");
    let record = Record { version: pinned(), ..Record::default() };
    assert!(matches!(state(&record, true, true, false, found, None), EngineState::Unreachable { reason, .. } if reason.starts_with("Quayside itself holds")));

    let windows = Backend { kind: EngineKind::WindowsContainers, exe: "docker.exe".into(), prefix: docker_prefix() };
    let pool = crate::dockerapi::upstream::Pool::new(crate::dockerapi::upstream::route_for(&windows).await.unwrap());
    let Err(refused) = pool.take().await else { panic!("the Docker API endpoint connected to a stand-in") };
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied, "{refused}");
    assert!(refused.to_string().contains("sends it nothing"), "{refused}");

    let woke = crate::saver::engines::wake(None, &windows, &crate::saver::Plan::Service, None).await.unwrap_err();
    assert!(
        woke.to_string().contains("Quayside itself holds") || format!("{woke:?}").contains("Quayside itself holds"),
        "Resource saver doesn't wake into it: {woke:?}"
    );
    drop(instances);
}

#[test]
fn the_record_setup_shipped_reads_back() {
    let record: Record = crate::persist::fixtures::load("v0.12.0/windows-engine.json");
    assert!(record.installed());
    assert_eq!(record.account, r"CONTOSO\dana");
    assert!(record.restart_pending && !record.hyperv);
    assert_eq!(record.dockerd_sha256, DOCKERD);
}

#[test]
fn starting_and_stopping_read_sc_exe_exit_codes() {
    assert!(service_outcome(true, Some(0), "").is_ok());
    assert!(service_outcome(true, Some(1056), "").is_ok(), "already running");
    assert!(service_outcome(false, Some(1062), "").is_ok(), "already stopped");
    let denied = service_outcome(true, Some(5), "[SC] StartService: OpenService FAILED 5:\n\nAccess is denied.").unwrap_err();
    assert!(denied.to_string().contains("didn't let your account start"), "{denied}");
    assert!(matches!(service_outcome(true, Some(1060), ""), Err(EngineError::NotReady { .. })), "not registered: set it up");
    assert!(service_outcome(true, Some(1058), "").unwrap_err().to_string().contains("turned off in Windows' Services app"));
    assert!(matches!(service_outcome(false, None, "killed"), Err(EngineError::Command { detail: Some(d), .. }) if d.contains("no code")));
}

#[test]
fn windows_containers_say_what_they_cant_do() {
    let caps = crate::engine::capabilities(EngineKind::WindowsContainers);
    let support = |feature: &str| caps.iter().find(|c| c.feature == feature).map(|c| c.support.clone()).unwrap_or_else(|| panic!("no {feature}"));
    assert!(matches!(support("containers.pause"), Support::Unsupported { .. }));
    assert!(matches!(support("builds.secrets"), Support::Unsupported { reason } if reason == CLASSIC_BUILDER));
    assert!(matches!(support("builds.cache"), Support::Unsupported { reason } if reason == CLASSIC_CACHE));
    assert!(matches!(support("containers.debug.toolbox"), Support::Unsupported { .. }));
    assert!(matches!(support("networks.create.macvlan"), Support::Unsupported { .. }));
    assert!(matches!(support("images.history"), Support::Available));
    assert!(matches!(support("containers.update"), Support::Available));
    assert!(!crate::netdiag::trace_support(EngineKind::WindowsContainers).verified, "traces run BusyBox");
}

// ───────────── This PC ─────────────

#[test]
fn reads_this_pcs_facts_from_its_registry_values() {
    let client = |name: &str| -> Option<String> {
        Some(
            match name {
                "ProductName" => "Windows 10 Pro",
                "CurrentBuildNumber" => "26100",
                "UBR" => "4652",
                "EditionID" => "Professional",
                "DisplayVersion" => "24H2",
                "InstallationType" => "Client",
                _ => return None,
            }
            .into(),
        )
    };
    let facts = host::read_facts(&client, Some("AMD64"));
    assert_eq!(facts.product, "Windows 11 Pro", "Windows 11 still calls itself Windows 10 in ProductName");
    assert_eq!((facts.build, facts.revision, facts.release.as_deref(), facts.server), (26100, 4652, Some("24H2"), false));
    assert_eq!((facts.version().as_str(), facts.rust_arch()), ("10.0.26100.4652", "x86_64"));
    assert_eq!(host::read_facts(&client, Some("ARM64")).rust_arch(), "aarch64");

    let server = |name: &str| -> Option<String> {
        Some(
            match name {
                "ProductName" => "Windows Server 2022 Datacenter",
                "CurrentBuildNumber" => "20348",
                "InstallationType" => "Server",
                _ => return None,
            }
            .into(),
        )
    };
    let facts = host::read_facts(&server, None);
    assert_eq!((facts.product.as_str(), facts.server, facts.arch.as_str()), ("Windows Server 2022 Datacenter", true, "x64"));
}

#[test]
fn blocks_editions_builds_and_architectures_without_windows_containers() {
    let reason = |f: HostFacts| host::blocker_on(&f, true).unwrap_or_default();
    assert!(host::blocker_on(&pro(26100), false).unwrap().contains("only on Windows"));
    assert_eq!(host::blocker_on(&pro(26100), true), None);
    assert_eq!(host::blocker_on(&HostFacts { arch: "arm64".into(), ..pro(26100) }, true), None);
    assert!(reason(pro(0)).contains("couldn't read"));
    assert!(reason(HostFacts { edition: "Core".into(), product: "Windows 11 Home".into(), ..pro(26100) }).contains("Windows 11 Home doesn't have"));
    assert!(reason(pro(17134)).contains("version 1809"));
    assert!(reason(HostFacts { arch: "arm64".into(), ..pro(22631) }).contains("Arm64 need Windows 11 24H2"));
    assert!(reason(HostFacts { arch: "x86".into(), ..pro(19045) }).contains("x64 and Arm64"));
}

#[test]
fn reads_the_setup_pages_probe() {
    let out = "feature Containers=2\r\nfeature Microsoft-Hyper-V=1\r\nhypervisor=True\r\nservice=Stopped|Manual|\"C:\\Program Files\\Quayside Windows Engine\\dockerd.exe\" --run-service\r\nrestart=False\r\n";
    let probe = host::read_probe(out);
    assert_eq!((probe.containers, probe.hyperv, probe.hypervisor, probe.restart_pending), (FeatureState::Off, FeatureState::On, Some(true), false));
    let service = probe.service.unwrap();
    assert_eq!((service.state.as_str(), service.start_mode.as_str()), ("Stopped", "Manual"));
    assert!(service.path.contains("--run-service"));
    let bare = host::read_probe("feature Containers=\nfeature Microsoft-Hyper-V=3\nhypervisor=\nservice=\nrestart=True");
    assert_eq!(
        (bare.containers, bare.hyperv, bare.hypervisor, bare.service, bare.restart_pending),
        (FeatureState::Unknown, FeatureState::Absent, None, None, true)
    );
}

#[test]
fn refuses_an_account_that_could_end_a_quoted_string() {
    let account = |name: &str, sid: &str| host::checked(Account { name: name.into(), sid: sid.into() });
    assert!(account(r"CONTOSO\dana", SID).is_ok());
    assert!(account(r"PC\o'brien", SID).is_err());
    assert!(account(r#"PC\"x"#, SID).is_err());
    assert!(account(r"PC\dana", "S-1-5-21-1)(A;;GA;;;WD").is_err(), "an ACE smuggled into the SID");
    assert!(account("", SID).is_err());
}

// ───────────── Images ─────────────

fn fit_table() -> Value {
    serde_json::from_str(&std::fs::read_to_string(crate::persist::fixtures::path("windows/fit.json")).unwrap()).unwrap()
}

#[test]
fn images_fit_as_microsofts_compatibility_table_says() {
    let table = fit_table();
    for case in table["cases"].as_array().unwrap() {
        let h = &table["hosts"][case["host"].as_str().unwrap()];
        let host = HostFacts {
            product: h["product"].as_str().unwrap().into(),
            build: h["build"].as_u64().unwrap() as u32,
            server: h["server"].as_bool().unwrap(),
            arch: h["arch"].as_str().unwrap().into(),
            ..HostFacts::default()
        };
        let version = case["osVersion"].as_str().filter(|v| !v.is_empty());
        let read = images::image_os(&host, case["os"].as_str().unwrap(), version, case["arch"].as_str());
        let want = match case["fit"].as_str().unwrap() {
            "process" => Fit::Process,
            "hyperv" => Fit::Hyperv,
            _ => Fit::No,
        };
        assert_eq!(read.fit, want, "{case}: {}", read.reason);
        assert!(read.reason.ends_with('.'), "{}", read.reason);
    }
}

#[test]
fn tags_name_the_windows_build_they_are_for() {
    for case in fit_table()["tags"].as_array().unwrap() {
        let tag = case["tag"].as_str().unwrap();
        assert_eq!(images::build_from_tag(tag), case["build"].as_u64().map(|b| b as u32), "{tag}");
    }
    assert_eq!(images::build_of("10.0.20348.3932"), Some(20348));
    assert_eq!(images::build_of("6.3.9600"), None);
    assert_eq!(images::release_name(20348), Some("Windows Server 2022"));
}

#[test]
fn reads_each_images_os_from_inspect() {
    let out = "sha256:aaa|windows|10.0.20348.3932|amd64\nsha256:bbb|linux||arm64\n\n";
    let read = images::read_inspect(out);
    assert_eq!(read.len(), 2);
    assert_eq!(read[0], ("sha256:aaa".to_string(), "windows".to_string(), "10.0.20348.3932".to_string(), "amd64".to_string()));
    let os = images::image_os(&pro(26100), &read[0].1, Some(&read[0].2), Some(&read[0].3));
    assert_eq!((os.build, os.release, os.fit), (Some(20348), Some("Windows Server 2022"), Fit::Process));
    assert!(os.reason.contains("Windows Server 2022 (build 20348)"), "{}", os.reason);
}

#[tokio::test]
async fn asks_the_engine_about_image_ids_only() {
    let backend = Backend { kind: EngineKind::WindowsContainers, exe: std::env::temp_dir().join("quayside-no-such-docker"), prefix: Vec::new() };
    let bad = images::images_os(&backend, &pro(26100), &["nanoserver; del *".into()]).await.unwrap_err();
    assert!(bad.to_string().contains("isn't an image ID"), "{bad}");
    let many = vec!["0123456789ab".to_string(); images::MAX_IDS + 1];
    assert!(matches!(images::images_os(&backend, &pro(26100), &many).await, Err(EngineError::InvalidInput(_))));
}

// ───────────── The setup timeline ─────────────

fn fresh() -> Input {
    Input {
        host: pro(26100),
        probe: Some(Probe { containers: FeatureState::Off, hyperv: FeatureState::Off, hypervisor: Some(true), ..Probe::default() }),
        ..Input::default()
    }
}

fn set_up() -> Input {
    Input {
        probe: Some(Probe { containers: FeatureState::On, hyperv: FeatureState::Off, ..Probe::default() }),
        record: Record { version: pinned(), account: r"CONTOSO\dana".into(), ..Record::default() },
        binaries: true,
        registered: true,
        pipe: Some(Pipe::Missing),
        ..fresh()
    }
}

fn lamps(status: &setup::Status) -> Vec<(StepId, Lamp)> {
    status.steps.iter().map(|s| (s.id, s.lamp)).collect()
}

#[test]
fn a_fresh_pc_lists_every_change_set_up_makes() {
    let status = setup::build(&fresh());
    assert_eq!(status.verdict, Verdict::Setup);
    assert_eq!(
        lamps(&status),
        [
            (StepId::Edition, Lamp::Ok),
            (StepId::Containers, Lamp::Todo),
            (StepId::Hyperv, Lamp::Off),
            (StepId::Engine, Lamp::Todo),
            (StepId::Service, Lamp::Todo)
        ]
    );
    let texts: Vec<&str> = status.changes.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts.len(), 6, "{texts:#?}");
    assert!(texts[0].starts_with("Download Docker") && !status.changes[0].admin, "the download needs no administrator");
    assert!(status.changes[1].admin && status.changes[1].restart && texts[1].contains("Containers feature"));
    assert!(status.changes[2..].iter().all(|c| c.admin && !c.restart));
    assert!(texts.iter().any(|t| t.contains(PIPE)), "the pipe it listens on");
    assert!(texts.iter().all(|t| !t.contains("docker_engine")), "it never takes Docker Desktop's pipe");
    let hyperv = status.hyperv_change.expect("Hyper-V is offered, not done");
    assert!(hyperv.admin && hyperv.restart);
    assert!(status.process && !status.hyperv);
}

#[test]
fn the_timeline_follows_setup_through_a_restart_to_ready() {
    let waiting = setup::build(&Input {
        probe: Some(Probe { containers: FeatureState::Off, ..Probe::default() }),
        record: Record { restart_pending: true, ..set_up().record },
        reboot_pending: true,
        ..set_up()
    });
    assert_eq!(waiting.verdict, Verdict::Restart);
    assert_eq!(waiting.steps[1].lamp, Lamp::Warn);
    assert!(waiting.changes.is_empty(), "nothing is left for Set Up: {:?}", waiting.changes);

    let stopped = setup::build(&set_up());
    assert_eq!(stopped.verdict, Verdict::Stopped);
    assert_eq!(lamps(&stopped)[4], (StepId::Service, Lamp::Off));
    assert!(stopped.changes.is_empty());

    let ready = setup::build(&Input { pipe: Some(Pipe::Open), version: Some("29.1.0".into()), ..set_up() });
    assert_eq!(ready.verdict, Verdict::Ready { version: "29.1.0".into() });
    assert_eq!(lamps(&ready)[4], (StepId::Service, Lamp::Ok));

    let unknown = setup::build(&Input { probe: Some(Probe::default()), pipe: Some(Pipe::Open), version: Some("29.1.0".into()), ..set_up() });
    assert_eq!(unknown.steps[1].lamp, Lamp::Ok, "a running engine proves the Containers feature is on");

    let denied = setup::build(&Input { pipe: Some(Pipe::Denied), ..set_up() });
    assert!(matches!(denied.verdict, Verdict::Broken { reason } if reason.contains("Another account")));
    let silent = setup::build(&Input { pipe: Some(Pipe::Open), ..set_up() });
    assert!(matches!(silent.verdict, Verdict::Broken { .. }));

    // Something else serving the pipe's name: setting up again wouldn't help, so it's held, not broken.
    let held = setup::build(&Input { pipe: Some(Pipe::Taken(r"Another account on this computer (PC\eve)".into())), ..set_up() });
    assert!(
        matches!(&held.verdict, Verdict::Held { reason } if reason.starts_with(r"Another account on this computer (PC\eve) holds \\.\pipe\quayside_windows_engine"))
    );
    assert_eq!(lamps(&held)[4], (StepId::Service, Lamp::Fail));
    assert_eq!(held.steps[4].result, r"Another account on this computer (PC\eve) holds its pipe instead of the engine, so Quayside sends it nothing.");
    assert_eq!(serde_json::to_value(&held.verdict).unwrap()["kind"], "held");
}

#[test]
fn an_older_engine_or_a_pc_without_the_feature_says_so() {
    let outdated = setup::build(&Input { record: Record { version: "28.0.4".into(), ..set_up().record }, ..set_up() });
    assert_eq!(outdated.verdict, Verdict::Setup);
    assert_eq!(outdated.steps[3].lamp, Lamp::Warn);
    assert!(outdated.steps[3].result.contains("Docker 28.0.4 is installed"));

    let home = setup::build(&Input { blocked: Some("Windows 11 Home doesn't have Windows' Containers feature.".into()), probe: None, ..fresh() });
    assert!(matches!(&home.verdict, Verdict::Blocked { reason } if reason.contains("Home")));
    assert!(home.steps[1..].iter().all(|s| s.lamp == Lamp::Off));
    assert!(home.changes.is_empty() && home.hyperv_change.is_none() && !home.process);

    let absent = setup::build(&Input { probe: Some(Probe { containers: FeatureState::Absent, ..Probe::default() }), ..fresh() });
    assert!(matches!(absent.verdict, Verdict::Blocked { .. }));
}

// ───────────── The administrator step ─────────────

fn plan(containers: bool, hyperv: bool) -> AdminPlan {
    AdminPlan {
        containers,
        hyperv,
        install: Some(Install {
            source: abs(r"C:\Users\dana\AppData\Roaming\dev.quayside.app\tools\windows-engine", "/home/dana/.quayside/tools/windows-engine"),
            program_dir: abs(r"C:\Program Files\Quayside Windows Engine", "/opt/quayside-windows-engine"),
            data_root: abs(r"C:\ProgramData\Quayside Windows Engine", "/var/lib/quayside-windows-engine"),
            account: Account { name: r"CONTOSO\dana".into(), sid: SID.into() },
            files: vec![("dockerd.exe", DOCKERD), ("containerd-shim-runhcs-v1.exe", SHIM)],
        }),
    }
}

fn markers() -> PathBuf {
    abs(r"C:\Users\dana\AppData\Roaming\dev.quayside.app\windows-engine\job-1", "/home/dana/.quayside/windows-engine/job-1")
}

/// Fails unless each of `parts` appears in `script`, in this order.
fn in_order(script: &str, parts: &[&str]) {
    let mut from = 0;
    for part in parts {
        let at = script[from..].find(part).unwrap_or_else(|| panic!("{part} isn't after byte {from} of:\n{script}"));
        from += at + part.len();
    }
}

#[test]
fn the_setup_script_turns_features_on_then_installs_and_registers_the_service() {
    let script = setup::setup_script(&plan(true, true), &markers()).unwrap();
    in_order(
        &script,
        &[
            "Mark 'started'",
            "Mark 'step' 'containers'",
            "Enable-WindowsOptionalFeature -Online -FeatureName 'Containers' -All -NoRestart",
            "Mark 'step' 'hyperv'",
            "-FeatureName 'Microsoft-Hyper-V'",
            "Mark 'step' 'engine'",
            "--unregister-service",
            "Copy-Item",
            "Get-FileHash -Algorithm SHA256",
            "Mark 'result' ('checksum: '",
            "Claim $root",
            "Claim $conf",
            "[IO.File]::Delete($json)",
            "[IO.File]::WriteAllText($json, '{}')",
            "'--register-service', '--service-name', $svc, '-H', 'npipe:////./pipe/quayside_windows_engine'",
            "'--config-file', $json, '--group', 'CONTOSO\\dana', '--exec-opt', 'isolation=process'",
            "'start=', 'demand'",
            "(A;;CCLCSWRPWPLOCRRC;;;S-1-5-21-1004336348-1177238915-682003330-1001)",
            "'sdset', $svc, $sd",
            "Mark 'result' $(if ($restart) { 'restart' } else { 'done' })",
        ],
    );
    assert!(script.contains(&format!("@('dockerd.exe', '{DOCKERD}'), @('containerd-shim-runhcs-v1.exe', '{SHIM}')")));
    assert!(!script.contains("docker_engine"), "never Docker Desktop's pipe");
    assert!(!script.contains("docker.exe'"), "the CLI stays in Quayside's tools folder");

    let features_only = setup::setup_script(&AdminPlan { install: None, ..plan(true, false) }, &markers()).unwrap();
    assert!(!features_only.contains("--register-service") && !features_only.contains("Microsoft-Hyper-V"));
    assert!(!features_only.contains("Add-Type"), "nothing to compile when there's no folder to check");
}

/// The data root is reused only when it's a real folder only SYSTEM and Administrators own and
/// appear in; otherwise it's moved aside and a new one is made with those two in the same call.
#[test]
fn the_data_root_is_made_or_checked_without_following_links() {
    let script = setup::setup_script(&plan(false, false), &markers()).unwrap();
    in_order(
        &script,
        &[
            // Opened as itself, never a link's target (FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).
            "CreateFileW(p, 0x20080, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero)",
            "if ((i[0] & 0x400) != 0) return \"link\";",
            "if ((i[0] & 0x10) == 0) return \"file\";",
            // Owner and every entry read from that handle.
            "GetSecurityInfo(h, 1, 5,",
            "if (!Admin(r.Owner)) return \"owner \"",
            "if (r.DiscretionaryAcl == null) return \"open\";",
            "if (!Admin(k.SecurityIdentifier)) return \"entry \"",
            // A new folder has only SYSTEM and Administrators from the call that makes it.
            "\"O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)\"",
            "CreateDirectoryW(p, ref sa)",
            // Anything else is renamed aside with a timestamp (numbered if that name is taken) and
            // noted, then a new one made.
            "$stamp = $p + '.moved-' + (Get-Date -Format 'yyyyMMdd-HHmmss')",
            "[QuaysideRoot]::Move($p, $to)) -eq 183",
            "$to = \"$stamp-$k\"",
            "(Join-Path $dir 'moved'), \"$p|$to|$why`n\"",
            "[QuaysideRoot]::Make($p)",
            "if ($e -ne 183)",
            "Mark 'step' 'engine'",
            "Claim $root",
            "Claim $conf",
        ],
    );
    assert!(script.contains("bool Admin(SecurityIdentifier s) { return s != null && (s.Value == \"S-1-5-18\" || s.Value == \"S-1-5-32-544\"); }"));
    for gone in ["icacls", "Get-Acl", "Set-Acl", "New-Item -ItemType Directory -Path $root", "Test-Path -LiteralPath $json"] {
        assert!(!script.contains(gone), "{gone} follows links or leaves a moment others can add to the folder");
    }
    // The here-string that holds the helper ends at the start of a line, as PowerShell needs.
    assert!(script.contains("\n'@\nfunction Claim("));
    assert!(crate::wsldoctor::elevate::launcher(&setup::setup_script(&plan(true, true), &markers()).unwrap())[3].len() < 32_000, "fits on a command line");
}

/// Removal deletes the data root only when it passes the same check, with `rd /s /q`, which
/// deletes links inside it instead of following them; a root that fails is left and said.
#[test]
fn removal_deletes_only_a_trusted_root_and_never_follows_links() {
    let install = plan(false, false).install.unwrap();
    let all = setup::remove_script(&install.program_dir, &install.data_root, true, &markers()).unwrap();
    in_order(
        &all,
        &[
            "public static string Check(string p)",
            "Mark 'step' 'data'",
            "$why = [QuaysideRoot]::Check($root)",
            "if ($why -eq 'ok')",
            "$env:QUAYSIDE_ROOT = $root",
            "& cmd.exe /d /c rd /s /q '\"%QUAYSIDE_ROOT%\"'",
            "if ([QuaysideRoot]::Check($root) -ne 'missing') { Mark 'left' $root }",
            "elseif ($why -ne 'missing') { Mark 'kept' \"$root|$why\" }",
        ],
    );
    assert!(!all.contains("Remove-Item -LiteralPath $root"), "Windows PowerShell's Remove-Item -Recurse can follow a junction");
    let keep = setup::remove_script(&install.program_dir, &install.data_root, false, &markers()).unwrap();
    assert!(!keep.contains("Add-Type"));
}

#[test]
fn what_setup_moved_aside_or_left_is_said_after() {
    let dir = crate::live::temp_dir("windows-ended");
    let root = r"C:\ProgramData\Quayside Windows Engine";
    std::fs::write(dir.join("moved"), format!("{root}|{root}.moved-20261228-101500|entry PC\\eve\n{root}\\config|{root}\\config.moved-20261228-101501|link\n"))
        .unwrap();
    std::fs::write(dir.join("result"), "done").unwrap();
    let ended = Ended::read(&dir, Some(0));
    assert_eq!(ended.moved.len(), 2);
    let notes = ended.notes();
    assert_eq!(
        notes[0],
        format!(
            "{root} wasn't safe to reuse: its permissions let PC\\eve in, and only SYSTEM and Administrators should be. Setup moved it to {root}.moved-20261228-101500 and made a new one. Quayside doesn't use what's in it; look through it, then delete it."
        )
    );
    assert!(notes[1].starts_with(&format!("{root}\\config wasn't safe to reuse: it's a link to another folder.")), "{}", notes[1]);
    assert!(!ended.outcome().unwrap());

    std::fs::write(dir.join("kept"), format!("{root}|owner PC\\eve")).unwrap();
    std::fs::remove_file(dir.join("moved")).unwrap();
    assert_eq!(
        Ended::read(&dir, Some(0)).notes(),
        vec![format!("Quayside didn't delete {root}: it belongs to PC\\eve, not to SYSTEM or Administrators. Check what's in it, then delete it yourself.")]
    );
    std::fs::remove_file(dir.join("kept")).unwrap();
    assert!(Ended::read(&dir, Some(0)).notes().is_empty(), "nothing to say when nothing moved");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_setup_script_refuses_paths_and_accounts_it_cant_quote() {
    let quoted = abs(r#"C:\Users\da"na\job"#, "/home/da\"na/job");
    assert!(setup::setup_script(&plan(true, false), &quoted).is_err());
    assert!(setup::setup_script(&plan(true, false), Path::new("relative/job")).is_err());
    let mut odd = plan(false, false);
    if let Some(install) = odd.install.as_mut() {
        install.account.name = r"PC\o'brien".into();
    }
    assert!(setup::setup_script(&odd, &markers()).is_err());
}

#[test]
fn removing_keeps_images_and_volumes_unless_asked() {
    let install = plan(false, false).install.unwrap();
    let keep = setup::remove_script(&install.program_dir, &install.data_root, false, &markers()).unwrap();
    in_order(&keep, &["Mark 'step' 'service'", "--unregister-service", "Mark 'step' 'files'", "Remove-Item -LiteralPath $bin", "Mark 'result' 'done'"]);
    assert!(!keep.contains("Mark 'step' 'data'") && !keep.contains("OptionalFeature"), "Windows' features stay as they are");
    let all = setup::remove_script(&install.program_dir, &install.data_root, true, &markers()).unwrap();
    in_order(&all, &["Mark 'step' 'files'", "Mark 'step' 'data'", "rd /s /q", "Mark 'left' $root"]);
}

#[test]
fn the_administrator_steps_outcome_says_what_happened() {
    let ended = |code: Option<i32>, result: Option<&str>| Ended { code, result: result.map(str::to_string), ..Ended::default() }.outcome();
    assert!(ended(Some(crate::wsldoctor::elevate::DECLINED), None).unwrap_err().to_string().contains("didn't get administrator approval"));
    assert!(!ended(Some(0), Some("done")).unwrap());
    assert!(ended(Some(0), Some("restart")).unwrap());
    match ended(Some(2), Some(&format!("checksum: dockerd.exe {DOCKERD} 1234abcd"))) {
        Err(EngineError::Command { message, detail }) => {
            assert!(message.contains("dockerd.exe") && message.contains("deleted it"), "{message}");
            assert_eq!(detail, Some(format!("expected {DOCKERD}, got 1234abcd")), "both hashes");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(ended(Some(1), Some("failed: Access is denied.")), Err(EngineError::Command { detail: Some(d), .. }) if d == "Access is denied."));
    assert!(matches!(ended(Some(1), None), Err(EngineError::Command { detail: Some(d), .. }) if d == "It exited with 1."));
}

// ───────────── Running containers ─────────────

fn engine() -> Backend {
    Backend { kind: EngineKind::WindowsContainers, exe: "docker.exe".into(), prefix: docker_prefix() }
}

fn nanoserver() -> RunSpec {
    RunSpec { image: "mcr.microsoft.com/windows/nanoserver:ltsc2025".into(), ..RunSpec::default() }
}

fn pair(args: &[String], flag: &str, value: &str) -> bool {
    args.windows(2).any(|w| w[0] == flag && w[1] == value)
}

#[test]
fn run_takes_isolation_and_windows_paths() {
    let spec = RunSpec {
        isolation: Some(Isolation::Hyperv),
        volumes: vec![VolumeSpec { source: "logs".into(), target: r"C:\logs".into(), read_only: true }],
        workdir: Some(r"C:\app".into()),
        security_opt: vec!["credentialspec=file://web.json".into()],
        ..nanoserver()
    };
    let args = engine().args_spec(&spec, false).unwrap();
    assert!(pair(&args, "--isolation", "hyperv"), "{args:?}");
    assert!(pair(&args, "--volume", r"logs:C:\logs:ro"), "{args:?}");
    assert!(pair(&args, "--workdir", r"C:\app"), "{args:?}");
    let default = engine().args_spec(&nanoserver(), false).unwrap();
    assert!(!default.iter().any(|a| a == "--isolation"), "unset leaves the engine's default, process isolation");
    let pipe = RunSpec {
        volumes: vec![VolumeSpec { source: r"\\.\pipe\docker_engine".into(), target: r"\\.\pipe\docker_engine".into(), read_only: false }],
        ..nanoserver()
    };
    assert!(engine().args_spec(&pipe, false).is_ok(), "a named pipe mounts into a Windows container");
}

#[test]
fn run_refuses_what_windows_containers_cant_take() {
    let refused = |spec: RunSpec| match engine().args_spec(&spec, false) {
        Err(EngineError::Unsupported(reason) | EngineError::InvalidInput(reason)) => reason,
        other => panic!("{other:?}"),
    };
    assert!(refused(RunSpec { privileged: true, ..nanoserver() }).contains("privileged"));
    assert!(refused(RunSpec { init: true, ..nanoserver() }).contains("init"));
    assert!(refused(RunSpec { read_only: true, ..nanoserver() }).contains("read-only"));
    assert!(refused(RunSpec { cap_add: vec!["NET_ADMIN".into()], ..nanoserver() }).contains("capabilities"));
    assert!(refused(RunSpec { sysctls: vec![("net.core.somaxconn".into(), "1024".into())], ..nanoserver() }).contains("sysctls"));
    assert!(refused(RunSpec { tmpfs: vec![r"C:\scratch".into()], ..nanoserver() }).contains("tmpfs"));
    assert!(refused(RunSpec { devices: vec!["/dev/fuse".into()], ..nanoserver() }).contains("device class"));
    assert!(refused(RunSpec { gpus: Gpus::All, isolation: Some(Isolation::Hyperv), ..nanoserver() }).contains("process isolation"));
    let linux_path = RunSpec { volumes: vec![VolumeSpec { source: "data".into(), target: "/data".into(), read_only: false }], ..nanoserver() };
    assert!(refused(linux_path).contains(r"C:\data"));
    assert!(refused(RunSpec { workdir: Some("/app".into()), ..nanoserver() }).contains(r"C:\app"));

    let gpu = engine().args_spec(&RunSpec { gpus: Gpus::All, ..nanoserver() }, false).unwrap();
    assert!(pair(&gpu, "--device", crate::engine::gpus::WINDOWS_GPU_CLASS), "every GPU through DirectX's device class: {gpu:?}");
    assert!(crate::engine::gpus::args(EngineKind::WindowsContainers, &Gpus::Devices(vec!["0".into()]), None).is_err(), "all or none");

    let linux = Backend { kind: EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
    let isolated = RunSpec { image: "alpine:3.21".into(), isolation: Some(Isolation::Process), ..RunSpec::default() };
    assert!(matches!(linux.args_spec(&isolated, false), Err(EngineError::Unsupported(_))), "isolation is for Windows containers only");
}

#[test]
fn compose_files_choose_isolation_per_service() {
    let text = "services:\n  web:\n    image: mcr.microsoft.com/windows/servercore/iis:windowsservercore-ltsc2022\n    isolation: hyperv\n  api:\n    image: api\n    isolation: process\n  db:\n    image: db\n    isolation: default\n  odd:\n    image: odd\n    isolation: sandboxed\n";
    let dir = std::env::temp_dir();
    let project = crate::engine::compose::parse(text, &dir.join("compose.yaml"), &dir, &std::collections::HashMap::new()).unwrap();
    let isolation = |name: &str| project.services.iter().find(|s| s.name == name).unwrap().options.isolation;
    assert_eq!((isolation("web"), isolation("api"), isolation("db"), isolation("odd")), (Some(Isolation::Hyperv), Some(Isolation::Process), None, None));
    assert!(project.warnings.iter().any(|w| w.contains("sandboxed")), "{:?}", project.warnings);
}

#[test]
fn a_terminal_opens_the_best_shell_a_windows_image_has() {
    let args = crate::terminal::shell_args(EngineKind::WindowsContainers);
    assert_eq!(args[..3], ["cmd.exe", "/S", "/C"]);
    in_order(&args[3], &["pwsh.exe", "powershell.exe", "cmd.exe"]);
    assert_eq!(crate::terminal::shell_args(EngineKind::Docker)[0], "sh");
}

#[test]
fn networks_are_nat_and_ipv4_only() {
    use crate::engine::networks::{NetworkSpec, args_create, check};
    let spec = NetworkSpec { name: "web".into(), subnet: Some("172.30.0.0/24".into()), ..NetworkSpec::default() };
    let checked = check(&spec, EngineKind::WindowsContainers).unwrap();
    assert_eq!(args_create(EngineKind::WindowsContainers, &checked), ["network", "create", "--driver", "nat", "--subnet", "172.30.0.0/24", "web"]);
    assert_eq!(args_create(EngineKind::Docker, &checked)[2], "--subnet", "Docker Engine's default stays bridge");
    assert!(matches!(check(&NetworkSpec { ipv6: true, ..spec }, EngineKind::WindowsContainers), Err(EngineError::Unsupported(_))));
}

#[tokio::test]
async fn linux_helpers_say_why_they_dont_run() {
    let refusal = engine().installed_helper_image().await.unwrap_err();
    assert_eq!(refusal.to_string(), NO_LINUX_HELPER);
}

// ───────────── Docker's Windows zip ─────────────

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn unpacking_checks_each_program_and_names_both_hashes_on_a_mismatch() {
    let dir = std::env::temp_dir().join(format!("quayside-windows-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let zip = zip_of(&[("docker/dockerd.exe", b"not the engine"), ("docker/docker.exe", b"cli")]);
    let pin = sha256(b"cli");
    crate::dockertools::unpack_windows_engine(zip.clone(), &[("docker.exe", &pin)], &dir).unwrap();
    assert_eq!(std::fs::read(dir.join("docker.exe")).unwrap(), b"cli");
    assert_eq!(std::fs::read_to_string(dir.join("docker.pin")).unwrap(), pin);

    match crate::dockertools::unpack_windows_engine(zip.clone(), &[("dockerd.exe", DOCKERD)], &dir) {
        Err(EngineError::Command { message, detail }) => {
            assert!(message.contains("didn't match its pinned checksum"), "{message}");
            assert_eq!(detail, Some(format!("expected {DOCKERD}, got {}", sha256(b"not the engine"))));
        }
        other => panic!("{other:?}"),
    }
    assert!(!dir.join("dockerd.exe").exists() && !dir.join("dockerd.download").exists(), "nothing unchecked is left behind");
    assert!(
        crate::dockertools::unpack_windows_engine(zip, &[("containerd-shim-runhcs-v1.exe", SHIM)], &dir).unwrap_err().to_string().contains("didn't contain")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn docker_publishes_a_pinned_windows_engine_for_x64_and_arm64() {
    for arch in ["x86_64", "aarch64"] {
        let pins = crate::dockertools::windows_engine_pins(arch).unwrap();
        assert_eq!(pins.map(|(file, _)| file), ["docker.exe", "dockerd.exe", "containerd-shim-runhcs-v1.exe"]);
        assert!(pins.iter().all(|(_, sha)| sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit())));
        let download = crate::dockertools::windows_engine_download(arch).unwrap();
        assert!(download.url.starts_with("https://download.docker.com/win/static/stable/"), "{}", download.url);
    }
    assert!(crate::dockertools::windows_engine_pins("x86").is_none());
    assert!(!crate::dockertools::windows_engine_current(Path::new("/no/such/folder"), "x86_64"));
}

#[test]
fn the_flag_ships_in_labs_for_windows_only() {
    let meta = crate::features::meta(FeatureId::WindowsContainers);
    assert!(meta.shipped);
    assert_eq!(meta.os, [crate::features::Os::Windows]);
    assert_eq!(meta.docs, "engines#windows-containers");
}
