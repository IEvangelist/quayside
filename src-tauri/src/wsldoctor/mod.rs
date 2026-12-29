//! WSL disk and memory (docs/specs/w2-wsl-doctor.md, website/content/docs/storage.md).
//!
//! Every disk WSL keeps on this PC, with what it takes on the drive against what it holds inside,
//! and the memory WSL's VMs hold, so the Storage page can say what Compact Now would free and give
//! cached memory back:
//!
//! - `inventory` finds the disks from WSL's registry entries, WSL Containers' sessions folder and
//!   what Quayside knows of its engines, and says whose each one is. Quayside changes only its own
//!   engines' disks; your distros and Docker Desktop's are read, and the page shows the commands
//!   that shrink them.
//! - `measure` reads each file's size on the drive and, inside each running distro or session,
//!   `df` and memory. A stopped distro is never started just to look.
//! - `memory` reads what each VM holds from Windows' process list.
//! - `wslconfig` reads and edits `.wslconfig`, keeping its comments and every key it doesn't know.
//! - `actions` plans and runs Compact Now, Make Sparse and Restart WSL; `elevate` is the one step
//!   that needs an administrator.
//!
//! Nothing here polls or runs in the background. The Storage page asks when it opens, and
//! insights read what it measured last.

pub mod actions;
pub mod elevate;
pub mod inventory;
#[cfg(all(test, windows))]
mod live;
pub mod measure;
pub mod memory;
#[cfg(test)]
mod tests;
pub mod wslconfig;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Channel};

use crate::{
    engine::{
        self, cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

const ELSEWHERE: &str = "WSL runs only on Windows.";
const NO_WSL: &str = "WSL isn't installed. Run wsl --install in PowerShell, then come back.";

/// Whose a disk or distro is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    /// WSL Containers' session.
    Wslc,
    /// Docker Engine in a WSL distro.
    Docker,
    /// Quayside's Kubernetes cluster, k3s in `quayside-k3s`.
    Kubernetes,
    /// A Podman machine.
    Podman,
    /// Docker Desktop's data disk.
    DockerDesktop,
    /// Any other distro: yours, or another program's.
    Distro,
}

impl Owner {
    /// An engine Quayside runs, whose disks it may change.
    pub fn managed(self) -> bool {
        matches!(self, Owner::Wslc | Owner::Docker | Owner::Kubernetes | Owner::Podman)
    }

    pub fn engine(self) -> Option<EngineKind> {
        match self {
            Owner::Wslc => Some(EngineKind::Wslc),
            Owner::Docker => Some(EngineKind::Docker),
            Owner::Podman => Some(EngineKind::Podman),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// WSL Containers' session disk.
    Session,
    /// A distro's own disk.
    System,
    /// A data disk of an engine's own (`engine::datadisk`), or Docker Desktop's.
    Data,
}

/// Whether an action can run, and why not.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Ability {
    pub available: bool,
    pub reason: Option<String>,
}

impl Ability {
    pub fn yes() -> Ability {
        Ability { available: true, reason: None }
    }

    pub fn no(reason: impl Into<String>) -> Ability {
        Ability { available: false, reason: Some(reason.into()) }
    }
}

/// A step that shrinks a disk Quayside doesn't change, for you to run.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ManualStep {
    pub title: String,
    pub detail: String,
    pub command: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    /// Stable across looks: `wslc:<session>`, `docker:system`, `docker:data`, `kubernetes:system`,
    /// `kubernetes:data`, `podman:<distro>`, `docker-desktop:<name>` or `distro:<name>`.
    pub id: String,
    pub owner: Owner,
    pub role: Role,
    /// Whose it is, as people say it: "Docker Engine", "Ubuntu".
    pub label: String,
    /// The distro or WSL Containers session it belongs to.
    pub distro: Option<String>,
    pub path: String,
    /// What the file takes on the drive.
    pub on_disk_bytes: u64,
    pub length_bytes: u64,
    pub sparse: bool,
    /// Its distro or session is running, so what's used inside was read just now.
    pub running: bool,
    pub used_bytes: Option<u64>,
    /// How large it can grow.
    pub limit_bytes: Option<u64>,
    /// When `used_bytes` was read, if it's from an earlier look.
    pub used_at_ms: Option<u64>,
    pub reclaimable_bytes: Option<u64>,
    /// Quayside may change it: one of its engines' disks.
    pub managed: bool,
    pub compact: Ability,
    pub make_sparse: Ability,
    /// For disks Quayside doesn't change: the commands that shrink one.
    pub manual: Vec<ManualStep>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VmKind {
    /// The VM every WSL distro shares.
    Wsl,
    /// A WSL Containers session's VM.
    Wslc,
}

/// A distro running in the WSL VM and the memory it uses.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DistroMemory {
    pub name: String,
    pub owner: Owner,
    /// From the distro's own cgroup; unknown where Quayside doesn't look inside.
    pub used_bytes: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vm {
    /// `wsl`, or `wslc:<session>`.
    pub id: String,
    pub kind: VmKind,
    pub label: String,
    /// Windows' name for its memory, `vmmemWSL`.
    pub process: Option<String>,
    pub running: bool,
    /// How much of this PC's memory it holds now.
    pub held_bytes: Option<u64>,
    pub inside: Option<measure::MemInside>,
    pub distros: Vec<DistroMemory>,
    /// Its memory limit, and whether a setting chose it (otherwise it's WSL's default).
    pub limit_bytes: Option<u64>,
    pub limit_set: bool,
    pub reclaim: Ability,
}

/// Everything the Storage page shows about WSL.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Breakdown {
    pub disks: Vec<Disk>,
    pub vms: Vec<Vm>,
    pub config: wslconfig::View,
    /// WSL distros running now, or at the last look inside when this one stayed outside.
    pub running: Vec<String>,
    /// This look went inside the running distros, so what's used inside is current.
    pub inside: bool,
    pub measured_ms: u64,
    /// How long the look took.
    pub took_ms: u64,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Names as a sentence lists them: "a", "a and b", "a, b and c".
pub fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn wsl_exe() -> Option<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"])
}

pub fn wslc_exe() -> Option<PathBuf> {
    cli::find_executable("wslc", &[r"C:\Program Files\WSL\wslc.exe"])
}

/// Only WSL Containers' own CLI session is the engine Quayside uses; another program's session
/// is read like a distro of yours.
fn cli_session(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("wslc-cli")
}

// ───────────── What was read last ─────────────

/// A disk's reading from inside: used, limit, and when.
type Reading = (u64, Option<u64>, u64);

/// Each disk's last reading from inside, kept for when its distro stops.
static USED: LazyLock<Mutex<HashMap<String, Reading>>> = LazyLock::new(Default::default);
static LAST: LazyLock<Mutex<Option<(Instant, Breakdown)>>> = LazyLock::new(Default::default);
/// The distros running at the last look inside, for the quick look from outside.
static RUNNING: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Default::default);

/// The last breakdown the Storage page took, when it's no older than `max_age`. Insights read
/// this rather than measuring again.
pub fn last(max_age: Duration) -> Option<Breakdown> {
    LAST.lock_safe().as_ref().filter(|(at, _)| at.elapsed() <= max_age).map(|(_, b)| b.clone())
}

/// A disk as a sentence names it: "Docker Engine's data disk", "WSL Containers' session disk".
pub fn disk_name(d: &Disk) -> String {
    let whose = possessive(&d.label);
    match d.role {
        Role::Data => format!("{whose} data disk"),
        Role::System if d.owner != Owner::Distro => format!("{whose} system disk"),
        Role::Session if !d.label.contains("session") => format!("{whose} session disk"),
        _ => format!("{whose} disk"),
    }
}

/// "Docker Engine's", "WSL Containers'".
pub fn possessive(name: &str) -> String {
    if name.ends_with('s') { format!("{name}'") } else { format!("{name}'s") }
}

/// What insights know of WSL for `engine`: the last look's disks of Quayside's engines whose use
/// inside is known, and the VM the engine runs in. Read within half an hour; nothing is measured.
pub fn facts(engine: EngineKind) -> Option<crate::insights::WslFacts> {
    let b = last(Duration::from_secs(30 * 60))?;
    let disks = b
        .disks
        .iter()
        .filter(|d| d.managed && d.compact.available)
        .filter_map(|d| {
            Some(crate::insights::WslDisk {
                id: d.id.clone(),
                name: disk_name(d),
                path: d.path.clone(),
                on_disk_bytes: d.on_disk_bytes,
                used_bytes: d.used_bytes?,
                reclaimable_bytes: d.reclaimable_bytes?,
            })
        })
        .collect();
    let vm = b.vms.iter().find(|v| match engine {
        EngineKind::Wslc => v.kind == VmKind::Wslc && v.id.strip_prefix("wslc:").is_some_and(cli_session),
        EngineKind::Docker | EngineKind::Podman => v.kind == VmKind::Wsl,
        // Windows containers run on Windows itself, in no WSL VM.
        EngineKind::Apple | EngineKind::WindowsContainers => false,
    });
    let vm = vm.and_then(|v| {
        Some(crate::insights::WslVm { id: v.id.clone(), label: v.label.clone(), held_bytes: v.held_bytes?, cache_bytes: v.inside.map(|i| i.cache_bytes) })
    });
    Some(crate::insights::WslFacts { disks, vm })
}

// ───────────── Looking ─────────────

/// What a look needs from the rest of Quayside.
#[derive(Debug, Clone)]
pub struct Look {
    pub wsl: Option<PathBuf>,
    pub wslc: Option<PathBuf>,
    pub known: inventory::Known,
    /// Where `.wslconfig` is.
    pub wslconfig: PathBuf,
    /// Only these distros are looked inside, when set (the live tests keep to their own).
    pub probe_only: Option<Vec<String>>,
    /// Only these disks are listed, when set.
    pub disks_only: Option<Vec<String>>,
}

impl Look {
    pub fn here(state: &AppState) -> Look {
        Look::with(state.backend_for(EngineKind::Docker).ok().as_ref())
    }

    /// A look given the active engine's backend, when it's Docker Engine.
    pub fn with(active: Option<&engine::Backend>) -> Look {
        let docker = active
            .filter(|b| b.kind == EngineKind::Docker)
            .and_then(|b| engine::wsl::distro_of(&b.prefix).map(str::to_string))
            .or_else(engine::docker::remembered_distro);
        Look {
            wsl: wsl_exe(),
            wslc: wslc_exe(),
            known: inventory::Known { docker },
            wslconfig: wslconfig::path().unwrap_or_else(|| PathBuf::from(wslconfig::FILE)),
            probe_only: None,
            disks_only: None,
        }
    }

    fn may_probe(&self, distro: &str) -> bool {
        inventory::may_look_inside(distro, &self.known) && self.probe_only.as_ref().is_none_or(|only| only.iter().any(|d| d.eq_ignore_ascii_case(distro)))
    }
}

/// WSL distros running now, from `wsl --list --running --quiet`.
pub async fn running(wsl: &Path) -> Vec<String> {
    let args: Vec<String> = ["--list", "--running", "--quiet"].iter().map(|s| s.to_string()).collect();
    match cli::capture(wsl, &args, Duration::from_secs(10)).await {
        Ok(out) if out.success => engine::location::running_names(&out.stdout),
        _ => Vec::new(),
    }
}

/// Measures every WSL disk and VM. From outside (`inside` false) it reads WSL's registry entries,
/// each file's size and what each VM holds, starting no process, so it takes a fraction of a
/// second; which distros run and what's used inside come from the last look. With `inside`, it asks
/// WSL which distros run and looks inside each, and each WSL Containers session, side by side,
/// each giving up after `measure::PROBE_TIMEOUT`.
pub async fn breakdown(look: &Look, inside: bool) -> EngineResult<Breakdown> {
    if !cfg!(windows) {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(NO_WSL.into()))?;
    let started = Instant::now();
    let wslc_base = engine::location::wslc_base();
    let listed = async {
        if !inside {
            return RUNNING.lock_safe().clone();
        }
        let now = running(&wsl).await;
        *RUNNING.lock_safe() = now.clone();
        now
    };
    let (registered, running_now, processes) =
        tokio::join!(async { tokio::task::spawn_blocking(inventory::registered).await.unwrap_or_default() }, listed, async {
            tokio::task::spawn_blocking(memory::vm_processes).await.unwrap_or_default()
        },);
    let sessions = inventory::sessions(&wslc_base);
    let mut found = inventory::disks(&registered, &sessions, &look.known, &|p: &Path| p.is_file());
    if let Some(only) = &look.disks_only {
        found.retain(|f| only.contains(&f.id));
    }
    let up = |name: &str| running_now.iter().any(|r| r.eq_ignore_ascii_case(name));
    let live_sessions: Vec<String> = memory::session_vms(&processes).into_iter().map(|(s, _)| s).collect();

    // One look inside each running distro this page may read, and each running session.
    let mut targets: Vec<measure::Target> = running_now.iter().filter(|d| look.may_probe(d)).map(|d| measure::Target::Distro(d.clone())).collect();
    targets.extend(sessions.iter().filter(|s| live_sessions.iter().any(|l| l.eq_ignore_ascii_case(&s.name))).map(|s| measure::Target::Session(s.name.clone())));
    if !inside {
        targets.clear();
    }
    let probes = measure::probe_all(&wsl, look.wslc.as_deref(), &targets).await;
    let probe_of = |target: &measure::Target| probes.iter().find(|(t, _)| t == target).and_then(|(_, p)| p.as_ref());

    let paths: Vec<PathBuf> = found.iter().map(|f| f.path.clone()).collect();
    let sizes =
        tokio::task::spawn_blocking(move || paths.iter().map(|p| measure::file_size(p).unwrap_or_default()).collect::<Vec<_>>()).await.unwrap_or_default();
    let now = now_ms();
    let mut disks = Vec::new();
    for (f, size) in found.iter().zip(sizes.into_iter().chain(std::iter::repeat(measure::FileSize::default()))) {
        let distro = f.distro.clone().unwrap_or_default();
        let (target, mount) = match f.role {
            Role::Session => (measure::Target::Session(distro.clone()), "/var/lib/docker"),
            Role::Data => (measure::Target::Distro(distro.clone()), "/mnt/quayside-data"),
            Role::System => (measure::Target::Distro(distro.clone()), "/"),
        };
        let running = match f.role {
            Role::Session => live_sessions.iter().any(|l| l.eq_ignore_ascii_case(&distro)),
            _ => up(&distro),
        };
        let reading = probe_of(&target).and_then(|p| p.at(mount)).map(|df| (df.used, Some(df.size)));
        let (used, limit, used_at) = match reading {
            Some((used, limit)) => {
                USED.lock_safe().insert(f.id.clone(), (used, limit, now));
                (Some(used), limit, None)
            }
            None => match USED.lock_safe().get(&f.id) {
                Some(&(used, limit, at)) => (Some(used), limit, Some(at)),
                None => (None, None, None),
            },
        };
        let managed = f.owner.managed() && (f.owner != Owner::Wslc || cli_session(&distro));
        disks.push(Disk {
            id: f.id.clone(),
            owner: f.owner,
            role: f.role,
            label: if f.owner == Owner::Wslc && !managed { format!("WSL Containers session {distro}") } else { f.label.clone() },
            distro: f.distro.clone(),
            path: f.path.display().to_string(),
            on_disk_bytes: size.on_disk,
            length_bytes: size.length,
            sparse: size.sparse,
            running,
            used_bytes: used,
            limit_bytes: limit,
            used_at_ms: used_at,
            reclaimable_bytes: measure::reclaimable(size.on_disk, used),
            managed,
            compact: compact_ability(f, managed),
            make_sparse: sparse_ability(f, managed, size.sparse),
            manual: if managed { Vec::new() } else { manual_steps(f, size.sparse) },
        });
    }

    let config = wslconfig::view(&look.wslconfig);
    let vms = vms(&running_now, &processes, &probes, &sessions, &look.known, &config, look);
    let breakdown = Breakdown { disks, vms, config, running: running_now, inside, measured_ms: now, took_ms: started.elapsed().as_millis() as u64 };
    if inside && look.probe_only.is_none() && look.disks_only.is_none() {
        *LAST.lock_safe() = Some((Instant::now(), breakdown.clone()));
    }
    Ok(breakdown)
}

fn compact_ability(f: &inventory::Found, managed: bool) -> Ability {
    if !managed {
        return Ability::no(match f.owner {
            Owner::DockerDesktop => "Docker Desktop keeps this disk, so Quayside doesn't change it. The steps below shrink it.",
            _ => "It's not one of Quayside's engines, so Quayside doesn't change it. The steps below shrink it.",
        });
    }
    if !elevate::hyper_v_module() && cli::find_executable("diskpart", &[r"C:\Windows\System32\diskpart.exe"]).is_none() {
        return Ability::no("Compacting needs Optimize-VHD or diskpart, and this PC has neither.");
    }
    Ability::yes()
}

fn sparse_ability(f: &inventory::Found, managed: bool, sparse: bool) -> Ability {
    match (managed, f.role) {
        (false, _) => Ability::no("It's not one of Quayside's engines, so Quayside doesn't change it."),
        (true, Role::System) if sparse => Ability::no("It's sparse already, so it gives space back on its own."),
        (true, Role::System) => Ability::yes(),
        (true, Role::Data) => Ability::no("Only a distro's own disk can be made sparse. Compact Now shrinks a data disk."),
        (true, Role::Session) => Ability::no("WSL Containers looks after its own disk. Compact Now shrinks it."),
    }
}

/// What you'd run to shrink a disk Quayside leaves alone.
fn manual_steps(f: &inventory::Found, sparse: bool) -> Vec<ManualStep> {
    let path = f.path.display().to_string();
    let quoted = elevate::ps_quote(&path);
    let mut out = Vec::new();
    if f.owner == Owner::DockerDesktop {
        out.push(ManualStep {
            title: "Quit Docker Desktop".into(),
            detail: "From its icon in the notification area, so it lets go of its disk.".into(),
            command: None,
        });
    }
    out.push(ManualStep {
        title: "Shut WSL down".into(),
        detail: "Every WSL distro stops, so WSL lets go of the disk.".into(),
        command: Some("wsl --shutdown".into()),
    });
    if f.owner == Owner::Distro
        && f.role == Role::System
        && !sparse
        && let Some(name) = &f.distro
    {
        out.push(ManualStep {
            title: "Make it sparse".into(),
            detail: "It then gives space back on its own as files are deleted. WSL calls this experimental.".into(),
            command: Some(format!("wsl --manage {name} --set-sparse true")),
        });
    }
    out.push(ManualStep {
        title: "Compact it, as administrator".into(),
        detail: "In PowerShell run as administrator. Optimize-VHD comes with Hyper-V's PowerShell module.".into(),
        command: Some(format!("Optimize-VHD -Path {quoted} -Mode Full")),
    });
    out.push(ManualStep {
        title: "Or compact it with diskpart".into(),
        detail: "Without Hyper-V's module: in a terminal run as administrator, start diskpart, then type these.".into(),
        command: Some(format!("select vdisk file=\"{path}\"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\nexit")),
    });
    out
}

/// The WSL VM and each running WSL Containers session's, with what they hold.
fn vms(
    running_now: &[String],
    processes: &[memory::VmProcess],
    probes: &[(measure::Target, Option<measure::Probe>)],
    sessions: &[inventory::Session],
    known: &inventory::Known,
    config: &wslconfig::View,
    look: &Look,
) -> Vec<Vm> {
    let mut out = Vec::new();
    let wsl_process = memory::wsl_vm(processes);
    let probe = |t: &measure::Target| probes.iter().find(|(x, _)| x == t).and_then(|(_, p)| p.as_ref());
    if wsl_process.is_some() || !running_now.is_empty() {
        let distros: Vec<DistroMemory> = running_now
            .iter()
            .map(|d| DistroMemory {
                name: d.clone(),
                owner: inventory::owner_of(d, known),
                used_bytes: probe(&measure::Target::Distro(d.clone())).and_then(|p| p.cgroup_bytes),
            })
            .collect();
        let inside = running_now.iter().find_map(|d| probe(&measure::Target::Distro(d.clone())).and_then(|p| p.memory));
        let ours = distros.iter().filter(|d| matches!(d.owner, Owner::Docker | Owner::Kubernetes | Owner::Podman)).map(|d| d.name.clone()).collect::<Vec<_>>();
        let reclaim = if ours.is_empty() {
            Ability::no("Quayside gives memory back from inside its own distros, and none is running. Give memory back below lets WSL do it on its own.")
        } else if look.probe_only.is_some() && !ours.iter().any(|d| look.may_probe(d)) {
            Ability::no("Not in this look.")
        } else {
            Ability::yes()
        };
        out.push(Vm {
            id: "wsl".into(),
            kind: VmKind::Wsl,
            label: "WSL".into(),
            process: wsl_process.map(|p| p.name.clone()),
            running: !running_now.is_empty(),
            held_bytes: wsl_process.map(|p| p.working_set),
            inside,
            distros,
            limit_bytes: config.memory_bytes.or(config.host_memory_bytes.map(|h| h / 2)),
            limit_set: config.memory_bytes.is_some(),
            reclaim,
        });
    }
    let wslc_limit = crate::engine::resources::wslc_settings_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| crate::engine::resources::read_wslc_settings(&t).memory_bytes);
    for (session, process) in memory::session_vms(processes) {
        if !sessions.iter().any(|s| s.name.eq_ignore_ascii_case(&session)) && !cli_session(&session) {
            continue;
        }
        let managed = cli_session(&session);
        out.push(Vm {
            id: format!("wslc:{session}"),
            kind: VmKind::Wslc,
            label: if managed { "WSL Containers".into() } else { format!("WSL Containers session {session}") },
            process: Some(process.name.clone()),
            running: true,
            held_bytes: Some(process.working_set),
            inside: probe(&measure::Target::Session(session.clone())).and_then(|p| p.memory),
            distros: Vec::new(),
            // WSL Containers takes half this PC's memory unless its settings say otherwise, as WSL does.
            limit_bytes: if managed { wslc_limit.or(config.host_memory_bytes.map(|h| h / 2)) } else { None },
            limit_set: managed && wslc_limit.is_some(),
            reclaim: if managed { Ability::yes() } else { Ability::no("It's another program's session, so Quayside leaves it alone.") },
        });
    }
    out
}

// ───────────── Commands ─────────────

/// The breakdown as the MCP tool and `quayside storage --json` give it: sizes in bytes, with what
/// Quayside can do about each.
pub fn summary(b: &Breakdown) -> serde_json::Value {
    use serde_json::json;
    json!({
        "disks": b.disks.iter().map(|d| json!({
            "id": d.id,
            "name": disk_name(d),
            "path": d.path,
            "on_drive_bytes": d.on_disk_bytes,
            "used_inside_bytes": d.used_bytes,
            "reclaimable_bytes": d.reclaimable_bytes,
            "sparse": d.sparse,
            "running": d.running,
            "quayside_can_compact": d.compact.available,
        })).collect::<Vec<_>>(),
        "vms": b.vms.iter().map(|v| json!({
            "name": v.label,
            "held_bytes": v.held_bytes,
            "cache_bytes": v.inside.map(|i| i.cache_bytes),
            "limit_bytes": v.limit_bytes,
            "distros": v.distros.iter().map(|d| json!({ "name": d.name, "used_bytes": d.used_bytes })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "wslconfig": { "path": b.config.path, "memory": b.config.memory_text, "auto_memory_reclaim": b.config.reclaim.as_str(), "auto_memory_reclaim_set": b.config.reclaim_set },
        "note": "Compact Now and Reclaim Now are on Quayside's Storage page. Compacting asks the user for administrator approval.",
    })
}
/// Every WSL disk and VM, measured now: from outside only, which is quick, or with a look inside
/// each running distro. Only ever asked by the Storage page.
#[crate::telemetry::command]
pub async fn wsl_breakdown(state: State<'_, AppState>, inside: Option<bool>) -> EngineResult<Breakdown> {
    let look = Look::here(&state);
    let inside = inside.unwrap_or(true);
    crate::telemetry::work("wsl.breakdown", if inside { "WSL, inside" } else { "WSL" }, breakdown(&look, inside)).await
}

/// `.wslconfig`'s memory settings, read from the file alone.
#[crate::telemetry::command]
pub async fn wsl_config() -> EngineResult<wslconfig::View> {
    let path = wslconfig::path().ok_or_else(|| EngineError::Unsupported(ELSEWHERE.into()))?;
    tokio::task::spawn_blocking(move || wslconfig::view(&path)).await.map_err(|e| EngineError::Io(e.to_string()))
}

/// What saving a change to `.wslconfig` would do, as a diff.
#[crate::telemetry::command]
pub async fn wsl_config_preview(change: wslconfig::Change) -> EngineResult<wslconfig::Preview> {
    if !cfg!(windows) {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    let path = wslconfig::path().ok_or_else(|| EngineError::Unsupported(ELSEWHERE.into()))?;
    wslconfig::preview(&path, &change)
}

/// Saves a change to `.wslconfig`, as its preview showed it. Only ever run from an explicit action.
#[crate::telemetry::command]
pub async fn wsl_config_save(change: wslconfig::Change, fingerprint: String) -> EngineResult<wslconfig::View> {
    if !cfg!(windows) {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    let path = wslconfig::path().ok_or_else(|| EngineError::Unsupported(ELSEWHERE.into()))?;
    let result = wslconfig::save(&path, &change, &fingerprint);
    crate::telemetry::outcome("wsl.config", "Save .wslconfig", &[], &result);
    result
}

/// What's running now, as plans need it.
async fn situation(wsl: &Path, look: &Look) -> actions::Situation {
    let processes = tokio::task::spawn_blocking(memory::vm_processes).await.unwrap_or_default();
    actions::Situation {
        running: running(wsl).await,
        sessions: memory::session_vms(&processes).into_iter().map(|(s, _)| s).collect(),
        docker: look.known.docker.clone(),
        tool: if elevate::hyper_v_module() { "Optimize-VHD".into() } else { "diskpart".into() },
    }
}

/// The disk as last measured, or measured now.
async fn disk(look: &Look, id: &str) -> EngineResult<Disk> {
    let found = last(Duration::from_secs(120)).and_then(|b| b.disks.into_iter().find(|d| d.id == id));
    let found = match found {
        Some(d) => Some(d),
        None => breakdown(look, true).await?.disks.into_iter().find(|d| d.id == id),
    };
    found.ok_or_else(|| EngineError::InvalidInput("That disk isn't there anymore. Refresh the page.".into()))
}

/// What Compact Now or Make Sparse would do to a disk, before it does anything.
#[crate::telemetry::command]
pub async fn wsl_plan(state: State<'_, AppState>, disk: String, action: actions::Action) -> EngineResult<actions::Plan> {
    let look = Look::here(&state);
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(if cfg!(windows) { NO_WSL } else { ELSEWHERE }.into()))?;
    let found = self::disk(&look, &disk).await?;
    actions::plan(&found, action, &situation(&wsl, &look).await)
}

/// The sizes before and after.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub notes: Vec<String>,
}

async fn run_plan(state: &AppState, disk_id: &str, action: actions::Action, job_id: &str, on_output: Channel<String>) -> EngineResult<Done> {
    let look = Look::here(state);
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(if cfg!(windows) { NO_WSL } else { ELSEWHERE }.into()))?;
    let found = self::disk(&look, disk_id).await?;
    // The plan is made again from what's running now, never taken from the window.
    let steps = actions::steps(&found, action, &situation(&wsl, &look).await)?;
    let token = state.start_job(job_id)?;
    let out = Arc::new(on_output);
    let log: Arc<dyn Fn(String) + Send + Sync> = {
        let out = out.clone();
        Arc::new(move |line: String| drop(out.send(line)))
    };
    let markers = state.data_dir().join("wsl-compact").join(job_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect::<String>());
    let path = PathBuf::from(&found.path);
    let before = measure::file_size(&path).map(|s| s.on_disk).unwrap_or(found.on_disk_bytes);
    let host = Arc::new(actions::Real::new(wsl, state.data_dir(), markers.clone(), token.clone(), log.clone()));
    let result = actions::execute(host, &steps, log.as_ref(), &token).await;
    state.finish_job(job_id);
    let _ = std::fs::remove_dir_all(&markers);
    crate::telemetry::outcome("wsl.disk", format_args!("{action:?} {}", found.label), &[("disk", found.id.clone())], &result);
    let notes = result?;
    let after = measure::file_size(&path).map(|s| s.on_disk).unwrap_or(before);
    USED.lock_safe().remove(disk_id);
    *LAST.lock_safe() = None;
    RUNNING.lock_safe().clear();
    Ok(Done { before_bytes: before, after_bytes: after, notes })
}

/// Compacts one of Quayside's engines' disks. Windows asks for administrator approval first; only
/// ever run from an explicit, confirmed action.
#[crate::telemetry::command]
pub async fn wsl_compact(state: State<'_, AppState>, disk: String, job_id: String, on_output: Channel<String>) -> EngineResult<Done> {
    run_plan(&state, &disk, actions::Action::Compact, &job_id, on_output).await
}

/// Makes a distro's own disk sparse. Only ever run from an explicit, confirmed action.
#[crate::telemetry::command]
pub async fn wsl_sparse(state: State<'_, AppState>, disk: String, job_id: String, on_output: Channel<String>) -> EngineResult<Done> {
    run_plan(&state, &disk, actions::Action::Sparse, &job_id, on_output).await
}

/// What restarting WSL stops and what Quayside starts again.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RestartPlan {
    pub stops: Vec<actions::Stopping>,
    pub items: Vec<actions::Item>,
}

#[crate::telemetry::command]
pub async fn wsl_restart_plan(state: State<'_, AppState>) -> EngineResult<RestartPlan> {
    let look = Look::here(&state);
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(if cfg!(windows) { NO_WSL } else { ELSEWHERE }.into()))?;
    let at = situation(&wsl, &look).await;
    let steps = actions::restart_steps(&at);
    Ok(restart_plan(&steps))
}

pub fn restart_plan(steps: &[actions::Step]) -> RestartPlan {
    let restarted = |name: &str| {
        steps.iter().any(|s| match s {
            actions::Step::StartDocker(d) | actions::Step::StartMachine(d) => d.eq_ignore_ascii_case(name),
            actions::Step::StartCluster => name.eq_ignore_ascii_case(crate::kube::cluster::DISTRO),
            _ => false,
        })
    };
    let stops = steps
        .iter()
        .find_map(|s| match s {
            actions::Step::Shutdown(names) => Some(names.iter().map(|n| actions::Stopping { name: n.clone(), restarts: restarted(n) }).collect()),
            _ => None,
        })
        .unwrap_or_default();
    let items = steps
        .iter()
        .map(|s| {
            let command = s.command().map(|(p, args)| match s {
                actions::Step::StartDocker(d) => format!("wsl -d {d} -u root -- systemctl start docker"),
                _ => actions::shown(p, &args),
            });
            let (kind, detail) = if s.is_start() {
                (actions::ItemKind::Start, "Quayside starts it again.")
            } else {
                (actions::ItemKind::Shutdown, "WSL reads .wslconfig again when it starts.")
            };
            actions::Item { kind, title: s.doing().trim_end_matches('…').to_string(), command, detail: detail.into() }
        })
        .collect();
    RestartPlan { stops, items }
}

/// Restarts WSL so it reads `.wslconfig`. Only ever run from an explicit, confirmed action.
#[crate::telemetry::command]
pub async fn wsl_restart(state: State<'_, AppState>, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    let look = Look::here(&state);
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(if cfg!(windows) { NO_WSL } else { ELSEWHERE }.into()))?;
    let steps = actions::restart_steps(&situation(&wsl, &look).await);
    let token = state.start_job(&job_id)?;
    let out = Arc::new(on_output);
    let log: Arc<dyn Fn(String) + Send + Sync> = {
        let out = out.clone();
        Arc::new(move |line: String| drop(out.send(line)))
    };
    let host = Arc::new(actions::Real::new(wsl, state.data_dir(), state.data_dir().join("wsl-compact").join("restart"), token.clone(), log.clone()));
    let result = actions::execute(host, &steps, log.as_ref(), &token).await;
    state.finish_job(&job_id);
    *LAST.lock_safe() = None;
    RUNNING.lock_safe().clear();
    result.map(drop)
}

/// The memory a VM held before and after.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reclaimed {
    pub before_bytes: Option<u64>,
    pub after_bytes: Option<u64>,
}

/// The working set of a VM's memory process now.
fn held(vm: &str) -> Option<u64> {
    let processes = memory::vm_processes();
    if vm == "wsl" {
        memory::wsl_vm(&processes).map(|p| p.working_set)
    } else {
        let session = vm.strip_prefix("wslc:")?;
        memory::session_vms(&processes).into_iter().find(|(s, _)| s.eq_ignore_ascii_case(session)).map(|(_, p)| p.working_set)
    }
}

/// The command that drops a VM's caches: as root in one of Quayside's running distros for WSL's
/// VM, or in the session for WSL Containers'.
pub fn reclaim_command(vm: &str, running: &[String], known: &inventory::Known) -> EngineResult<(actions::Program, Vec<String>)> {
    let script = memory::DROP_CACHES.to_string();
    if let Some(session) = vm.strip_prefix("wslc:") {
        if !cli_session(session) {
            return Err(EngineError::Unsupported("It's another program's session, so Quayside leaves it alone.".into()));
        }
        return Ok((actions::Program::Wslc, ["--session", session, "system", "session", "run", "sh", "-c", &script].iter().map(|s| s.to_string()).collect()));
    }
    let ours = running.iter().find(|d| matches!(inventory::owner_of(d, known), Owner::Docker | Owner::Kubernetes | Owner::Podman));
    let distro = ours.ok_or_else(|| EngineError::Unsupported("Quayside gives memory back from inside its own distros, and none is running.".into()))?;
    Ok((actions::Program::Wsl, ["-d", distro, "-u", "root", "--exec", "sh", "-c", &script].iter().map(|s| s.to_string()).collect()))
}

/// Drops a VM's page cache so WSL gives that memory back to Windows, then reads what the VM holds
/// once it settles.
#[crate::telemetry::command]
pub async fn wsl_reclaim(state: State<'_, AppState>, vm: String) -> EngineResult<Reclaimed> {
    if vm != "wsl" && !vm.starts_with("wslc:") {
        return Err(EngineError::InvalidInput("That isn't one of WSL's VMs.".into()));
    }
    let look = Look::here(&state);
    let wsl = look.wsl.clone().ok_or_else(|| EngineError::Unsupported(if cfg!(windows) { NO_WSL } else { ELSEWHERE }.into()))?;
    let (program, args) = reclaim_command(&vm, &running(&wsl).await, &look.known)?;
    let exe = match program {
        actions::Program::Wslc => look.wslc.clone().ok_or_else(|| EngineError::Unsupported("WSL Containers isn't installed.".into()))?,
        _ => wsl,
    };
    let before = {
        let vm = vm.clone();
        tokio::task::spawn_blocking(move || held(&vm)).await.ok().flatten()
    };
    cli::run(&exe, &args, Duration::from_secs(60)).await?;
    // WSL hands freed memory back over a few seconds; the lowest reading is what it settled at.
    let mut after = None::<u64>;
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let vm = vm.clone();
        if let Some(now) = tokio::task::spawn_blocking(move || held(&vm)).await.ok().flatten() {
            after = Some(after.map_or(now, |a| a.min(now)));
        }
    }
    *LAST.lock_safe() = None;
    Ok(Reclaimed { before_bytes: before, after_bytes: after })
}
