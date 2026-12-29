//! Windows: the engines' VMs and helpers from the system's process list, the computer's CPU time
//! from `GetSystemTimes`, and the battery from `GetSystemPowerStatus` and `CallNtPowerInformation`,
//! none of which needs an administrator.
//!
//! A VM's memory process (`vmmemWSL`, `vmmem<session>`) can't be opened without an administrator,
//! so its CPU time comes from the process list, as Task Manager reads it. The list's entries carry
//! each process's creation, user and kernel times in the 48 bytes Windows' public header calls
//! `Reserved1`, after the working set's private size, the hard fault count, the thread high-water
//! mark and the cycle time; that layout has held since Windows Vista. A VM's virtual processors
//! count as its kernel time.

use windows_sys::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
    Win32::{
        Foundation::FILETIME,
        System::{
            Power::{CallNtPowerInformation, GetSystemPowerStatus, SYSTEM_BATTERY_STATE, SYSTEM_POWER_STATUS, SystemBatteryState},
            Threading::GetSystemTimes,
            WindowsProgramming::SYSTEM_PROCESS_INFORMATION,
        },
    },
};

use super::{BatteryReading, HostTimes, PowerState, Proc, WindowsProc};

const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
/// FILETIME and the process list count in 100-nanosecond ticks.
const TICK_S: f64 = 1e-7;
/// Where the times sit in `Reserved1`.
const CREATE_AT: usize = 24;
const USER_AT: usize = 32;
const KERNEL_AT: usize = 40;
/// What the battery says when it doesn't know its rate (`BATTERY_UNKNOWN_RATE`).
const UNKNOWN_RATE: u32 = 0x8000_0000;
const UNKNOWN_CAPACITY: u32 = 0xFFFF_FFFF;

/// The engines' processes, with their CPU time.
pub fn processes() -> Vec<Proc> {
    let mut size: u32 = 512 * 1024;
    for _ in 0..6 {
        // u64s keep the buffer aligned for the structures written into it.
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        let bytes = (buf.len() * 8) as u32;
        let mut needed = 0u32;
        // SAFETY: `buf` is valid for `bytes` bytes and `needed` for one u32.
        let status = unsafe { NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr().cast(), bytes, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            size = needed.max(bytes).saturating_add(64 * 1024);
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        return super::settle_windows(super::windows_procs(&walk(&buf, bytes as usize)));
    }
    Vec::new()
}

/// Every process in the list. Windows containers' own processes are found by their parents, so
/// the list is read whole before anything is picked from it.
fn walk(buf: &[u64], len: usize) -> Vec<WindowsProc> {
    let base = buf.as_ptr().cast::<u8>();
    let (start, end) = (base as usize, base as usize + len);
    let entry = size_of::<SYSTEM_PROCESS_INFORMATION>();
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset + entry <= len {
        // SAFETY: the entry lies inside the buffer the call filled, which is 8-byte aligned, as
        // every NextEntryOffset keeps it.
        let info = unsafe { &*base.add(offset).cast::<SYSTEM_PROCESS_INFORMATION>() };
        let name_at = info.ImageName.Buffer as usize;
        let name_len = usize::from(info.ImageName.Length);
        if name_at >= start && name_at + name_len <= end && name_len > 0 {
            // SAFETY: the name lies inside the same buffer, as checked just above.
            let units = unsafe { std::slice::from_raw_parts(info.ImageName.Buffer, name_len / 2) };
            let time = |at: usize| info.Reserved1.get(at..at + 8).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes);
            out.push(WindowsProc {
                pid: info.UniqueProcessId as usize as u32,
                // `Reserved2` is the parent's pid, `InheritedFromUniqueProcessId` in the NT headers.
                ppid: info.Reserved2 as usize as u32,
                name: String::from_utf16_lossy(units),
                started: time(CREATE_AT),
                cpu_s: time(USER_AT).saturating_add(time(KERNEL_AT)) as f64 * TICK_S,
            });
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        offset += info.NextEntryOffset as usize;
    }
    out
}

fn seconds(t: FILETIME) -> f64 {
    ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 * TICK_S
}

/// Every CPU's busy and total time. Windows counts idle time inside kernel time.
pub fn host() -> Option<HostTimes> {
    let zero = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (zero(), zero(), zero());
    // SAFETY: three FILETIMEs to write into.
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let (idle, kernel, user) = (seconds(idle), seconds(kernel), seconds(user));
    Some(HostTimes { busy_s: (kernel - idle).max(0.0) + user, total_s: kernel + user })
}

/// The power source and the battery, from Windows' public power APIs.
pub fn power() -> PowerState {
    let mut status =
        SYSTEM_POWER_STATUS { ACLineStatus: 255, BatteryFlag: 255, BatteryLifePercent: 255, SystemStatusFlag: 0, BatteryLifeTime: 0, BatteryFullLifeTime: 0 };
    // SAFETY: a SYSTEM_POWER_STATUS to write into.
    let status = (unsafe { GetSystemPowerStatus(&mut status) } != 0).then_some(status);
    let mut state = SYSTEM_BATTERY_STATE::default();
    // SAFETY: SystemBatteryState reads no input and writes one SYSTEM_BATTERY_STATE into a buffer
    // of exactly its size.
    let read = unsafe {
        CallNtPowerInformation(
            SystemBatteryState,
            std::ptr::null(),
            0,
            (&mut state as *mut SYSTEM_BATTERY_STATE).cast(),
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        )
    } == 0;
    super::power_state(reading(status, read.then_some(state)))
}

/// What Windows said, in the shape every OS gives. `ACLineStatus` is 0 off mains, 1 on it and 255
/// when unknown; `BatteryFlag` 128 means no battery. The battery state's rate is in milliwatts,
/// negative while it discharges, and its capacity in milliwatt-hours.
fn reading(status: Option<SYSTEM_POWER_STATUS>, state: Option<SYSTEM_BATTERY_STATE>) -> BatteryReading {
    let present = match (state, status) {
        (Some(s), _) if s.BatteryPresent != 0 => Some(true),
        (_, Some(s)) if s.BatteryFlag == 128 => Some(false),
        (Some(_), _) => Some(false),
        (None, Some(s)) if s.BatteryFlag != 255 => Some(true),
        _ => None,
    };
    let mains = match status.map(|s| s.ACLineStatus) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => state.map(|s| s.AcOnLine != 0),
    };
    let draw_w = state.filter(|s| s.Rate != UNKNOWN_RATE).map(|s| s.Rate as i32).filter(|rate| *rate < 0).map(|rate| -f64::from(rate) / 1000.0);
    let capacity_wh = state.filter(|s| s.MaxCapacity != UNKNOWN_CAPACITY && s.MaxCapacity > 0).map(|s| f64::from(s.MaxCapacity) / 1000.0);
    BatteryReading { present, mains, percent: status.map(|s| s.BatteryLifePercent).filter(|p| *p <= 100), draw_w, capacity_wh }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::energy::probe::Power;

    fn status(ac: u8, flag: u8, percent: u8) -> SYSTEM_POWER_STATUS {
        SYSTEM_POWER_STATUS {
            ACLineStatus: ac,
            BatteryFlag: flag,
            BatteryLifePercent: percent,
            SystemStatusFlag: 0,
            BatteryLifeTime: 0,
            BatteryFullLifeTime: 0,
        }
    }

    fn battery(present: bool, ac: bool, rate_mw: i32, capacity_mwh: u32) -> SYSTEM_BATTERY_STATE {
        SYSTEM_BATTERY_STATE { AcOnLine: ac.into(), BatteryPresent: present.into(), Rate: rate_mw as u32, MaxCapacity: capacity_mwh, ..Default::default() }
    }

    #[test]
    fn reads_windows_battery_states() {
        let on = super::super::power_state(reading(Some(status(0, 0, 64)), Some(battery(true, false, -11_400, 57_000))));
        assert_eq!(on.power, Power::Battery { draw_w: Some(11.4), percent: Some(64), capacity_wh: Some(57.0) });
        let charging = super::super::power_state(reading(Some(status(1, 8, 80)), Some(battery(true, true, 25_000, 57_000))));
        assert_eq!((charging.power, charging.battery), (Power::Mains, true));
        let desktop = super::super::power_state(reading(Some(status(1, 128, 255)), Some(battery(false, true, 0, 0))));
        assert_eq!((desktop.power, desktop.battery), (Power::Mains, false));
        let unknown_rate = reading(Some(status(0, 0, 50)), Some(SYSTEM_BATTERY_STATE { Rate: UNKNOWN_RATE, BatteryPresent: 1, ..Default::default() }));
        assert_eq!(unknown_rate.draw_w, None, "a rate the battery doesn't know");
        assert_eq!(reading(None, None), BatteryReading::default());
    }

    #[test]
    fn reads_this_pcs_counters_without_an_administrator() {
        let first = host().expect("GetSystemTimes");
        assert!(first.total_s > 0.0 && first.busy_s <= first.total_s);
        // Whatever runs here, the list reads and names only engines' processes.
        assert!(processes().iter().all(|p| !p.engines.is_empty() && p.cpu_s >= 0.0));
        let state = power();
        assert!(state.battery || state.power == Power::Mains || state.power == Power::Unknown, "{state:?}");
    }
}
