//! What the OS says, read without an administrator: the CPU time of the engines' processes and of
//! the whole computer, where the power comes from, and the energy counters it lets anyone read.
//!
//! Each OS has its own file. What's here is shared: the shapes a look returns, and the pure rules
//! that say which processes work for which engine, so tests pin them on every OS.

use serde::Serialize;

use crate::engine::model::EngineKind;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// CPU seconds since boot, summed over every CPU.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostTimes {
    pub busy_s: f64,
    pub total_s: f64,
}

/// One of an engine's processes.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// When it started, in the OS's own units, so a reused pid isn't taken for the same process.
    pub started: u64,
    pub name: String,
    /// The engines it works for: WSL's VM works for every engine in a distro.
    pub engines: Vec<EngineKind>,
    /// It also does work that isn't any engine's, as WSL's VM runs your other distros.
    pub shared: bool,
    /// CPU seconds since it started.
    pub cpu_s: f64,
    /// Joules since it started, where the OS counts them (macOS).
    pub energy_j: Option<f64>,
}

/// An energy counter in joules that wraps at `range`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counter {
    pub joules: f64,
    pub range: f64,
}

/// Where the power comes from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Power {
    /// Plugged in, or a computer without a battery.
    #[default]
    Mains,
    Battery {
        /// What the computer draws from it now, when the battery says.
        draw_w: Option<f64>,
        percent: Option<u8>,
        /// What it holds when full, in watt-hours.
        capacity_wh: Option<f64>,
    },
    /// The OS didn't say.
    Unknown,
}

impl Power {
    pub fn on_battery(&self) -> bool {
        matches!(self, Power::Battery { .. })
    }

    pub fn draw_w(&self) -> Option<f64> {
        match self {
            Power::Battery { draw_w, .. } => *draw_w,
            _ => None,
        }
    }
}

/// The power source, and whether this computer has a battery at all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PowerState {
    pub power: Power,
    pub battery: bool,
}

/// What the processor's energy counter (RAPL) gave, on Linux.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Package {
    /// This OS has none to read.
    #[default]
    None,
    /// One counter per processor package.
    Read(Vec<Counter>),
    /// It's there, but this user can't read it.
    Locked,
}

/// One look at everything.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub host: Option<HostTimes>,
    pub procs: Vec<Proc>,
    pub package: Package,
    pub power: PowerState,
    /// The OS counts each process's energy (macOS 12 and later).
    pub process_energy: bool,
}

/// Every counter, read now. Takes a few milliseconds: run it off the async workers.
pub fn look() -> Look {
    #[cfg(windows)]
    let look = Look { host: windows::host(), procs: windows::processes(), package: Package::None, power: windows::power(), process_energy: false };
    #[cfg(target_os = "macos")]
    let look = {
        let (procs, process_energy) = macos::processes();
        Look { host: macos::host(), procs, package: Package::None, power: macos::power(), process_energy }
    };
    #[cfg(target_os = "linux")]
    let look = Look { host: linux::host(), procs: linux::processes(), package: linux::package(), power: linux::power(), process_energy: false };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let look = Look::default();
    look
}

/// Only where the power comes from: one system call or a few small files.
pub fn power() -> PowerState {
    #[cfg(windows)]
    return windows::power();
    #[cfg(target_os = "macos")]
    return macos::power();
    #[cfg(target_os = "linux")]
    return linux::power();
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    PowerState { power: Power::Unknown, battery: false }
}

/// Logical CPUs on this computer.
pub fn cpus() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX))
}

// ───────────── Which processes are whose ─────────────

/// The engines a process works for on Windows, by its image name: WSL Containers' session VMs
/// (`vmmemwslc-cli-<user>`) and its session host; WSL's VM (`vmmemWSL`, or `vmmem` from older WSL),
/// where Docker Engine and Podman's machine run in distros; their helpers on Windows, Docker
/// Desktop's included; and Windows containers' daemon and each container's execution agent.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_engines(image: &str) -> &'static [EngineKind] {
    let name = stem(image);
    match name.as_str() {
        "vmmemwsl" | "vmmem" => &[EngineKind::Docker, EngineKind::Podman],
        "wslcsession" => &[EngineKind::Wslc],
        "com.docker.backend" | "com.docker.build" => &[EngineKind::Docker],
        "gvproxy" | "win-sshproxy" => &[EngineKind::Podman],
        // A daemon on Windows itself runs Windows containers only, whoever installed it.
        "dockerd" | "containerd-shim-runhcs-v1" | CEXECSVC => &[EngineKind::WindowsContainers],
        _ if name.starts_with("vmmemwslc") => &[EngineKind::Wslc],
        _ => &[],
    }
}

/// An image name in lower case, without `.exe`.
#[cfg_attr(not(windows), allow(dead_code))]
fn stem(image: &str) -> String {
    let lower = image.to_ascii_lowercase();
    match lower.strip_suffix(".exe") {
        Some(name) => name.to_string(),
        None => lower,
    }
}

/// The agent each Windows container runs its processes under.
const CEXECSVC: &str = "cexecsvc";

/// A process as Windows lists it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct WindowsProc {
    pub pid: u32,
    /// The process that started it, which may have exited since and left its pid to another.
    pub ppid: u32,
    pub name: String,
    /// When it started, in 100-nanosecond ticks.
    pub started: u64,
    pub cpu_s: f64,
}

/// The engines' processes on Windows: the ones `windows_engines` names, and every process under a
/// Windows container's execution agent, which is what a process-isolated container runs. A
/// container's processes sit on this computer with ordinary names (`cmd.exe`, `w3wp.exe`), so only
/// where they hang tells them apart. A child can't start before its parent, which tells a pid
/// Windows handed on from one that's still the parent.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_procs(all: &[WindowsProc]) -> Vec<Proc> {
    use std::collections::HashMap;
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, p) in all.iter().enumerate() {
        if p.ppid != p.pid {
            children.entry(p.ppid).or_default().push(i);
        }
    }
    let mut engines: Vec<&'static [EngineKind]> = all.iter().map(|p| windows_engines(&p.name)).collect();
    for (i, _) in all.iter().enumerate().filter(|(_, p)| stem(&p.name) == CEXECSVC) {
        let mut stack = vec![i];
        while let Some(parent) = stack.pop() {
            for &child in children.get(&all[parent].pid).into_iter().flatten() {
                if all[child].started >= all[parent].started && engines[child].is_empty() {
                    engines[child] = &[EngineKind::WindowsContainers];
                    stack.push(child);
                }
            }
        }
    }
    all.iter()
        .zip(engines)
        .filter(|(_, engines)| !engines.is_empty())
        .map(|(p, engines)| Proc {
            pid: p.pid,
            started: p.started,
            name: p.name.clone(),
            engines: engines.to_vec(),
            shared: false,
            cpu_s: p.cpu_s,
            energy_j: None,
        })
        .collect()
}

/// Settles which of Windows' VM processes are WSL's: `vmmemWSL` when it's there, and otherwise a
/// lone `vmmem` (older WSL). Several plain `vmmem`s are other Hyper-V VMs, which aren't any engine's.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn settle_windows(mut procs: Vec<Proc>) -> Vec<Proc> {
    let plain = |p: &Proc| p.name.eq_ignore_ascii_case("vmmem");
    let wsl = procs.iter().any(|p| p.name.eq_ignore_ascii_case("vmmemWSL"));
    let plains = procs.iter().filter(|p| plain(p)).count();
    if wsl || plains > 1 {
        procs.retain(|p| !plain(p));
    }
    for p in &mut procs {
        p.shared = p.name.eq_ignore_ascii_case("vmmemWSL") || plain(p);
    }
    procs
}

/// Whose a process is on a Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum MacOwner {
    Engine(EngineKind),
    /// A VM process any engine may run: Virtualization's XPC service, or QEMU.
    AnyVm,
}

/// The engine a process works for on a Mac, by its executable's name: Docker Desktop's, OrbStack's
/// and Lima's (Colima, Rancher Desktop) VMs for Docker Engine; vfkit, krunkit and gvproxy for
/// Podman's machine; and `container`'s services for Apple's containers.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn mac_owner(name: &str) -> Option<MacOwner> {
    match name {
        "com.docker.virtualization" | "com.docker.backend" | "com.docker.build" | "com.docker.hyperkit" | "com.docker.krun" | "limactl" | "OrbStack Helper" => {
            Some(MacOwner::Engine(EngineKind::Docker))
        }
        "vfkit" | "krunkit" | "gvproxy" => Some(MacOwner::Engine(EngineKind::Podman)),
        "com.apple.Virtualization.VirtualMachine" => Some(MacOwner::AnyVm),
        _ if name.starts_with("qemu-system-") => Some(MacOwner::AnyVm),
        _ if name.starts_with("container-") => Some(MacOwner::Engine(EngineKind::Apple)),
        _ => None,
    }
}

/// Gives each VM process any engine may run to the engines whose own processes are running, and
/// drops it when none is. With more than one, it's counted for each and marked shared.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn settle_mac(found: Vec<(MacOwner, Proc)>) -> Vec<Proc> {
    let mut present: Vec<EngineKind> = found
        .iter()
        .filter_map(|(owner, _)| match owner {
            MacOwner::Engine(e) => Some(*e),
            MacOwner::AnyVm => None,
        })
        .collect();
    present.sort_by_key(|e| *e as u8);
    present.dedup();
    found
        .into_iter()
        .filter_map(|(owner, mut p)| {
            match owner {
                MacOwner::Engine(e) => p.engines = vec![e],
                MacOwner::AnyVm if present.is_empty() => return None,
                MacOwner::AnyVm => {
                    p.engines = present.clone();
                    p.shared = present.len() > 1;
                }
            }
            Some(p)
        })
        .collect()
}

/// A process as Linux lists it in `/proc`.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct LinuxProc {
    pub pid: u32,
    pub ppid: u32,
    /// `comm`: at most 15 characters, so `containerd-shim-runc-v2` reads `containerd-shim`.
    pub comm: String,
    pub cpu_s: f64,
    pub started: u64,
}

/// The engines' processes on Linux, where engines run on the computer itself: Docker Engine's
/// daemons and every container process under its shims, and Podman's helpers and every container
/// process under conmon.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn linux_engines(all: &[LinuxProc]) -> Vec<Proc> {
    use std::collections::HashMap;
    const DOCKER: &[&str] = &["dockerd", "containerd", "containerd-shim", "docker-proxy"];
    const PODMAN: &[&str] = &["conmon", "podman", "netavark", "aardvark-dns", "pasta", "pasta.avx2", "slirp4netns", "rootlessport", "rootlessport-ch"];
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, p) in all.iter().enumerate() {
        children.entry(p.ppid).or_default().push(i);
    }
    let mut owner: HashMap<usize, EngineKind> = HashMap::new();
    for (i, p) in all.iter().enumerate() {
        let engine = if DOCKER.contains(&p.comm.as_str()) {
            EngineKind::Docker
        } else if PODMAN.contains(&p.comm.as_str()) {
            EngineKind::Podman
        } else {
            continue;
        };
        owner.insert(i, engine);
        // A shim's or conmon's children are the containers' own processes.
        if p.comm == "containerd-shim" || p.comm == "conmon" {
            let mut stack = children.get(&p.pid).cloned().unwrap_or_default();
            while let Some(child) = stack.pop() {
                if let std::collections::hash_map::Entry::Vacant(slot) = owner.entry(child) {
                    slot.insert(engine);
                    stack.extend(children.get(&all[child].pid).into_iter().flatten().copied());
                }
            }
        }
    }
    let mut found: Vec<(usize, EngineKind)> = owner.into_iter().collect();
    found.sort_unstable_by_key(|(i, _)| *i);
    found
        .into_iter()
        .map(|(i, engine)| {
            let p = &all[i];
            Proc { pid: p.pid, started: p.started, name: p.comm.clone(), engines: vec![engine], shared: false, cpu_s: p.cpu_s, energy_j: None }
        })
        .collect()
}

/// What the battery said, in the shape every OS can give.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BatteryReading {
    /// Whether the computer has a battery; None when the OS didn't say.
    pub present: Option<bool>,
    /// Whether it runs on mains power now; None when the OS didn't say.
    pub mains: Option<bool>,
    pub percent: Option<u8>,
    /// Watts going out of the battery.
    pub draw_w: Option<f64>,
    pub capacity_wh: Option<f64>,
}

/// The power state a battery reading makes.
pub fn power_state(r: BatteryReading) -> PowerState {
    // Nothing runs off mains without a battery.
    let battery = r.present.unwrap_or(r.mains == Some(false));
    let power = match r.mains {
        _ if r.present == Some(false) => Power::Mains,
        Some(true) => Power::Mains,
        Some(false) => Power::Battery {
            draw_w: r.draw_w.filter(|w| w.is_finite() && *w > 0.0),
            percent: r.percent.filter(|p| *p <= 100),
            capacity_wh: r.capacity_wh.filter(|c| c.is_finite() && *c > 0.0),
        },
        None => Power::Unknown,
    };
    PowerState { power, battery }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str) -> Proc {
        Proc { pid: 1, started: 1, name: name.into(), engines: Vec::new(), shared: false, cpu_s: 1.0, energy_j: None }
    }

    #[test]
    fn windows_names_each_engines_vm_and_helpers() {
        assert_eq!(windows_engines("vmmemWSL"), [EngineKind::Docker, EngineKind::Podman]);
        assert_eq!(windows_engines("vmmemwslc-cli-dapine"), [EngineKind::Wslc], "a WSL Containers session's VM");
        assert_eq!(windows_engines("wslcsession.exe"), [EngineKind::Wslc]);
        assert_eq!(windows_engines("com.docker.backend.exe"), [EngineKind::Docker], "Docker Desktop's backend");
        assert_eq!(windows_engines("gvproxy.exe"), [EngineKind::Podman]);
        assert!(windows_engines("Docker Desktop.exe").is_empty(), "its window isn't the engine");
        assert!(windows_engines("vmcompute.exe").is_empty());
        assert_eq!(windows_engines("dockerd.exe"), [EngineKind::WindowsContainers], "a daemon on Windows runs Windows containers");
        assert_eq!(windows_engines("CExecSvc.exe"), [EngineKind::WindowsContainers]);

        let with = |names: &[&str]| settle_windows(names.iter().map(|n| proc(n)).collect()).into_iter().map(|p| (p.name, p.shared)).collect::<Vec<_>>();
        assert_eq!(
            with(&["vmmemWSL", "vmmem", "vmmemwslc-cli-you"]),
            [("vmmemWSL".to_string(), true), ("vmmemwslc-cli-you".to_string(), false)],
            "another VM's vmmem isn't WSL's"
        );
        assert_eq!(with(&["vmmem"]), [("vmmem".to_string(), true)], "older WSL's lone vmmem");
        assert!(with(&["vmmem", "vmmem"]).is_empty(), "two plain vmmems can't be told apart");
    }

    #[test]
    fn windows_counts_what_each_container_runs_under_its_agent() {
        let p = |pid: u32, ppid: u32, name: &str, started: u64| WindowsProc { pid, ppid, name: name.into(), started, cpu_s: f64::from(pid) };
        let all = [
            p(4, 0, "System", 0),
            p(900, 700, "dockerd.exe", 10),
            p(1000, 640, "CExecSvc.exe", 20),
            p(1001, 1000, "cmd.exe", 21),
            p(1002, 1001, "w3wp.exe", 22),
            // Started before the agent, so its parent was an earlier process with the agent's pid.
            p(2000, 1000, "notepad.exe", 5),
            p(3000, 1, "cmd.exe", 30),
            p(3001, 3000, "vmmemWSL", 31),
        ];
        let found = windows_procs(&all);
        let of = |e: EngineKind| found.iter().filter(|p| p.engines == [e]).map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(of(EngineKind::WindowsContainers), [900, 1000, 1001, 1002]);
        assert!(!found.iter().any(|p| p.pid == 2000), "a pid Windows handed on isn't the agent's child");
        assert!(!found.iter().any(|p| p.pid == 3000), "a cmd.exe of yours isn't a container's");
        assert_eq!(found.iter().find(|p| p.pid == 3001).map(|p| p.engines.clone()), Some(vec![EngineKind::Docker, EngineKind::Podman]), "names still decide");
    }

    #[test]
    fn a_macs_vm_processes_go_to_the_engines_running() {
        assert_eq!(mac_owner("com.docker.virtualization"), Some(MacOwner::Engine(EngineKind::Docker)));
        assert_eq!(mac_owner("OrbStack Helper"), Some(MacOwner::Engine(EngineKind::Docker)));
        assert_eq!(mac_owner("vfkit"), Some(MacOwner::Engine(EngineKind::Podman)));
        assert_eq!(mac_owner("container-runtime-linux"), Some(MacOwner::Engine(EngineKind::Apple)));
        assert_eq!(mac_owner("qemu-system-aarch64"), Some(MacOwner::AnyVm));
        assert_eq!(mac_owner("Safari"), None);

        let vz = || (MacOwner::AnyVm, proc("com.apple.Virtualization.VirtualMachine"));
        assert!(settle_mac(vec![vz()]).is_empty(), "a VM no engine of ours runs");
        let one = settle_mac(vec![(MacOwner::Engine(EngineKind::Podman), proc("vfkit")), vz()]);
        assert_eq!(one[1].engines, [EngineKind::Podman]);
        assert!(!one[1].shared);
        let two =
            settle_mac(vec![(MacOwner::Engine(EngineKind::Podman), proc("vfkit")), (MacOwner::Engine(EngineKind::Docker), proc("com.docker.backend")), vz()]);
        assert_eq!(two[2].engines, [EngineKind::Docker, EngineKind::Podman]);
        assert!(two[2].shared, "counted for both, and said so");
    }

    #[test]
    fn linux_counts_the_daemons_and_every_container_process_under_them() {
        let p = |pid: u32, ppid: u32, comm: &str| LinuxProc { pid, ppid, comm: comm.into(), cpu_s: f64::from(pid), started: 1 };
        let all = [
            p(1, 0, "systemd"),
            p(100, 1, "dockerd"),
            p(101, 1, "containerd"),
            p(200, 1, "containerd-shim"),
            p(201, 200, "nginx"),
            p(202, 201, "nginx"),
            p(300, 1, "conmon"),
            p(301, 300, "postgres"),
            p(302, 301, "postgres"),
            p(400, 1, "bash"),
            p(401, 400, "node"),
        ];
        let found = linux_engines(&all);
        let of = |e: EngineKind| found.iter().filter(|p| p.engines == [e]).map(|p| p.pid).collect::<Vec<_>>();
        assert_eq!(of(EngineKind::Docker), [100, 101, 200, 201, 202]);
        assert_eq!(of(EngineKind::Podman), [300, 301, 302]);
        assert!(!found.iter().any(|p| p.pid == 401), "a process of yours isn't an engine's");
    }

    #[test]
    fn a_battery_reading_says_where_the_power_comes_from() {
        let desktop = power_state(BatteryReading { present: Some(false), mains: Some(true), ..Default::default() });
        assert_eq!(desktop, PowerState { power: Power::Mains, battery: false });
        let plugged = power_state(BatteryReading { present: Some(true), mains: Some(true), percent: Some(80), ..Default::default() });
        assert_eq!(plugged, PowerState { power: Power::Mains, battery: true });
        let on = power_state(BatteryReading { present: Some(true), mains: Some(false), percent: Some(64), draw_w: Some(11.4), capacity_wh: Some(57.0) });
        assert_eq!(on.power, Power::Battery { draw_w: Some(11.4), percent: Some(64), capacity_wh: Some(57.0) });
        assert!(on.power.on_battery() && on.battery);
        let odd = power_state(BatteryReading { present: Some(true), mains: Some(false), percent: Some(255), draw_w: Some(-3.0), capacity_wh: Some(0.0) });
        assert_eq!(odd.power, Power::Battery { draw_w: None, percent: None, capacity_wh: None }, "readings the battery didn't really give");
        assert_eq!(power_state(BatteryReading::default()).power, Power::Unknown);
    }

    #[test]
    fn a_look_takes_well_under_a_tenth_of_a_second() {
        // The fastest of 11 is the work itself: with the whole suite running on a busy computer,
        // slower looks wait for a CPU, which a regression in the look wouldn't cure.
        let fastest = |read: &dyn Fn()| {
            let mut took: Vec<std::time::Duration> = (0..11)
                .map(|_| {
                    let started = std::time::Instant::now();
                    read();
                    started.elapsed()
                })
                .collect();
            took.sort();
            (took[0], took[5])
        };
        let (look_took, look_median) = fastest(&|| {
            let _ = look();
        });
        // What runs every 30 seconds while the flag is on, on battery or not.
        let (power_took, power_median) = fastest(&|| {
            let _ = power();
        });
        eprintln!("a look took {look_took:?} at best and {look_median:?} at the median; reading the power source {power_took:?} and {power_median:?}");
        assert!(look_took < std::time::Duration::from_millis(100), "a look took {look_took:?} at best of 11");
        assert!(power_took < std::time::Duration::from_millis(20), "reading the power source took {power_took:?} at best of 11");
    }
}
