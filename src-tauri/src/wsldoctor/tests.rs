use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio_util::sync::CancellationToken;

use super::{
    Ability, Disk, Owner, Role,
    actions::{self, Action, Inside, Program, Recorder, Situation, Step},
    inventory, list, reclaim_command, restart_plan, wslconfig,
};
use crate::{engine::error::EngineError, locks::LockExt};

const GIB: u64 = 1 << 30;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wslconfig").join(name)).unwrap()
}

// ───────────── .wslconfig ─────────────

#[test]
fn an_edit_keeps_every_comment_key_and_line_it_doesnt_change() {
    let before = fixture("commented.wslconfig");
    let change = wslconfig::Change { memory_bytes: Some(12 * GIB), reclaim: Some(wslconfig::ReclaimChoice::Gradual) };
    assert_eq!(wslconfig::apply(&before, &change), fixture("commented.after.wslconfig"));
    // Reading it back says what WSL will do.
    let after = wslconfig::apply(&before, &change);
    assert_eq!(wslconfig::get(&after, "wsl2", "memory").as_deref(), Some("12GB"), "the inline comment isn't part of the value");
    assert_eq!(wslconfig::get(&after, "WSL2", "MEMORY").as_deref(), Some("12GB"), "sections and keys ignore case, as WSL reads them");
    assert_eq!(wslconfig::get(&after, "experimental", "autoMemoryReclaim").as_deref(), Some("gradual"));
}

#[test]
fn an_edit_keeps_line_endings_and_adds_what_isnt_there() {
    let crlf = "[wsl2]\r\nswap=0\r\n";
    assert_eq!(wslconfig::set(crlf, "wsl2", "memory", Some("8GB")), "[wsl2]\r\nswap=0\r\nmemory=8GB\r\n");
    assert_eq!(
        wslconfig::set("[wsl2]\nswap=0", "experimental", "autoMemoryReclaim", Some("dropCache")),
        "[wsl2]\nswap=0\n\n[experimental]\nautoMemoryReclaim=dropCache",
        "no newline at the end stays that way"
    );
    assert_eq!(wslconfig::set("", "wsl2", "memory", Some("8GB")), "[wsl2]\nmemory=8GB\n", "a new file");
    // A key set twice: both lines agree after the change, each keeping its own spacing.
    let twice = "[wsl2]\nmemory=4GB\n[experimental]\nsparseVhd=true\n[wsl2]\nmemory = 6GB\n";
    assert_eq!(wslconfig::set(twice, "wsl2", "memory", Some("8GB")), "[wsl2]\nmemory=8GB\n[experimental]\nsparseVhd=true\n[wsl2]\nmemory = 8GB\n");
    // A commented-out line is left alone, and the new one goes after the section's last setting.
    let commented = "[wsl2]\n# memory=2GB\nprocessors=4\n# swap later\n\n[general]\n";
    assert_eq!(wslconfig::set(commented, "wsl2", "memory", Some("8GB")), "[wsl2]\n# memory=2GB\nprocessors=4\nmemory=8GB\n# swap later\n\n[general]\n");
}

#[test]
fn leaving_a_setting_to_wsl_removes_only_its_lines() {
    let text = "[wsl2]\nmemory=8GB\nprocessors=4\n[experimental]\nautoMemoryReclaim=disabled\n";
    let change = wslconfig::Change { memory_bytes: Some(0), reclaim: Some(wslconfig::ReclaimChoice::Default) };
    assert_eq!(wslconfig::apply(text, &change), "[wsl2]\nprocessors=4\n[experimental]\n");
    assert_eq!(wslconfig::apply(text, &wslconfig::Change::default()), text, "nothing asked, nothing changes");
}

#[test]
fn utf16_and_a_byte_order_mark_survive_an_edit() {
    let stored = wslconfig::Stored { text: "\u{feff}[wsl2]\r\nmemory=4GB\r\n".into(), utf16: true };
    let bytes = wslconfig::encode(&stored);
    assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
    let back = wslconfig::decode(&bytes).unwrap();
    assert!(back.utf16);
    let edited = wslconfig::set(&back.text, "wsl2", "memory", Some("8GB"));
    assert_eq!(edited, "\u{feff}[wsl2]\r\nmemory=8GB\r\n", "the header after a byte order mark still reads as [wsl2]");
    assert!(wslconfig::decode(&[0xC3, 0x28]).is_none(), "text that isn't UTF-8 or UTF-16 is left alone");
}

#[test]
fn sizes_read_and_write_as_wsl_does() {
    assert_eq!(wslconfig::parse_size("8GB"), Some(8 * GIB));
    assert_eq!(wslconfig::parse_size(" 8gb "), Some(8 * GIB));
    assert_eq!(wslconfig::parse_size("512MB"), Some(512 << 20));
    assert_eq!(wslconfig::parse_size("8G"), Some(8 * GIB), "the B can go");
    assert_eq!(wslconfig::parse_size("1073741824"), Some(GIB), "bytes need no unit");
    assert_eq!(wslconfig::parse_size("2.5GB"), Some(5 * GIB / 2));
    assert_eq!(wslconfig::parse_size("lots"), None);
    assert_eq!(wslconfig::format_size(8 * GIB), "8GB");
    assert_eq!(wslconfig::format_size(1536 << 20), "1536MB");
    assert!(wslconfig::check_memory(512 << 20, Some(64 * GIB)).is_some());
    assert!(wslconfig::check_memory(128 * GIB, Some(64 * GIB)).unwrap().contains("64 GB"));
    assert_eq!(wslconfig::check_memory(16 * GIB, Some(64 * GIB)), None);
    assert_eq!(wslconfig::check_memory(0, Some(64 * GIB)), None, "0 leaves it to WSL");
    assert_eq!(wslconfig::Reclaim::parse("DROPCACHE"), wslconfig::Reclaim::DropCache);
    assert_eq!(wslconfig::Reclaim::parse("whatever"), wslconfig::Reclaim::DropCache, "WSL drops the cache for a value it doesn't know");
}

#[test]
fn saving_writes_the_temporary_copy_it_was_given_and_refuses_a_file_that_changed() {
    let dir = std::env::temp_dir().join(format!("quayside-wslconfig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(".wslconfig");
    std::fs::write(&path, fixture("commented.wslconfig")).unwrap();
    let change = wslconfig::Change { memory_bytes: Some(12 * GIB), reclaim: Some(wslconfig::ReclaimChoice::Gradual) };
    // On a PC with 64 GB, so the 12 GB asked for fits whatever runs the test.
    let host = Some(64 * GIB);
    let preview = wslconfig::preview_on(&path, &change, host).unwrap();
    assert!(!preview.creates && !preview.unchanged);
    assert!(preview.diff.iter().any(|l| l.text == "autoMemoryReclaim=gradual"));
    // Someone edits the file between the preview and the save.
    std::fs::write(&path, fixture("commented.wslconfig") + "# edited\n").unwrap();
    let refused = wslconfig::save_on(&path, &change, &preview.fingerprint, host).unwrap_err();
    assert!(refused.to_string().contains("changed since Quayside read it"), "{refused}");
    std::fs::write(&path, fixture("commented.wslconfig")).unwrap();
    let view = wslconfig::save_on(&path, &change, &preview.fingerprint, host).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), fixture("commented.after.wslconfig"));
    assert_eq!((view.memory_bytes, view.reclaim, view.reclaim_set, view.sparse_vhd), (Some(12 * GIB), wslconfig::Reclaim::Gradual, true, Some(true)));
    // A missing file is made, with only what was asked.
    let fresh = dir.join("new.wslconfig");
    let p = wslconfig::preview_on(&fresh, &change, host).unwrap();
    assert!(p.creates);
    wslconfig::save_on(&fresh, &change, &p.fingerprint, host).unwrap();
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "[wsl2]\nmemory=12GB\n\n[experimental]\nautoMemoryReclaim=gradual\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_file_reads_as_wsls_defaults() {
    let view = wslconfig::view(Path::new(r"C:\definitely\not\here\.wslconfig"));
    assert!(!view.exists && view.problem.is_none());
    assert_eq!((view.memory_bytes, view.reclaim, view.reclaim_set), (None, wslconfig::Reclaim::DropCache, false));
}

#[test]
fn changes_arrive_as_the_ui_sends_them() {
    let change: wslconfig::Change = serde_json::from_value(serde_json::json!({ "memoryBytes": 8589934592u64, "reclaim": "gradual" })).unwrap();
    assert_eq!(change, wslconfig::Change { memory_bytes: Some(8 * GIB), reclaim: Some(wslconfig::ReclaimChoice::Gradual) });
    assert!(serde_json::from_value::<wslconfig::Change>(serde_json::json!({ "kernel": "C:\\evil" })).is_err(), "only the two settings it edits");
}

// ───────────── Plans ─────────────

fn disk(id: &str, owner: Owner, role: Role, distro: &str) -> Disk {
    Disk {
        id: id.into(),
        owner,
        role,
        label: inventory::label(owner, distro),
        distro: Some(distro.into()),
        path: format!(r"C:\wsl\{distro}\{}", if role == Role::Data { "quayside-data.vhdx" } else { "ext4.vhdx" }),
        on_disk_bytes: 46 * GIB,
        length_bytes: 46 * GIB,
        sparse: false,
        running: true,
        used_bytes: Some(12 * GIB),
        limit_bytes: Some(1024 * GIB),
        used_at_ms: None,
        reclaimable_bytes: Some(33 * GIB),
        managed: owner.managed(),
        compact: Ability::yes(),
        make_sparse: Ability::yes(),
        manual: Vec::new(),
    }
}

fn here(running: &[&str]) -> Situation {
    Situation {
        running: running.iter().map(|s| s.to_string()).collect(),
        sessions: vec!["wslc-cli-me".into()],
        docker: Some("Ubuntu-24.04".into()),
        tool: "Optimize-VHD".into(),
    }
}

fn path(d: &Disk) -> PathBuf {
    PathBuf::from(&d.path)
}

#[test]
fn compacting_a_data_disk_stops_only_its_engine() {
    let d = disk("docker:data", Owner::Docker, Role::Data, "Ubuntu-24.04");
    let steps = actions::steps(&d, Action::Compact, &here(&["Ubuntu-24.04", "docker-desktop", "quayside-k3s"])).unwrap();
    assert_eq!(
        steps,
        [
            Step::Approve(vec![path(&d)]),
            Step::StopDocker("Ubuntu-24.04".into()),
            Step::Trim(Inside::Distro("Ubuntu-24.04".into()), "/mnt/quayside-data".into()),
            Step::Detach("Ubuntu-24.04".into()),
            Step::Compact,
            Step::StartDocker("Ubuntu-24.04".into()),
        ],
        "Windows asks first, and WSL keeps running: a data disk is let go of on its own"
    );
    let plan = actions::plan(&d, Action::Compact, &here(&["Ubuntu-24.04", "docker-desktop"])).unwrap();
    assert_eq!((plan.frees_bytes, plan.stops.as_deref(), plan.shuts_down, plan.admin), (Some(33 * GIB), Some("Docker Engine"), false, true));
    assert_eq!(plan.engine, Some(crate::engine::model::EngineKind::Docker));
    assert_eq!(plan.items[0].title, "Ask Windows for administrator approval");
}

#[test]
fn compacting_a_distros_own_disk_shuts_wsl_down_and_names_what_stops() {
    let d = disk("docker:system", Owner::Docker, Role::System, "Ubuntu-24.04");
    let at = here(&["Ubuntu-24.04", "docker-desktop", "quayside-k3s", "Debian"]);
    let steps = actions::steps(&d, Action::Compact, &at).unwrap();
    assert_eq!(
        steps,
        [
            Step::Approve(vec![path(&d)]),
            Step::Trim(Inside::Distro("Ubuntu-24.04".into()), "/".into()),
            Step::StopDocker("Ubuntu-24.04".into()),
            Step::Terminate("Ubuntu-24.04".into()),
            Step::Shutdown(vec!["docker-desktop".into(), "quayside-k3s".into(), "Debian".into()]),
            Step::Compact,
            Step::StartDocker("Ubuntu-24.04".into()),
            Step::StartCluster,
        ]
    );
    let plan = actions::plan(&d, Action::Compact, &at).unwrap();
    assert!(plan.shuts_down);
    let stopping: Vec<(&str, bool)> = plan.shutdown.iter().map(|s| (s.name.as_str(), s.restarts)).collect();
    assert_eq!(
        stopping,
        [("docker-desktop", false), ("quayside-k3s", true), ("Debian", false)],
        "Quayside starts its own again, and says the rest stay stopped"
    );
    assert!(plan.items.iter().any(|i| i.command.as_deref() == Some("wsl --shutdown")));
}

#[test]
fn a_stopped_engine_is_compacted_without_starting_it() {
    let d = disk("podman:podman-machine-default", Owner::Podman, Role::System, "podman-machine-default");
    let steps = actions::steps(&d, Action::Compact, &here(&[])).unwrap();
    assert_eq!(steps, [Step::Approve(vec![path(&d)]), Step::Shutdown(Vec::new()), Step::Compact]);
    let plan = actions::plan(&d, Action::Compact, &here(&[])).unwrap();
    assert!(plan.note.unwrap().contains("can't trim it first"), "a stopped engine can't be trimmed, and the preview says so");
    assert_eq!(plan.stops, None, "nothing of Quayside's stops");
}

#[test]
fn wsl_containers_compacts_by_ending_its_session() {
    let d = Disk { path: r"C:\wslc\sessions\wslc-cli-me\storage.vhdx".into(), ..disk("wslc:wslc-cli-me", Owner::Wslc, Role::Session, "wslc-cli-me") };
    let steps = actions::steps(&d, Action::Compact, &here(&["docker-desktop"])).unwrap();
    assert_eq!(
        steps,
        [
            Step::Approve(vec![path(&d)]),
            Step::Trim(Inside::Session("wslc-cli-me".into()), "/var/lib/docker".into()),
            Step::StopSession("wslc-cli-me".into()),
            Step::Compact,
            Step::StartSession("wslc-cli-me".into()),
        ],
        "WSL Containers runs a VM of its own, so no WSL distro stops"
    );
    let theirs = Disk { managed: false, ..d.clone() };
    assert!(actions::steps(&theirs, Action::Compact, &here(&[])).is_err(), "another program's session is left alone");
    assert!(actions::steps(&d, Action::Sparse, &here(&[])).is_err());
}

#[test]
fn the_cluster_trims_before_it_stops() {
    let d = disk("kubernetes:data", Owner::Kubernetes, Role::Data, "quayside-k3s");
    let steps = actions::steps(&d, Action::Compact, &here(&["quayside-k3s"])).unwrap();
    assert_eq!(
        steps,
        [
            Step::Approve(vec![path(&d)]),
            Step::Trim(Inside::Distro("quayside-k3s".into()), "/mnt/quayside-data".into()),
            Step::StopCluster,
            Step::Detach("quayside-k3s".into()),
            Step::Compact,
            Step::StartCluster,
        ]
    );
}

#[test]
fn making_a_disk_sparse_needs_no_administrator() {
    let d = disk("kubernetes:system", Owner::Kubernetes, Role::System, "quayside-k3s");
    let at = here(&["quayside-k3s", "Ubuntu-24.04"]);
    let steps = actions::steps(&d, Action::Sparse, &at).unwrap();
    assert_eq!(
        steps,
        [
            Step::StopCluster,
            Step::Shutdown(vec!["Ubuntu-24.04".into()]),
            Step::SetSparse("quayside-k3s".into()),
            Step::StartCluster,
            Step::StartDocker("Ubuntu-24.04".into())
        ]
    );
    let plan = actions::plan(&d, Action::Sparse, &at).unwrap();
    assert!(!plan.admin && plan.tool.is_none() && plan.frees_bytes.is_none());
    assert!(plan.note.unwrap().contains("experimental"));
    let sparse = Disk { sparse: true, ..d.clone() };
    assert!(actions::steps(&sparse, Action::Sparse, &at).is_err(), "it's sparse already");
    let data = disk("docker:data", Owner::Docker, Role::Data, "Ubuntu-24.04");
    assert!(actions::steps(&data, Action::Sparse, &at).is_err(), "only a distro's own disk");
    let yours = disk("distro:Debian", Owner::Distro, Role::System, "Debian");
    assert!(actions::steps(&yours, Action::Compact, &at).is_err(), "your distros are yours to change");
}

#[test]
fn each_step_runs_exactly_this_command() {
    let cases: Vec<(Step, Program, &str)> = vec![
        (Step::StopCluster, Program::Wsl, "wsl --terminate quayside-k3s"),
        (Step::StopMachine("podman-machine-default".into()), Program::Podman, "podman machine stop podman-machine-default"),
        (Step::StopSession("wslc-cli-me".into()), Program::Wslc, "wslc --session wslc-cli-me system session terminate"),
        (Step::Trim(Inside::Distro("Ubuntu-24.04".into()), "/".into()), Program::Wsl, "wsl -d Ubuntu-24.04 -u root --exec fstrim -v /"),
        (
            Step::Trim(Inside::Session("wslc-cli-me".into()), "/var/lib/docker".into()),
            Program::Wslc,
            "wslc --session wslc-cli-me system session run fstrim -v /var/lib/docker",
        ),
        (Step::Terminate("Ubuntu-24.04".into()), Program::Wsl, "wsl --terminate Ubuntu-24.04"),
        (Step::Shutdown(vec!["Debian".into()]), Program::Wsl, "wsl --shutdown"),
        (Step::SetSparse("Ubuntu-24.04".into()), Program::Wsl, "wsl --manage Ubuntu-24.04 --set-sparse true"),
        (Step::StartMachine("podman-machine-default".into()), Program::Podman, "podman machine start podman-machine-default"),
        (Step::StartSession("wslc-cli-me".into()), Program::Wslc, "wslc list"),
    ];
    for (step, program, line) in cases {
        let (p, args) = step.command().unwrap();
        assert_eq!((p, actions::shown(p, &args)), (program, line.to_string()), "{step:?}");
    }
    let (_, stop) = Step::StopDocker("Ubuntu-24.04".into()).command().unwrap();
    assert_eq!(stop[..7], ["-d", "Ubuntu-24.04", "-u", "root", "--exec", "sh", "-c"]);
    assert_eq!(stop[7], crate::engine::datadisk::docker_stop());
    assert_eq!(Step::StartDocker("Ubuntu-24.04".into()).command().unwrap().1, crate::engine::docker::start_args("Ubuntu-24.04"));
    assert!(Step::Compact.command().is_none() && Step::Approve(Vec::new()).command().is_none(), "the administrator step isn't a plain command");
}

// ───────────── Running a plan ─────────────

fn run(recorder: Arc<Recorder>, steps: &[Step], token: &CancellationToken) -> Result<Vec<String>, EngineError> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(actions::execute(recorder, steps, &|_| {}, token))
}

#[test]
fn a_plan_runs_in_its_order() {
    let d = disk("docker:system", Owner::Docker, Role::System, "Ubuntu-24.04");
    let steps = actions::steps(&d, Action::Compact, &here(&["Ubuntu-24.04", "quayside-k3s"])).unwrap();
    let recorder = Arc::new(Recorder::default());
    run(recorder.clone(), &steps, &CancellationToken::new()).unwrap();
    assert_eq!(*recorder.done.lock_safe(), steps);
}

#[test]
fn what_stopped_starts_again_when_compacting_fails() {
    let d = disk("docker:system", Owner::Docker, Role::System, "Ubuntu-24.04");
    let steps = actions::steps(&d, Action::Compact, &here(&["Ubuntu-24.04", "quayside-k3s"])).unwrap();
    let recorder = Arc::new(Recorder { fail: Some(Step::Compact), ..Default::default() });
    let error = run(recorder.clone(), &steps, &CancellationToken::new()).unwrap_err();
    assert_eq!(error.to_string(), "It failed.");
    let done = recorder.done.lock_safe().clone();
    assert_eq!(done[done.len() - 3..], [Step::Compact, Step::StartDocker("Ubuntu-24.04".into()), Step::StartCluster]);
}

#[test]
fn a_declined_prompt_stops_nothing() {
    let d = disk("docker:data", Owner::Docker, Role::Data, "Ubuntu-24.04");
    let steps = actions::steps(&d, Action::Compact, &here(&["Ubuntu-24.04"])).unwrap();
    let recorder = Arc::new(Recorder { fail: Some(steps[0].clone()), ..Default::default() });
    assert!(run(recorder.clone(), &steps, &CancellationToken::new()).is_err());
    assert_eq!(*recorder.done.lock_safe(), [steps[0].clone()], "nothing stops until Windows' prompt is approved");
}

#[test]
fn a_cancelled_plan_starts_what_it_stopped() {
    let d = disk("docker:data", Owner::Docker, Role::Data, "Ubuntu-24.04");
    let steps = actions::steps(&d, Action::Compact, &here(&["Ubuntu-24.04"])).unwrap();
    let before = CancellationToken::new();
    before.cancel();
    let recorder = Arc::new(Recorder::default());
    assert!(matches!(run(recorder.clone(), &steps, &before), Err(EngineError::Cancelled)));
    assert!(recorder.done.lock_safe().is_empty(), "a job cancelled before it starts does nothing");
    // Cancelled once Docker Engine has stopped: it starts again, and nothing else runs.
    let token = CancellationToken::new();
    let recorder = Arc::new(Recorder { cancel_after: Some((Step::StopDocker("Ubuntu-24.04".into()), token.clone())), ..Default::default() });
    assert!(matches!(run(recorder.clone(), &steps, &token), Err(EngineError::Cancelled)));
    assert_eq!(*recorder.done.lock_safe(), [steps[0].clone(), Step::StopDocker("Ubuntu-24.04".into()), Step::StartDocker("Ubuntu-24.04".into())]);
}

#[test]
fn restarting_wsl_starts_quaysides_engines_again() {
    let at = here(&["Ubuntu-24.04", "quayside-k3s", "docker-desktop", "podman-machine-default"]);
    let steps = actions::restart_steps(&at);
    assert_eq!(
        steps,
        [
            Step::Shutdown(vec!["Ubuntu-24.04".into(), "quayside-k3s".into(), "docker-desktop".into(), "podman-machine-default".into()]),
            Step::StartDocker("Ubuntu-24.04".into()),
            Step::StartCluster,
            Step::StartMachine("podman-machine-default".into()),
        ]
    );
    let plan = restart_plan(&steps);
    let stopping: Vec<(&str, bool)> = plan.stops.iter().map(|s| (s.name.as_str(), s.restarts)).collect();
    assert_eq!(stopping, [("Ubuntu-24.04", true), ("quayside-k3s", true), ("docker-desktop", false), ("podman-machine-default", true)]);
    assert_eq!(plan.items[0].command.as_deref(), Some("wsl --shutdown"));
}

// ───────────── What WSL says ─────────────

/// `wsl --manage <distro> --set-sparse true` on WSL 3.1.0 while other distros keep the VM up.
const SPARSE_IN_USE: &str = "The operation could not be completed because the VHD is currently in use. To force WSL to stop use: wsl.exe --shutdown\r\nError code: Wsl/Service/ERROR_SHARING_VIOLATION\r\nIf this error was unexpected, please consider searching for existing issues or filing a new issue at https://github.com/microsoft/WSL/issues\r\n";
/// The same on WSL 2.5, which wanted --allow-unsafe (microsoft/WSL#13075).
const SPARSE_OLD: &str = "Sparse VHD support is currently disabled due to potential data corruption.\r\nTo force a distribution to use a sparse vhd, please run:\r\nwsl.exe --manage <DistributionName> --set-sparse --allow-unsafe\r\nError code: Wsl/Service/E_INVALIDARG\r\n";

#[test]
fn reads_what_set_sparse_says() {
    let in_use = actions::sparse_outcome(false, SPARSE_IN_USE, "", "Ubuntu-24.04").unwrap_err();
    assert!(in_use.to_string().starts_with("WSL still has Ubuntu-24.04's disk open"), "{in_use}");
    let old = actions::sparse_outcome(false, SPARSE_OLD, "", "Ubuntu-24.04").unwrap_err();
    assert!(matches!(old, EngineError::Unsupported(ref m) if m.contains("wsl --update")), "Quayside never passes --allow-unsafe: {old}");
    let ok = actions::sparse_outcome(
        true,
        "Sparse VHDs are currently experimental. If you encounter unexpected behavior, please file an issue at https://github.com/microsoft/WSL.\r\n",
        "",
        "x",
    )
    .unwrap();
    assert!(ok.unwrap().starts_with("Sparse VHDs are currently experimental"));
    assert_eq!(actions::sparse_outcome(true, "", "", "x").unwrap(), None);
}

#[test]
fn reclaim_runs_as_root_in_one_of_quaysides_distros() {
    let known = inventory::Known { docker: Some("Ubuntu-24.04".into()) };
    let running = ["docker-desktop".to_string(), "Debian".to_string(), "quayside-k3s".to_string()];
    let (program, args) = reclaim_command("wsl", &running, &known).unwrap();
    assert_eq!(program, Program::Wsl);
    assert_eq!(args[..6], ["-d", "quayside-k3s", "-u", "root", "--exec", "sh"], "never another program's distro or yours");
    assert!(reclaim_command("wsl", &["docker-desktop".to_string()], &known).is_err());
    let (program, args) = reclaim_command("wslc:wslc-cli-me", &[], &known).unwrap();
    assert_eq!((program, &args[..5]), (Program::Wslc, &["--session", "wslc-cli-me", "system", "session", "run"].map(String::from)[..]));
    assert!(reclaim_command("wslc:someone-elses", &[], &known).is_err());
}

#[test]
fn names_read_as_a_sentence() {
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(list(&names(&[])), "");
    assert_eq!(list(&names(&["a"])), "a");
    assert_eq!(list(&names(&["a", "b"])), "a and b");
    assert_eq!(list(&names(&["a", "b", "c"])), "a, b and c");
}

#[test]
fn a_disk_serializes_as_the_page_reads_it() {
    let d = disk("docker:data", Owner::Docker, Role::Data, "Ubuntu-24.04");
    let json = serde_json::to_value(&d).unwrap();
    for key in [
        "id",
        "owner",
        "role",
        "label",
        "distro",
        "path",
        "onDiskBytes",
        "lengthBytes",
        "sparse",
        "running",
        "usedBytes",
        "limitBytes",
        "usedAtMs",
        "reclaimableBytes",
        "managed",
        "compact",
        "makeSparse",
        "manual",
    ] {
        assert!(json.get(key).is_some(), "{key}");
    }
    assert_eq!(json["owner"], "docker");
    assert_eq!(json["compact"], serde_json::json!({ "available": true, "reason": null }));
}
