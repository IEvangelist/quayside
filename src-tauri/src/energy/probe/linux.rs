//! Linux: engines run on the computer itself, so their processes come from `/proc`, the computer's
//! CPU time from `/proc/stat`, the battery from `/sys/class/power_supply`, and the processor's
//! energy counter (RAPL) from `/sys/class/powercap` when this user may read it. Since Linux 5.10
//! only root may by default, because of PLATYPUS (CVE-2020-8694), and Quayside doesn't ask for it.

use std::{fs, path::Path};

use super::{BatteryReading, Counter, HostTimes, LinuxProc, Package, PowerState, Proc};

/// Clock ticks a second, which `/proc` counts CPU time in.
fn hz() -> f64 {
    // SAFETY: sysconf takes only a name.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if hz > 0 { hz as f64 } else { 100.0 }
}

/// The engines' processes, with their CPU time.
pub fn processes() -> Vec<Proc> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    let hz = hz();
    let all: Vec<LinuxProc> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| fs::read_to_string(e.path().join("stat")).ok())
        .filter_map(|text| parse_stat(&text, hz))
        .collect();
    super::linux_engines(&all)
}

/// A process's line in `/proc/<pid>/stat`. Its name sits in parentheses and may hold spaces or
/// parentheses itself, so the fields after it count from its last `)`: the state, then the parent's
/// pid, and the user and system time at 11 and 12 and the start time at 19 after that.
pub fn parse_stat(text: &str, hz: f64) -> Option<LinuxProc> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let pid = text.get(..open)?.trim().parse().ok()?;
    let comm = text.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    let field = |i: usize| rest.get(i).and_then(|f| f.parse::<u64>().ok());
    Some(LinuxProc { pid, ppid: u32::try_from(field(1)?).ok()?, comm, cpu_s: (field(11)? + field(12)?) as f64 / hz, started: field(19)? })
}

/// Every CPU's busy and total time, from the first line of `/proc/stat`.
pub fn host() -> Option<HostTimes> {
    parse_proc_stat(&fs::read_to_string("/proc/stat").ok()?, hz())
}

/// `cpu user nice system idle iowait irq softirq steal …`, in clock ticks. Guest time is already in
/// user time.
pub fn parse_proc_stat(text: &str, hz: f64) -> Option<HostTimes> {
    let line = text.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<f64> = line.split_whitespace().skip(1).map_while(|f| f.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
    let busy = at(0) + at(1) + at(2) + at(5) + at(6) + at(7);
    Some(HostTimes { busy_s: busy / hz, total_s: (busy + at(3) + at(4)) / hz })
}

/// One power supply, as `/sys/class/power_supply/<name>` describes it.
#[derive(Clone, Debug, Default)]
pub struct Supply {
    pub kind: Option<String>,
    pub scope: Option<String>,
    pub online: Option<String>,
    pub status: Option<String>,
    pub capacity: Option<String>,
    pub power_now: Option<String>,
    pub current_now: Option<String>,
    pub voltage_now: Option<String>,
    pub energy_full: Option<String>,
    pub charge_full: Option<String>,
    pub voltage_min: Option<String>,
}

pub fn power() -> PowerState {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return super::power_state(BatteryReading { present: Some(false), mains: Some(true), ..BatteryReading::default() });
    };
    let supplies: Vec<Supply> = entries
        .flatten()
        .map(|e| {
            let dir = e.path();
            let read = |file: &str| fs::read_to_string(dir.join(file)).ok().map(|s| s.trim().to_string());
            Supply {
                kind: read("type"),
                scope: read("scope"),
                online: read("online"),
                status: read("status"),
                capacity: read("capacity"),
                power_now: read("power_now"),
                current_now: read("current_now"),
                voltage_now: read("voltage_now"),
                energy_full: read("energy_full"),
                charge_full: read("charge_full"),
                voltage_min: read("voltage_min_design"),
            }
        })
        .collect();
    super::power_state(supplies_reading(&supplies))
}

/// Mains and USB supplies say whether they're online; the computer's batteries (not a mouse's,
/// whose scope is Device) say whether they discharge, in microwatts, microamps and microvolts.
pub fn supplies_reading(supplies: &[Supply]) -> BatteryReading {
    let number = |v: &Option<String>| v.as_deref().and_then(|s| s.parse::<f64>().ok()).filter(|n| n.is_finite() && *n >= 0.0);
    let mains_kind = |s: &&Supply| matches!(s.kind.as_deref(), Some("Mains" | "USB" | "USB_C" | "USB_PD" | "USB_PD_DRP"));
    let batteries: Vec<&Supply> = supplies.iter().filter(|s| s.kind.as_deref() == Some("Battery") && s.scope.as_deref() != Some("Device")).collect();
    if batteries.is_empty() {
        return BatteryReading { present: Some(false), mains: Some(true), ..BatteryReading::default() };
    }
    let mains_listed = supplies.iter().filter(mains_kind).count() > 0;
    let mains_online = supplies.iter().filter(mains_kind).any(|s| s.online.as_deref() == Some("1"));
    let discharging: Vec<&&Supply> = batteries.iter().filter(|b| b.status.as_deref() == Some("Discharging")).collect();
    let mains = if mains_online {
        Some(true)
    } else if !discharging.is_empty() || mains_listed {
        Some(false)
    } else if batteries.iter().any(|b| matches!(b.status.as_deref(), Some("Charging" | "Full" | "Not charging"))) {
        Some(true)
    } else {
        None
    };
    let draws: Vec<f64> =
        discharging.iter().filter_map(|b| number(&b.power_now).or_else(|| Some(number(&b.current_now)? * number(&b.voltage_now)? / 1e6))).collect();
    let capacities: Vec<f64> =
        batteries.iter().filter_map(|b| number(&b.energy_full).or_else(|| Some(number(&b.charge_full)? * number(&b.voltage_min)? / 1e6))).collect();
    let percents: Vec<f64> = batteries.iter().filter_map(|b| number(&b.capacity)).collect();
    BatteryReading {
        present: Some(true),
        mains,
        percent: (!percents.is_empty()).then(|| (percents.iter().sum::<f64>() / percents.len() as f64).round().min(100.0) as u8),
        draw_w: (!draws.is_empty()).then(|| draws.iter().sum::<f64>() / 1e6),
        capacity_wh: (!capacities.is_empty()).then(|| capacities.iter().sum::<f64>() / 1e6),
    }
}

/// The processor packages' energy counters.
pub fn package() -> Package {
    read_package(Path::new("/sys/class/powercap"))
}

/// Packages are `intel-rapl:0`, `intel-rapl:1` and so on (AMD's too); `intel-rapl:0:0` and the like
/// are parts of them, already counted.
fn read_package(root: &Path) -> Package {
    let Ok(entries) = fs::read_dir(root) else { return Package::None };
    let mut found: Vec<(String, Counter)> = Vec::new();
    let mut locked = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("intel-rapl:") && name.matches(':').count() == 1) {
            continue;
        }
        let dir = entry.path();
        match fs::read_to_string(dir.join("energy_uj")) {
            Ok(text) => {
                let Ok(uj) = text.trim().parse::<f64>() else { continue };
                let range = fs::read_to_string(dir.join("max_energy_range_uj")).ok().and_then(|t| t.trim().parse::<f64>().ok()).unwrap_or(0.0);
                found.push((name, Counter { joules: uj / 1e6, range: range / 1e6 }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => locked = true,
            Err(_) => {}
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    match (found.is_empty(), locked) {
        (false, _) => Package::Read(found.into_iter().map(|(_, c)| c).collect()),
        (true, true) => Package::Locked,
        (true, false) => Package::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_proc_stat_lines_even_with_odd_names() {
        let line = "4242 (containerd-shim) S 1 4242 4242 0 -1 4194560 2711 0 0 0 150 50 0 0 20 0 11 0 81234 1288613888 2730 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0";
        let p = parse_stat(line, 100.0).unwrap();
        assert_eq!((p.pid, p.ppid, p.comm.as_str(), p.cpu_s, p.started), (4242, 1, "containerd-shim", 2.0, 81234));
        let odd = parse_stat("77 (my (odd) name) R 5 77 77 0 -1 0 0 0 0 0 7 3 0 0 20 0 1 0 900 0 0", 100.0).unwrap();
        assert_eq!((odd.comm.as_str(), odd.ppid, odd.cpu_s, odd.started), ("my (odd) name", 5, 0.1, 900));
        assert_eq!(parse_stat("not a stat line", 100.0), None);
        let host = parse_proc_stat("cpu  100 10 50 800 40 5 5 0 0 0\ncpu0 1 1 1 1\n", 100.0).unwrap();
        assert_eq!((host.busy_s, host.total_s), (1.7, 10.1));
    }

    #[test]
    fn reads_laptop_and_desktop_power_supplies() {
        let s = |kind: &str| Supply { kind: Some(kind.into()), ..Supply::default() };
        let bat = |status: &str| Supply {
            status: Some(status.into()),
            capacity: Some("64".into()),
            power_now: Some("11400000".into()),
            energy_full: Some("57000000".into()),
            ..s("Battery")
        };
        let off = supplies_reading(&[Supply { online: Some("0".into()), ..s("Mains") }, bat("Discharging")]);
        assert_eq!(off, BatteryReading { present: Some(true), mains: Some(false), percent: Some(64), draw_w: Some(11.4), capacity_wh: Some(57.0) });
        let on = supplies_reading(&[Supply { online: Some("1".into()), ..s("Mains") }, bat("Charging")]);
        assert_eq!((on.mains, on.draw_w), (Some(true), None), "only a discharging battery's draw counts");
        let mouse = Supply { scope: Some("Device".into()), ..bat("Discharging") };
        assert_eq!(
            supplies_reading(&[mouse]),
            BatteryReading { present: Some(false), mains: Some(true), ..BatteryReading::default() },
            "a wireless mouse's battery isn't the computer's"
        );
        let amps = Supply { status: Some("Discharging".into()), current_now: Some("1000000".into()), voltage_now: Some("12000000".into()), ..s("Battery") };
        assert_eq!(supplies_reading(&[amps]).draw_w, Some(12.0), "microamps times microvolts");
    }

    #[test]
    fn reads_rapl_packages_and_says_when_theyre_locked() {
        let root = std::env::temp_dir().join(format!("quayside-rapl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (dir, uj) in [("intel-rapl:0", "1500000"), ("intel-rapl:0:0", "900000"), ("intel-rapl:1", "500000")] {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("energy_uj"), uj).unwrap();
            fs::write(root.join(dir).join("max_energy_range_uj"), "262143328850").unwrap();
        }
        let Package::Read(counters) = read_package(&root) else { panic!("readable counters") };
        assert_eq!(counters.iter().map(|c| c.joules).collect::<Vec<_>>(), [1.5, 0.5], "packages only, not their parts");
        assert_eq!(read_package(&root.join("missing")), Package::None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_this_computers_counters() {
        let host = host().expect("/proc/stat");
        assert!(host.total_s > 0.0 && host.busy_s <= host.total_s);
        assert!(processes().iter().all(|p| !p.engines.is_empty()));
        let _ = (power(), package());
    }
}
