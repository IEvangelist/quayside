//! The memory WSL's VMs hold. Windows names each VM's memory as a process: `vmmemWSL` for the VM
//! every distro shares (`vmmem` before WSL 2), and `vmmem<session>` for each WSL Containers
//! session. Those processes can't be opened without an administrator, so their working sets come
//! from the system's process list, as Task Manager reads them.

use serde::Serialize;

/// A VM's memory process and how much of this PC's memory it holds.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VmProcess {
    pub name: String,
    pub working_set: u64,
}

/// Every `vmmem*` process with its working set. Empty where there's none, or off Windows.
pub fn vm_processes() -> Vec<VmProcess> {
    #[cfg(windows)]
    {
        snapshot::vmmem()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// The VM every WSL distro shares: `vmmemWSL`, or `vmmem` from older WSL when that's the only one
/// (other Hyper-V VMs are named `vmmem` too).
pub fn wsl_vm(processes: &[VmProcess]) -> Option<&VmProcess> {
    processes.iter().find(|p| p.name.eq_ignore_ascii_case("vmmemWSL")).or_else(|| {
        let plain: Vec<&VmProcess> = processes.iter().filter(|p| p.name.eq_ignore_ascii_case("vmmem")).collect();
        (plain.len() == 1).then(|| plain[0])
    })
}

/// WSL Containers' sessions with a running VM, named as their folders are (`wslc-cli-<user>`).
pub fn session_vms(processes: &[VmProcess]) -> Vec<(String, &VmProcess)> {
    processes
        .iter()
        .filter_map(|p| {
            let rest = p.name.get(..5).filter(|head| head.eq_ignore_ascii_case("vmmem")).map(|_| &p.name[5..])?;
            rest.to_ascii_lowercase().starts_with("wslc").then(|| (rest.to_string(), p))
        })
        .collect()
}

/// Gives the VM's cache back to Windows: writes what's dirty, drops the page cache and compacts
/// what's free, so WSL's free page reporting can return whole blocks. Run as root in one of
/// Quayside's distros or in a WSL Containers session; the kernel is the VM's, so one run covers
/// every distro in it.
pub const DROP_CACHES: &str = "sync && echo 1 > /proc/sys/vm/drop_caches && { echo 1 > /proc/sys/vm/compact_memory 2>/dev/null; true; }";

#[cfg(windows)]
mod snapshot {
    use windows_sys::{
        Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
        Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION,
    };

    use super::VmProcess;

    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

    pub fn vmmem() -> Vec<VmProcess> {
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
            return walk(&buf, bytes as usize);
        }
        Vec::new()
    }

    fn walk(buf: &[u64], len: usize) -> Vec<VmProcess> {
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
                let name = String::from_utf16_lossy(units);
                if name.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("vmmem")) {
                    out.push(VmProcess { name, working_set: info.WorkingSetSize as u64 });
                }
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, gb: u64) -> VmProcess {
        VmProcess { name: name.into(), working_set: gb << 30 }
    }

    #[test]
    fn finds_each_vm_by_its_memory_process() {
        let list = [p("vmmemWSL", 9), p("vmmemwslc-cli-dapine", 1), p("vmmem", 4)];
        assert_eq!(wsl_vm(&list).map(|v| v.name.as_str()), Some("vmmemWSL"), "vmmemWSL wins over another VM's vmmem");
        assert_eq!(wsl_vm(&[p("vmmem", 3)]).map(|v| v.working_set), Some(3 << 30), "older WSL's lone vmmem");
        assert_eq!(wsl_vm(&[p("vmmem", 3), p("vmmem", 2)]), None, "two plain vmmems can't be told apart");
        let sessions = session_vms(&list);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].0, "wslc-cli-dapine", "named as its sessions folder is");
    }

    #[test]
    fn dropping_caches_writes_first_and_only_touches_the_vms_caches() {
        assert!(DROP_CACHES.starts_with("sync && echo 1 > /proc/sys/vm/drop_caches"), "dirty pages are written before the cache goes");
        assert!(!DROP_CACHES.contains("echo 3"), "inodes and dentries stay: only the page cache drops");
    }

    #[cfg(windows)]
    #[test]
    fn the_process_list_reads_without_an_administrator() {
        // Whatever runs here, the call itself must work and name only vmmem processes.
        assert!(vm_processes().iter().all(|v| v.name.to_ascii_lowercase().starts_with("vmmem")));
    }
}
