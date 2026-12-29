//! Podman machines: listed from `podman machine list --format json`, started and stopped. Podman
//! makes, changes and removes its machines itself (`podman machine init`, `set` and `rm`), so
//! Quayside leaves that to it. On Linux, Podman runs containers directly, with no machine.

use std::{path::PathBuf, time::Duration};

use serde_json::Value;

use super::{Abilities, Action, Look, Machine, MachineState, Owner, Provider, ProviderView, machine_id, rested, snapshots::Store};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        json_records,
        model::EngineKind,
        parse::{parse_size, parse_time},
        strings,
    },
    wsldoctor::{Ability, inventory, measure},
};

pub const NO_CREATE: &str = "Quayside starts and stops Podman machines. Make, change and remove them with podman machine.";
const NATIVE: &str = "Podman runs containers directly on Linux, with no machine.";
const MISSING: &str = "Podman isn't installed.";
const NO_SNAPSHOTS: &str = "Podman machines have no snapshots.";
/// Starting a machine boots a VM, which can take a minute the first time.
const START: Duration = Duration::from_secs(5 * 60);

const FALLBACKS: &[&str] = if cfg!(windows) {
    &[r"C:\Program Files\RedHat\Podman\podman.exe"]
} else if cfg!(target_os = "macos") {
    &["/opt/podman/bin/podman", "/opt/homebrew/bin/podman", "/usr/local/bin/podman"]
} else {
    &[]
};

pub fn exe() -> Option<PathBuf> {
    cli::find_executable("podman", FALLBACKS)
}

/// The WSL distro a Podman machine runs in: its name, with `podman-` in front unless it has it.
pub fn distro_name(machine: &str) -> String {
    if machine.to_ascii_lowercase().starts_with("podman") { machine.to_string() } else { format!("podman-{machine}") }
}

/// A machine as `podman machine list --format json` gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listed {
    pub name: String,
    pub default: bool,
    pub running: bool,
    pub starting: bool,
    pub vm_type: Option<String>,
    pub cpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub created_ms: Option<u64>,
}

/// Bytes from a number, a number in a string (Podman 5) or a size with its unit (Podman 4).
fn bytes(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok().or_else(|| parse_size(s.trim())),
        _ => None,
    }
}

fn truth(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Reads `podman machine list --format json`. Output it can't read is an error, not no machines.
pub fn parse_list(out: &str) -> Result<Vec<Listed>, String> {
    let out = out.trim();
    if out.is_empty() || out == "[]" {
        return Ok(Vec::new());
    }
    let records = json_records(out);
    if records.is_empty() {
        return Err(format!("Podman listed its machines in a form Quayside can't read: {}", out.chars().take(200).collect::<String>()));
    }
    Ok(records
        .iter()
        .filter_map(|r| {
            let name = r.get("Name").and_then(Value::as_str)?.trim_end_matches('*').to_string();
            Some(Listed {
                default: truth(r.get("Default")),
                running: truth(r.get("Running")),
                starting: truth(r.get("Starting")),
                vm_type: r.get("VMType").and_then(Value::as_str).map(str::to_string).filter(|v| !v.is_empty()),
                cpus: r.get("CPUs").and_then(Value::as_u64).map(|c| c as u32),
                memory_bytes: bytes(r.get("Memory")),
                disk_bytes: bytes(r.get("DiskSize")),
                created_ms: r.get("Created").and_then(Value::as_str).and_then(parse_time).map(|s| s as u64 * 1000),
                name,
            })
        })
        .collect())
}

fn view(look: &Look) -> ProviderView {
    let reason = if crate::engine::PODMAN_NATIVE {
        Some(NATIVE.to_string())
    } else if look.podman.is_none() {
        Some(MISSING.to_string())
    } else {
        None
    };
    ProviderView {
        provider: Provider::Podman,
        label: Provider::Podman.label(),
        available: reason.is_none(),
        reason,
        version: None,
        create: Ability::no(NO_CREATE),
        snapshots: Ability::no(NO_SNAPSHOTS),
    }
}

pub fn abilities(state: MachineState) -> Abilities {
    let running = state == MachineState::Running;
    Abilities {
        start: if running || matches!(state, MachineState::Starting | MachineState::Waking) { Ability::no("It's running.") } else { Ability::yes() },
        stop: if running { Ability::yes() } else { Ability::no("It isn't running.") },
        terminal: if running { Ability::yes() } else { Ability::no("Start it first.") },
        files: Ability::no("Open a terminal to reach a Podman machine's files."),
        set_default: Ability::no("Podman picks its default machine with podman system connection default."),
        duplicate: Ability::no("Podman can't copy a machine."),
        delete: Ability::no("Remove Podman machines with podman machine rm, which also removes their images and containers."),
        snapshot: Ability::no(NO_SNAPSHOTS),
        restore: Ability::no(NO_SNAPSHOTS),
    }
}

pub fn machine(look: &Look, store: &Store, listed: &Listed, disk_bytes: Option<u64>) -> Machine {
    let id = machine_id(Provider::Podman, &listed.name);
    let in_use = look.active == Some(EngineKind::Podman)
        && look.podman_machine.as_deref().map_or(listed.default || listed.running, |m| m.eq_ignore_ascii_case(&listed.name));
    let state = match look.rest_of(EngineKind::Podman, &listed.name) {
        Some(phase) => rested(phase),
        None if listed.starting => MachineState::Starting,
        None if listed.running => MachineState::Running,
        None => MachineState::Stopped,
    };
    Machine {
        id: id.clone(),
        provider: Provider::Podman,
        name: listed.name.clone(),
        state,
        default: listed.default,
        version: None,
        os: Some("Fedora CoreOS".into()),
        arch: Some(super::catalog::arch().into()),
        cpus: listed.cpus,
        memory_bytes: listed.memory_bytes,
        disk_bytes,
        disk_limit_bytes: listed.disk_bytes,
        path: None,
        owner: Owner::You,
        engine: in_use.then_some(EngineKind::Podman),
        docker: false,
        user: None,
        created_ms: listed.created_ms,
        image: None,
        snapshots: store.summary(&id),
        note: match state {
            MachineState::Resting => Some("Resource saver stopped it while Podman sat idle. Start wakes it.".into()),
            _ => listed.vm_type.as_ref().map(|v| format!("Runs on {v}.")),
        },
        can: abilities(state),
    }
}

pub async fn list(look: &Look, store: &Store) -> (ProviderView, Vec<Machine>) {
    let view = view(look);
    let Some(podman) = look.podman.clone().filter(|_| view.available) else { return (view, Vec::new()) };
    let listed = match cli::capture(&podman, &strings(&["machine", "list", "--format", "json"]), Duration::from_secs(30)).await {
        Ok(out) if out.success => parse_list(&out.stdout),
        Ok(out) => Err(cli::command_error(&out.stderr, &out.stdout).to_string()),
        Err(e) => Err(e.to_string()),
    };
    let listed = match listed {
        Ok(listed) => listed,
        Err(reason) => return (ProviderView { available: false, reason: Some(reason), ..view }, Vec::new()),
    };
    // On WSL a machine's disk is its distro's, which WSL's registry entries say where to find.
    let lxss = if cfg!(windows) { tokio::task::spawn_blocking(inventory::lxss).await.unwrap_or_default() } else { inventory::Lxss::default() };
    let machines = listed
        .iter()
        .map(|l| {
            let distro = distro_name(&l.name);
            let disk = lxss.distros.iter().find(|r| r.name.eq_ignore_ascii_case(&distro)).and_then(|r| measure::file_size(&r.disk())).map(|s| s.on_disk);
            machine(look, store, l, disk)
        })
        .collect();
    (view, machines)
}

fn podman(look: &Look) -> EngineResult<PathBuf> {
    look.podman.clone().ok_or_else(|| EngineError::Unsupported(if crate::engine::PODMAN_NATIVE { NATIVE } else { MISSING }.into()))
}

pub async fn act(look: &Look, machine: &Machine, action: Action) -> EngineResult<()> {
    let podman = podman(look)?;
    let verb = match action {
        Action::Start => "start",
        Action::Stop => "stop",
        Action::SetDefault => return Err(EngineError::Unsupported(machine.can.set_default.reason.clone().unwrap_or_default())),
    };
    let out = cli::capture(&podman, &strings(&["machine", verb, &machine.name]), START).await?;
    if out.success || (action == Action::Start && out.stderr.contains("already running")) {
        Ok(())
    } else {
        Err(crate::streams::exit_error(&podman, None, &out.stderr, &out.stdout))
    }
}

pub fn shell(look: &Look, name: &str) -> EngineResult<(PathBuf, Vec<String>)> {
    Ok((podman(look)?, strings(&["machine", "ssh", name])))
}
