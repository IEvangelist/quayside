//! macOS: the engines' VMs and helpers from the process table, with the CPU time and the energy
//! macOS counts for each (`proc_pid_rusage`), the computer's CPU time from the host's tick counts,
//! and the power source from IOKit. None of it needs an administrator for processes the user runs,
//! which every engine's VM is.
//!
//! `rusage_info` counts CPU time in Mach ticks, which are nanoseconds on Intel and 125/3 of one on
//! Apple silicon, so it's converted with `mach_timebase_info`. Its energy is in nanojoules.

use std::sync::OnceLock;

use core_foundation::{base::TCFType, string::CFString};
use core_foundation_sys::{
    array::{CFArrayGetCount, CFArrayRef},
    base::{CFRelease, CFTypeRef},
    string::CFStringRef,
};

use super::{BatteryReading, HostTimes, PowerState, Proc};

/// `rusage_info_v6` (sys/resource.h): a 16-byte UUID, then 56 counters. v4 fills a prefix of it.
#[repr(C)]
struct RusageInfo {
    uuid: [u8; 16],
    counters: [u64; 56],
}

const RUSAGE_INFO_V4: i32 = 4;
const RUSAGE_INFO_V6: i32 = 6;
/// Where `ri_user_time`, `ri_system_time`, `ri_proc_start_abstime` and `ri_energy_nj` sit.
const USER_TIME: usize = 0;
const SYSTEM_TIME: usize = 1;
const STARTED: usize = 8;
const ENERGY_NJ: usize = 40;

const HOST_CPU_LOAD_INFO: i32 = 3;
/// `cpu_ticks`: user, system, idle and nice.
const CPU_STATES: usize = 4;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

#[repr(C)]
#[derive(Default)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    fn mach_host_self() -> u32;
    fn host_statistics(host: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFStringRef;
}

/// Seconds in one Mach tick.
fn tick_s() -> f64 {
    static TICK: OnceLock<f64> = OnceLock::new();
    *TICK.get_or_init(|| {
        let mut timebase = Timebase::default();
        // SAFETY: a Timebase to write into.
        let read = unsafe { mach_timebase_info(&mut timebase) } == 0;
        if read && timebase.denom > 0 { f64::from(timebase.numer) / f64::from(timebase.denom) * 1e-9 } else { 1e-9 }
    })
}

/// The engines' processes, and whether macOS counted their energy.
pub fn processes() -> (Vec<Proc>, bool) {
    // SAFETY: a null buffer only asks how many processes there are.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return (Vec::new(), false);
    }
    let mut pids: Vec<libc::pid_t> = vec![0; count as usize + 32];
    let size = i32::try_from(pids.len() * size_of::<libc::pid_t>()).unwrap_or(i32::MAX);
    // SAFETY: `pids` holds `size` bytes.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    if got <= 0 {
        return (Vec::new(), false);
    }
    pids.truncate(got as usize);
    let mut path = vec![0u8; PROC_PIDPATHINFO_MAXSIZE];
    let mut found = Vec::new();
    let mut counted = false;
    for pid in pids.into_iter().filter(|p| *p > 0) {
        // SAFETY: `path` holds PROC_PIDPATHINFO_MAXSIZE bytes.
        let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        let Some(full) = usize::try_from(len).ok().filter(|n| *n > 0 && *n <= path.len()).map(|n| String::from_utf8_lossy(&path[..n]).into_owned()) else {
            continue;
        };
        let name = full.rsplit('/').next().unwrap_or_default();
        let Some(owner) = super::mac_owner(name) else { continue };
        let Some((cpu_s, started, energy_j)) = usage(pid) else { continue };
        counted |= energy_j.is_some();
        found.push((owner, Proc { pid: pid as u32, started, name: name.to_string(), engines: Vec::new(), shared: false, cpu_s, energy_j }));
    }
    (super::settle_mac(found), counted)
}

/// A process's CPU seconds, when it started, and its energy in joules where macOS counts it
/// (`rusage_info_v6`, macOS 12 and later; v4 before that has no energy).
fn usage(pid: libc::pid_t) -> Option<(f64, u64, Option<f64>)> {
    let mut info = RusageInfo { uuid: [0; 16], counters: [0; 56] };
    let buffer = (&mut info as *mut RusageInfo).cast::<libc::rusage_info_t>();
    // SAFETY: `info` is as large as rusage_info_v6, the largest flavor asked for.
    let v6 = unsafe { libc::proc_pid_rusage(pid, RUSAGE_INFO_V6, buffer) } == 0;
    // SAFETY: as above; v4 is a prefix of v6.
    if !v6 && unsafe { libc::proc_pid_rusage(pid, RUSAGE_INFO_V4, buffer) } != 0 {
        return None;
    }
    let c = &info.counters;
    let cpu_s = c[USER_TIME].saturating_add(c[SYSTEM_TIME]) as f64 * tick_s();
    let energy_j = v6.then(|| c[ENERGY_NJ] as f64 * 1e-9).filter(|j| *j > 0.0);
    Some((cpu_s, c[STARTED], energy_j))
}

/// Every CPU's busy and total time, from the host's tick counts.
pub fn host() -> Option<HostTimes> {
    static HOST: OnceLock<u32> = OnceLock::new();
    // SAFETY: takes nothing; the port is kept for as long as Quayside runs.
    let port = *HOST.get_or_init(|| unsafe { mach_host_self() });
    let mut ticks = [0u32; CPU_STATES];
    let mut count = CPU_STATES as u32;
    // SAFETY: `ticks` holds HOST_CPU_LOAD_INFO_COUNT natural_t values, as `count` says.
    let status = unsafe { host_statistics(port, HOST_CPU_LOAD_INFO, ticks.as_mut_ptr().cast(), &mut count) };
    if status != 0 {
        return None;
    }
    // SAFETY: sysconf takes only a name.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    let [user, system, idle, nice] = ticks.map(f64::from);
    Some(HostTimes { busy_s: (user + system + nice) / hz, total_s: (user + system + idle + nice) / hz })
}

/// The power source, from IOKit's power source snapshot.
pub fn power() -> PowerState {
    // SAFETY: IOKit hands back a snapshot this function owns (or null), released below; the list
    // is a copy this owns too; the providing type is borrowed from the snapshot and read into a
    // String before the snapshot goes.
    let (sources, providing) = unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return super::power_state(BatteryReading::default());
        }
        let list = IOPSCopyPowerSourcesList(blob);
        let sources = if list.is_null() { 0 } else { CFArrayGetCount(list) };
        let kind = IOPSGetProvidingPowerSourceType(blob);
        let providing = (!kind.is_null()).then(|| CFString::wrap_under_get_rule(kind).to_string());
        if !list.is_null() {
            CFRelease(list.cast());
        }
        CFRelease(blob);
        (sources, providing)
    };
    super::power_state(reading(sources, providing.as_deref()))
}

/// What IOKit said: how many power sources there are besides mains (an internal battery, or a
/// UPS), and which one powers the Mac now: "AC Power", "Battery Power" or "UPS Power".
fn reading(sources: isize, providing: Option<&str>) -> BatteryReading {
    BatteryReading { present: Some(sources > 0), mains: providing.map(|p| p != "Battery Power"), ..BatteryReading::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::probe::Power;

    #[test]
    fn reads_iokits_power_sources() {
        assert_eq!(super::super::power_state(reading(1, Some("Battery Power"))).power, Power::Battery { draw_w: None, percent: None, capacity_wh: None });
        assert_eq!(super::super::power_state(reading(1, Some("AC Power"))), PowerState { power: Power::Mains, battery: true });
        assert_eq!(super::super::power_state(reading(0, Some("AC Power"))), PowerState { power: Power::Mains, battery: false }, "a Mac without a battery");
    }

    #[test]
    fn reads_this_macs_counters_without_an_administrator() {
        let host = host().expect("host_statistics");
        assert!(host.total_s > 0.0 && host.busy_s <= host.total_s);
        let spin = std::time::Instant::now();
        let mut x = 1u64;
        while spin.elapsed() < std::time::Duration::from_millis(300) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let (counted, _, _) = usage(std::process::id() as libc::pid_t).expect("rusage of this process");
        // SAFETY: an all-zero rusage is valid, and getrusage writes one.
        let mut own: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `own` is a rusage to write into.
        assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut own) }, 0);
        let seconds = |t: libc::timeval| t.tv_sec as f64 + f64::from(t.tv_usec) / 1e6;
        let expected = seconds(own.ru_utime) + seconds(own.ru_stime);
        assert!((counted - expected).abs() <= expected * 0.3 + 0.2, "Mach ticks read as seconds: {counted} s against getrusage's {expected} s");
        assert!(processes().0.iter().all(|p| !p.engines.is_empty()));
        let _ = power();
    }
}
