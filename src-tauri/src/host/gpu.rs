//! GPUs on this computer, and what each engine can do with them (docs/specs/w1-gpu.md).
//!
//! Detection runs once per launch: DXGI's adapters on Windows, `nvidia-smi` wherever NVIDIA's
//! driver is, whether that driver gave WSL its CUDA libraries (`System32\lxss\lib`), and on Linux
//! the render nodes in `/dev/dri` and the CDI specs in `/etc/cdi` and `/var/run/cdi`. A Mac says
//! what its GPU is. Without NVIDIA's driver it takes a few milliseconds; `nvidia-smi` adds its own
//! start-up, run alongside.
//!
//! `engines` says what each engine can do with what's here, `check` runs Check GPU, and
//! `gpu_sample` reads GPU use for a container's Stats tab, only while that tab is open.

mod check;
pub mod engines;
#[cfg(test)]
mod live;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

pub use self::{check::CheckReport, engines::EngineGpus};
#[cfg(target_os = "macos")]
use crate::engine::strings;
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        gpus::ContainerGpus,
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Qualcomm,
    Other,
}

impl Vendor {
    /// From a PCI vendor ID, as DXGI and `/sys` give it. Microsoft's software adapters aren't GPUs.
    pub fn from_pci(id: u32) -> Option<Vendor> {
        Some(match id {
            0x10de => Vendor::Nvidia,
            0x1002 | 0x1022 => Vendor::Amd,
            0x8086 => Vendor::Intel,
            0x106b => Vendor::Apple,
            0x5143 | 0x4d4f_4351 => Vendor::Qualcomm,
            0x1414 => return None,
            _ => Vendor::Other,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Vendor::Nvidia => "NVIDIA",
            Vendor::Amd => "AMD",
            Vendor::Intel => "Intel",
            Vendor::Apple => "Apple",
            Vendor::Qualcomm => "Qualcomm",
            Vendor::Other => "Other",
        }
    }
}

/// One GPU on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    /// NVIDIA's UUID (`GPU-…`) when `nvidia-smi` knows it, otherwise where it was found.
    pub id: String,
    pub vendor: Vendor,
    pub name: String,
    /// Its own memory. Integrated GPUs have little or none and borrow `shared_bytes`.
    pub memory_bytes: Option<u64>,
    pub shared_bytes: Option<u64>,
    pub driver: Option<String>,
    pub integrated: bool,
    /// What `--gpus device=` and `nvidia.com/gpu=` take, for NVIDIA GPUs.
    pub index: Option<u32>,
    pub uuid: Option<String>,
}

/// What detection found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuHost {
    pub gpus: Vec<Gpu>,
    /// The newest CUDA version NVIDIA's driver supports, as `nvidia-smi` says it.
    pub cuda: Option<String>,
    /// NVIDIA's driver gave WSL its CUDA libraries, so containers in WSL can use CUDA.
    pub wsl_cuda: bool,
    /// CDI devices this computer declares (Linux): `nvidia.com/gpu=0`, `nvidia.com/gpu=all`.
    pub cdi: Vec<String>,
    /// Render nodes under `/dev/dri` (Linux).
    pub render_nodes: Vec<String>,
    /// How long detection took.
    pub elapsed_ms: u64,
    /// What a source couldn't say, such as `nvidia-smi` failing.
    pub notes: Vec<String>,
    /// Where each fact came from, for Check GPU's evidence.
    pub sources: Vec<Source>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub command: String,
    pub output: String,
}

impl GpuHost {
    pub fn nvidia(&self) -> impl Iterator<Item = &Gpu> {
        self.gpus.iter().filter(|g| g.vendor == Vendor::Nvidia)
    }

    pub fn has_nvidia(&self) -> bool {
        self.nvidia().next().is_some()
    }

    /// The GPUs, as a sentence names them: "the AMD Radeon(TM) 860M Graphics", "the NVIDIA GeForce
    /// RTX 4090 and the NVIDIA GeForce RTX 3060".
    pub fn named<'a>(gpus: impl IntoIterator<Item = &'a Gpu>) -> String {
        let names: Vec<String> = gpus.into_iter().map(|g| format!("the {}", g.name)).collect();
        match names.as_slice() {
            [] => "no GPU".into(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }
}

const QUERY: &str = "index,uuid,name,memory.total,driver_version,pci.bus_id";
const SMI_TIMEOUT: Duration = Duration::from_secs(8);

/// Where NVIDIA's driver puts `nvidia-smi`.
fn nvidia_smi() -> Option<PathBuf> {
    let fallbacks: &[&str] = if cfg!(windows) {
        &[r"C:\Windows\System32\nvidia-smi.exe", r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe"]
    } else {
        &["/usr/bin/nvidia-smi", "/usr/lib/wsl/lib/nvidia-smi"]
    };
    cli::find_executable("nvidia-smi", fallbacks)
}

/// Where NVIDIA's Windows driver copies the Linux builds of `nvidia-smi` and its CUDA libraries,
/// which WSL mounts at `/usr/lib/wsl/lib`.
pub const WSL_LIB: &str = r"C:\Windows\System32\lxss\lib";

#[cfg_attr(not(windows), allow(dead_code))]
fn wsl_cuda_present(dir: &Path) -> bool {
    ["libcuda.so.1", "libcuda.so"].iter().any(|f| dir.join(f).is_file())
}

/// A value from `nvidia-smi --format=csv,noheader,nounits`, without its `[N/A]`s.
fn csv_value(value: &str) -> Option<String> {
    let v = value.trim();
    (!v.is_empty() && !v.starts_with('[') && v != "N/A").then(|| v.to_string())
}

/// `nvidia-smi --query-gpu=index,uuid,name,memory.total,driver_version,pci.bus_id
/// --format=csv,noheader,nounits`: one GPU a line, memory in MiB.
pub fn parse_query(out: &str) -> Vec<Gpu> {
    out.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').map(str::trim).collect();
            if cols.len() < 6 {
                return None;
            }
            let index: u32 = cols[0].parse().ok()?;
            let uuid = csv_value(cols[1]);
            let name = csv_value(cols[2]).unwrap_or_else(|| format!("NVIDIA GPU {index}"));
            Some(Gpu {
                id: uuid.clone().unwrap_or_else(|| format!("nvidia:{index}")),
                vendor: Vendor::Nvidia,
                name,
                memory_bytes: csv_value(cols[3]).and_then(|m| m.parse::<f64>().ok()).map(|mib| (mib * 1024.0 * 1024.0) as u64),
                shared_bytes: None,
                driver: csv_value(cols[4]),
                integrated: false,
                index: Some(index),
                uuid,
            })
        })
        .collect()
}

/// The driver and CUDA versions from the header of `nvidia-smi`'s table:
/// `| NVIDIA-SMI 581.57   Driver Version: 581.57   CUDA Version: 13.0 |`.
pub fn parse_header(out: &str) -> (Option<String>, Option<String>) {
    let after = |key: &str| {
        out.lines()
            .find_map(|l| l.split(key).nth(1))
            .map(|rest| rest.trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>())
            .filter(|v| !v.is_empty())
    };
    (after("Driver Version:"), after("CUDA Version:"))
}

/// `nvidia-smi -L`: `GPU 0: NVIDIA GeForce RTX 4090 (UUID: GPU-…)`.
pub fn parse_list(out: &str) -> Vec<(u32, String, Option<String>)> {
    out.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("GPU ")?;
            let (index, rest) = rest.split_once(':')?;
            let index: u32 = index.trim().parse().ok()?;
            let (name, uuid) = match rest.rsplit_once("(UUID:") {
                Some((name, uuid)) => (name.trim(), Some(uuid.trim().trim_end_matches(')').trim().to_string())),
                None => (rest.trim(), None),
            };
            Some((index, name.to_string(), uuid))
        })
        .collect()
}

/// A Windows driver version, from the 64-bit number DXGI gives for the user-mode driver.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn driver_version(v: i64) -> String {
    let v = v as u64;
    format!("{}.{}.{}.{}", (v >> 48) & 0xffff, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff)
}

/// An adapter as DXGI describes it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Adapter {
    pub vendor_id: u32,
    pub device_id: u32,
    pub name: String,
    pub dedicated: u64,
    pub shared: u64,
    pub driver: Option<String>,
    pub luid: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
const GIB: u64 = 1024 * 1024 * 1024;

/// GPUs from DXGI's adapters, merged with what `nvidia-smi` knows: NVIDIA's own entry (index,
/// UUID, driver version) takes the place of DXGI's for the same GPU, matched by name in order.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn merge(adapters: &[Adapter], nvidia: Vec<Gpu>) -> Vec<Gpu> {
    let mut nvidia = nvidia.into_iter().map(Some).collect::<Vec<_>>();
    let mut out = Vec::new();
    for a in adapters {
        let Some(vendor) = Vendor::from_pci(a.vendor_id) else { continue };
        if vendor == Vendor::Nvidia
            && let Some(slot) = nvidia.iter_mut().find(|g| g.as_ref().is_some_and(|g| g.name.eq_ignore_ascii_case(&a.name)))
            && let Some(mut gpu) = slot.take()
        {
            gpu.shared_bytes = Some(a.shared).filter(|s| *s > 0);
            out.push(gpu);
            continue;
        }
        // Integrated GPUs keep a small carve-out, or none, and borrow system memory.
        let integrated = matches!(vendor, Vendor::Amd | Vendor::Intel | Vendor::Qualcomm) && a.dedicated <= GIB;
        out.push(Gpu {
            id: a.luid.clone(),
            vendor,
            name: a.name.clone(),
            memory_bytes: Some(a.dedicated).filter(|m| *m > 0),
            shared_bytes: Some(a.shared).filter(|s| *s > 0),
            driver: a.driver.clone(),
            integrated,
            index: None,
            uuid: None,
        });
    }
    out.extend(nvidia.into_iter().flatten());
    out
}

#[cfg(windows)]
fn dxgi_adapters() -> Result<Vec<Adapter>, String> {
    use windows::{
        Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIDevice, IDXGIFactory1},
        core::Interface,
    };
    // SAFETY: CreateDXGIFactory1 has no preconditions and returns a new factory, released on drop.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(|e| e.message())?;
    let mut out = Vec::new();
    for i in 0..64 {
        // SAFETY: the factory is alive; past the last adapter the call fails with DXGI_ERROR_NOT_FOUND.
        let adapter = match unsafe { factory.EnumAdapters1(i) } {
            Ok(adapter) => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(e.message()),
        };
        // SAFETY: the adapter is alive, and GetDesc1 returns its description by value.
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| e.message())?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        // SAFETY: the adapter is alive and the IID is a valid GUID; the answer is the user-mode
        // driver's version, or an error for an adapter without one.
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok().map(driver_version);
        let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
        out.push(Adapter {
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            name: String::from_utf16_lossy(&desc.Description[..len]).trim().to_string(),
            dedicated: desc.DedicatedVideoMemory as u64,
            shared: desc.SharedSystemMemory as u64,
            driver,
            luid: format!("luid:{:08x}:{:08x}", desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart),
        });
    }
    Ok(out)
}

/// What `nvidia-smi` says: its GPUs, the CUDA version from its table's header, and where each came from.
#[cfg_attr(target_os = "macos", allow(dead_code))]
async fn ask_nvidia() -> (Vec<Gpu>, Option<String>, Vec<Source>, Vec<String>) {
    let Some(smi) = nvidia_smi() else { return (Vec::new(), None, Vec::new(), Vec::new()) };
    let query = vec![format!("--query-gpu={QUERY}"), "--format=csv,noheader,nounits".to_string()];
    let (listed, table) = tokio::join!(cli::run(&smi, &query, SMI_TIMEOUT), cli::run(&smi, &[], SMI_TIMEOUT));
    let mut notes = Vec::new();
    let mut sources = Vec::new();
    let gpus = match listed {
        Ok(out) => {
            sources.push(Source {
                command: format!("nvidia-smi --query-gpu={QUERY} --format=csv,noheader,nounits"),
                output: crate::netdiag::trace::excerpt(out.trim()),
            });
            parse_query(&out)
        }
        Err(e) => {
            notes.push(format!("nvidia-smi couldn't list the GPUs: {e}"));
            Vec::new()
        }
    };
    let cuda = table.ok().and_then(|t| parse_header(&t).1);
    (gpus, cuda, sources, notes)
}

/// Finds this computer's GPUs.
pub async fn detect() -> GpuHost {
    crate::telemetry::step("gpu.detect", "this computer", detect_here()).await
}

#[cfg(windows)]
async fn detect_here() -> GpuHost {
    let started = Instant::now();
    let adapters = tokio::task::spawn_blocking(dxgi_adapters);
    let (adapters, (nvidia, cuda, mut sources, mut notes)) = tokio::join!(adapters, ask_nvidia());
    let adapters = match adapters.map_err(|e| e.to_string()).and_then(|r| r) {
        Ok(list) => list,
        Err(e) => {
            notes.push(format!("DXGI couldn't list the adapters: {e}"));
            Vec::new()
        }
    };
    let shown: Vec<String> = adapters
        .iter()
        .map(|a| {
            let driver = a.driver.as_deref().map(|d| format!(", driver {d}")).unwrap_or_default();
            format!("{:04x}:{:04x} {}: {} MB own, {} MB shared{driver}", a.vendor_id, a.device_id, a.name, a.dedicated >> 20, a.shared >> 20)
        })
        .collect();
    sources.insert(0, Source { command: "DXGI: IDXGIFactory1::EnumAdapters1".into(), output: shown.join("\n") });
    let wsl_cuda = wsl_cuda_present(Path::new(WSL_LIB));
    sources
        .push(Source { command: format!("dir {WSL_LIB}"), output: if wsl_cuda { "libcuda.so.1 is there".into() } else { "No CUDA libraries for WSL".into() } });
    GpuHost {
        gpus: merge(&adapters, nvidia),
        cuda,
        wsl_cuda,
        cdi: Vec::new(),
        render_nodes: Vec::new(),
        elapsed_ms: started.elapsed().as_millis() as u64,
        notes,
        sources,
    }
}

#[cfg(target_os = "linux")]
async fn detect_here() -> GpuHost {
    let started = Instant::now();
    let local = tokio::task::spawn_blocking(|| {
        (render_nodes(Path::new("/dev/dri"), Path::new("/sys/class/drm")), cdi_devices(&[Path::new("/etc/cdi"), Path::new("/var/run/cdi")]))
    });
    let ((nvidia, cuda, mut sources, notes), local) = tokio::join!(ask_nvidia(), local);
    let ((nodes, mut others), cdi) = local.unwrap_or_default();
    // NVIDIA's own entries are better than its render node's.
    if !nvidia.is_empty() {
        others.retain(|g| g.vendor != Vendor::Nvidia);
    }
    sources.push(Source { command: "ls /dev/dri".into(), output: nodes.join("\n") });
    if !cdi.is_empty() {
        sources.push(Source { command: "CDI specs in /etc/cdi and /var/run/cdi".into(), output: cdi.join("\n") });
    }
    let mut gpus = nvidia;
    gpus.extend(others);
    GpuHost { gpus, cuda, wsl_cuda: false, cdi, render_nodes: nodes, elapsed_ms: started.elapsed().as_millis() as u64, notes, sources }
}

#[cfg(target_os = "macos")]
async fn detect_here() -> GpuHost {
    let started = Instant::now();
    let sysctl = |name: &'static str| async move {
        cli::run(Path::new("/usr/sbin/sysctl"), &strings(&["-n", name]), Duration::from_secs(5)).await.ok().map(|s| s.trim().to_string())
    };
    let (brand, memory) = tokio::join!(sysctl("machdep.cpu.brand_string"), sysctl("hw.memsize"));
    let gpus = mac_gpu(brand.as_deref(), memory.as_deref().and_then(|m| m.parse().ok())).into_iter().collect();
    let sources = vec![Source { command: "sysctl -n machdep.cpu.brand_string".into(), output: brand.unwrap_or_default() }];
    GpuHost { gpus, elapsed_ms: started.elapsed().as_millis() as u64, sources, ..GpuHost::default() }
}

/// A Mac with Apple silicon has its GPU on the chip, sharing its memory. Intel Macs' GPUs vary, and
/// no engine there passes them to containers, so they aren't looked up.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn mac_gpu(brand: Option<&str>, memory: Option<u64>) -> Option<Gpu> {
    let chip = brand.filter(|b| b.starts_with("Apple "))?;
    Some(Gpu {
        id: "apple:0".into(),
        vendor: Vendor::Apple,
        name: format!("{chip} GPU"),
        memory_bytes: None,
        shared_bytes: memory,
        driver: None,
        integrated: true,
        index: None,
        uuid: None,
    })
}

/// Render nodes in `/dev/dri`, and a GPU for each from `/sys/class/drm/<node>/device`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn render_nodes(dev: &Path, sys: &Path) -> (Vec<String>, Vec<Gpu>) {
    let mut nodes: Vec<String> = std::fs::read_dir(dev)
        .map(|d| d.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).filter(|n| n.starts_with("renderD")).collect())
        .unwrap_or_default();
    nodes.sort();
    let gpus = nodes
        .iter()
        .filter_map(|node| {
            let device = sys.join(node).join("device");
            let read = |f: &str| std::fs::read_to_string(device.join(f)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let vendor = read("vendor").and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()).and_then(Vendor::from_pci)?;
            let driver = read("uevent").and_then(|u| u.lines().find_map(|l| l.strip_prefix("DRIVER=")).map(str::to_string));
            let vram = read("mem_info_vram_total").and_then(|m| m.parse::<u64>().ok()).filter(|m| *m > 0);
            let name = read("product_name")
                .or_else(|| read("label"))
                .unwrap_or_else(|| format!("{} GPU{}", vendor.name(), driver.as_deref().map(|d| format!(" ({d})")).unwrap_or_default()));
            Some(Gpu {
                id: format!("dri:{node}"),
                vendor,
                name,
                memory_bytes: vram,
                shared_bytes: None,
                driver,
                integrated: vendor == Vendor::Intel && vram.is_none(),
                index: None,
                uuid: None,
            })
        })
        .collect();
    (nodes.into_iter().map(|n| format!("/dev/dri/{n}")).collect(), gpus)
}

/// A CDI spec, as far as Quayside reads it.
#[derive(Deserialize)]
struct CdiSpec {
    kind: String,
    #[serde(default)]
    devices: Vec<CdiDevice>,
}

#[derive(Deserialize)]
struct CdiDevice {
    name: String,
}

/// The fully qualified device names a CDI spec declares: `nvidia.com/gpu=0`.
pub fn cdi_names(text: &str) -> Vec<String> {
    match oneyaml::from_str_with::<CdiSpec>(text, &oneyaml::Compat::serde_yaml()) {
        Ok(spec) if spec.kind.contains('/') => spec.devices.into_iter().filter(|d| !d.name.is_empty()).map(|d| format!("{}={}", spec.kind, d.name)).collect(),
        _ => Vec::new(),
    }
}

/// Every CDI device declared in the spec folders, in order, once each.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn cdi_devices(dirs: &[&Path]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "yaml" | "yml" | "json"))).collect()
            })
            .unwrap_or_default();
        files.sort();
        for file in files {
            // Specs are small; anything big isn't one.
            if std::fs::metadata(&file).map(|m| m.len() > 4 << 20).unwrap_or(true) {
                continue;
            }
            for name in std::fs::read_to_string(&file).map(|t| cdi_names(&t)).unwrap_or_default() {
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

static HOST: tokio::sync::OnceCell<GpuHost> = tokio::sync::OnceCell::const_new();

/// This computer's GPUs, found once per launch.
pub async fn host() -> GpuHost {
    HOST.get_or_init(detect).await.clone()
}

// ───────────── GPU use, for the Stats tab ─────────────

/// One GPU's readings at a moment.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GpuReading {
    pub index: u32,
    pub uuid: Option<String>,
    pub name: String,
    /// Percent of the time the GPU was busy, across everything that uses it.
    pub utilization: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f64>,
    pub power_w: Option<f64>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuSample {
    pub gpus: Vec<GpuReading>,
    /// Why there are no readings, when there aren't any.
    pub unavailable: Option<String>,
}

const SAMPLE_QUERY: &str = "index,uuid,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw";

/// `nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,
/// temperature.gpu,power.draw --format=csv,noheader,nounits`.
pub fn parse_sample(out: &str) -> Vec<GpuReading> {
    let mib = |v: &str| csv_value(v).and_then(|m| m.parse::<f64>().ok()).map(|m| (m * 1024.0 * 1024.0) as u64);
    let num = |v: &str| csv_value(v).and_then(|n| n.parse::<f64>().ok());
    out.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').map(str::trim).collect();
            if cols.len() < 8 {
                return None;
            }
            let index: u32 = cols[0].parse().ok()?;
            Some(GpuReading {
                index,
                uuid: csv_value(cols[1]),
                name: csv_value(cols[2]).unwrap_or_else(|| format!("GPU {index}")),
                utilization: num(cols[3]),
                memory_used_bytes: mib(cols[4]),
                memory_total_bytes: mib(cols[5]),
                temperature_c: num(cols[6]),
                power_w: num(cols[7]),
            })
        })
        .collect()
}

/// Whether a reading is one of `wanted`: an index, a UUID, or a CDI name ending in either.
pub fn wanted(reading: &GpuReading, wanted: &[String]) -> bool {
    wanted.iter().any(|w| {
        let id = w.rsplit_once('=').map_or(w.as_str(), |(_, id)| id);
        id == "all" || id == reading.index.to_string() || reading.uuid.as_deref() == Some(id)
    })
}

/// GPU use now, for the GPUs a container has (every GPU when `ids` is empty). Reads with
/// `nvidia-smi`, which only NVIDIA's driver has: one `nvidia-smi` follows the GPUs while something
/// asks (`Follower`), so a Stats tab asking every 2 seconds starts one process, not one a sample.
#[crate::telemetry::command]
pub async fn gpu_sample(ids: Vec<String>) -> EngineResult<GpuSample> {
    sample(&ids).await
}

pub async fn sample(ids: &[String]) -> EngineResult<GpuSample> {
    if ids.len() > 64 || ids.iter().any(|id| id.len() > 128 || id.starts_with('-') || id.chars().any(|c| c.is_control())) {
        return Err(EngineError::InvalidInput("Those aren't GPUs Quayside knows.".into()));
    }
    let Some(smi) = nvidia_smi() else {
        return Ok(GpuSample {
            gpus: Vec::new(),
            unavailable: Some("Quayside reads GPU use with nvidia-smi, which comes with NVIDIA's driver. This computer doesn't have it.".into()),
        });
    };
    let mut gpus = follower(smi).latest(FIRST_READING).await?;
    if !ids.is_empty() {
        gpus.retain(|g| wanted(g, ids));
    }
    Ok(GpuSample { gpus, unavailable: None })
}

// ───────────── GPU use, followed ─────────────

/// How often a followed `nvidia-smi` prints, as often as the Stats tab asks.
const FOLLOW_EVERY_MS: u64 = 2_000;
/// How long it runs on after the last ask: the Stats tab asks every 2 seconds while it shows, so
/// three missed asks mean it closed or the window was hidden.
const FOLLOW_IDLE: Duration = Duration::from_secs(6);
/// How long a reading counts as now: two periods and a second.
const READING_FRESH: Duration = Duration::from_millis(2 * FOLLOW_EVERY_MS + 1_000);
/// How long the first ask waits for the program's first reading.
const FIRST_READING: Duration = Duration::from_secs(5);

/// One long-running program that prints a reading of every GPU each period (`nvidia-smi
/// --query-gpu=… -lms 2000`), started by the first ask and stopped once nobody has asked for `idle`.
pub struct Follower {
    exe: PathBuf,
    args: Vec<String>,
    idle: Duration,
    inner: Arc<Mutex<Followed>>,
    arrived: Arc<tokio::sync::Notify>,
}

#[derive(Default)]
struct Followed {
    /// The latest reading of each GPU, by index, and when it arrived.
    readings: BTreeMap<u32, (Instant, GpuReading)>,
    asked: Option<Instant>,
    /// Asks waiting for a reading, which a program slow to start doesn't stop under.
    waiting: usize,
    running: bool,
    starts: u32,
    /// Why the program last stopped, when it failed.
    failed: Option<String>,
}

/// An ask waiting for a reading, counted while it waits, however it ends.
struct Waiting<'a>(&'a Mutex<Followed>);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut inner = self.0.lock_safe();
        inner.waiting = inner.waiting.saturating_sub(1);
        inner.asked = Some(Instant::now());
    }
}

impl Follower {
    pub fn new(exe: PathBuf, args: Vec<String>, idle: Duration) -> Self {
        Self { exe, args, idle, inner: Arc::default(), arrived: Arc::default() }
    }

    /// The latest reading of every GPU, starting the program when it isn't running and waiting up
    /// to `wait` for its first reading.
    pub async fn latest(&self, wait: Duration) -> EngineResult<Vec<GpuReading>> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let arrived = self.arrived.notified();
            tokio::pin!(arrived);
            arrived.as_mut().enable();
            {
                let mut inner = self.inner.lock_safe();
                inner.asked = Some(Instant::now());
                let fresh: Vec<GpuReading> = inner.readings.values().filter(|(at, _)| at.elapsed() < READING_FRESH).map(|(_, r)| r.clone()).collect();
                if !fresh.is_empty() {
                    return Ok(fresh);
                }
                if !inner.running {
                    // A run that failed says why once; the next ask starts the program again.
                    if let Some(reason) = inner.failed.take() {
                        return Err(EngineError::Command { message: "nvidia-smi stopped reading the GPUs.".into(), detail: Some(reason) });
                    }
                    inner.running = true;
                    inner.starts += 1;
                    self.spawn();
                }
                inner.waiting += 1;
            }
            let waiting = Waiting(&self.inner);
            let arrived = tokio::time::timeout_at(deadline, arrived).await.is_ok();
            drop(waiting);
            if !arrived {
                return Err(EngineError::Timeout(wait.as_secs()));
            }
            // The program prints a line a GPU, and the rest of a block follows the first at once.
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn spawn(&self) {
        let (exe, args, idle, inner, arrived) = (self.exe.clone(), self.args.clone(), self.idle, self.inner.clone(), self.arrived.clone());
        tokio::spawn(async move {
            let cancel = CancellationToken::new();
            let stop = cancel.clone();
            let result = crate::streams::stream_lines(&exe, &args, cancel, |signal| match signal {
                crate::streams::Signal::Line { stderr: false, text } => {
                    let now = Instant::now();
                    let read = parse_sample(&text);
                    if !read.is_empty() {
                        let mut inner = inner.lock_safe();
                        for reading in read {
                            inner.readings.insert(reading.index, (now, reading));
                        }
                        drop(inner);
                        arrived.notify_waiters();
                    }
                }
                crate::streams::Signal::Tick => {
                    let inner = inner.lock_safe();
                    if inner.waiting == 0 && inner.asked.is_none_or(|at| at.elapsed() > idle) {
                        stop.cancel();
                    }
                }
                _ => {}
            })
            .await;
            let mut inner = inner.lock_safe();
            inner.running = false;
            inner.readings.clear();
            inner.failed = match result {
                Ok(()) => Some("It exited.".into()),
                Err(EngineError::Cancelled) => None,
                Err(e) => Some(e.to_string()),
            };
            drop(inner);
            arrived.notify_waiters();
        });
    }

    #[cfg(test)]
    fn starts(&self) -> u32 {
        self.inner.lock_safe().starts
    }

    #[cfg(test)]
    fn running(&self) -> bool {
        self.inner.lock_safe().running
    }
}

static FOLLOWER: Mutex<Option<Arc<Follower>>> = Mutex::new(None);

/// The follower of this `nvidia-smi`.
fn follower(smi: PathBuf) -> Arc<Follower> {
    let mut slot = FOLLOWER.lock_safe();
    if let Some(follower) = slot.as_ref().filter(|f| f.exe == smi) {
        return follower.clone();
    }
    let args = vec![format!("--query-gpu={SAMPLE_QUERY}"), "--format=csv,noheader,nounits".to_string(), "-lms".to_string(), FOLLOW_EVERY_MS.to_string()];
    let follower = Arc::new(Follower::new(smi, args, FOLLOW_IDLE));
    *slot = Some(follower.clone());
    follower
}

// ───────────── Commands ─────────────

/// This computer's GPUs, as detection found them when Quayside started.
#[crate::telemetry::command]
pub async fn gpu_host() -> GpuHost {
    host().await
}

/// What an engine can do with this computer's GPUs. Kept for a minute unless `refresh`.
#[crate::telemetry::command]
pub async fn gpu_engine(state: State<'_, AppState>, engine: EngineKind, refresh: bool) -> EngineResult<EngineGpus> {
    if !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("{} doesn't run on this computer.", engine.display_name())));
    }
    if engine == EngineKind::WindowsContainers {
        crate::engine::windows::check_on()?;
    }
    Ok(engines::status(&state, engine, refresh).await)
}

/// Which of these containers have GPUs, and how they reach them.
#[crate::telemetry::command]
pub async fn containers_gpus(state: State<'_, AppState>, engine: EngineKind, ids: Vec<String>) -> EngineResult<Vec<ContainerGpus>> {
    if ids.len() > 2000 {
        return Err(EngineError::InvalidInput("Ask about fewer containers at a time.".into()));
    }
    state.backend_for(engine)?.container_gpus(&ids).await
}

/// Check GPU: finds the GPUs, says what the engine can do with them, then proves it. On NVIDIA
/// that runs `nvidia-smi` in a pinned CUDA image, pulled only when `allow_pull` says the user saw
/// its size; elsewhere it looks for WSL's DirectX 12 device where the engine runs, pulling nothing.
#[crate::telemetry::command]
pub async fn gpu_check(
    state: State<'_, AppState>,
    engine: EngineKind,
    allow_pull: bool,
    job_id: String,
    on_report: Channel<CheckReport>,
) -> EngineResult<CheckReport> {
    if !EngineKind::HERE.contains(&engine) {
        return Err(EngineError::Unsupported(format!("{} doesn't run on this computer.", engine.display_name())));
    }
    if engine == EngineKind::WindowsContainers {
        crate::engine::windows::check_on()?;
    }
    let token = state.start_job(&job_id)?;
    let status = engines::status(&state, engine, true).await;
    let backend = engines::backend(&state, engine, false).await.ok();
    let host = host().await;
    let result = check::run(backend.as_ref(), &host, &status, allow_pull, token, |report| drop(on_report.send(report.clone()))).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome(
        "gpu.checked",
        format_args!("Check GPU on {}", engine.display_name()),
        &[("quayside.engine", engine.display_name().into())],
        &result,
    );
    // A check may pull the image; the next status says so.
    engines::forget(engine);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for `nvidia-smi … -lms`: prints a reading of two GPUs every 200 ms until killed.
    /// On Windows it's PowerShell, whose first start on a busy runner can take a while.
    fn fake_smi() -> (PathBuf, Vec<String>) {
        let lines = ["0, GPU-aaaa, Fake RTX, 37, 2048, 24564, 51, 88.20", "1, GPU-bbbb, Fake RTX, 0, 0, 12288, 30, 12.00"];
        if cfg!(windows) {
            let script = format!(
                "while($true){{[Console]::Out.WriteLine('{}');[Console]::Out.WriteLine('{}');[Console]::Out.Flush();Start-Sleep -Milliseconds 200}}",
                lines[0], lines[1]
            );
            (
                PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
                vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script],
            )
        } else {
            (PathBuf::from("sh"), vec!["-c".into(), format!("while true; do printf '%s\\n%s\\n' '{}' '{}'; sleep 0.2; done", lines[0], lines[1])])
        }
    }

    #[tokio::test]
    async fn one_followed_program_answers_every_sample_until_nobody_asks() {
        let (exe, args) = fake_smi();
        let follower = Follower::new(exe, args, Duration::from_millis(1_500));
        let first = follower.latest(Duration::from_secs(120)).await.expect("the first reading");
        assert_eq!(first.iter().map(|g| (g.index, g.utilization)).collect::<Vec<_>>(), [(0, Some(37.0)), (1, Some(0.0))], "every GPU, in order");
        for _ in 0..5 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(follower.latest(Duration::from_secs(10)).await.unwrap().len(), 2);
        }
        assert_eq!(follower.starts(), 1, "six samples read one running program");

        let deadline = Instant::now() + Duration::from_secs(30);
        while follower.running() {
            assert!(Instant::now() < deadline, "the program outlived the last ask");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(follower.latest(Duration::from_secs(120)).await.unwrap().len(), 2, "asking again starts it again");
        assert_eq!(follower.starts(), 2);
    }

    #[test]
    fn nvidia_query_rows_become_gpus() {
        let out = "0, GPU-5d5a1b2c-3e4f-5a6b-7c8d-9e0f1a2b3c4d, NVIDIA GeForce RTX 4090, 24564, 581.57, 00000000:01:00.0\n1, GPU-aa11bb22-cc33-dd44-ee55-ff6677889900, NVIDIA GeForce RTX 3060, 12288, 581.57, 00000000:02:00.0\n";
        let gpus = parse_query(out);
        assert_eq!(gpus.len(), 2);
        assert_eq!(
            (gpus[0].index, gpus[0].uuid.as_deref(), gpus[0].name.as_str()),
            (Some(0), Some("GPU-5d5a1b2c-3e4f-5a6b-7c8d-9e0f1a2b3c4d"), "NVIDIA GeForce RTX 4090")
        );
        assert_eq!(gpus[0].memory_bytes, Some(24564 * 1024 * 1024));
        assert_eq!(gpus[1].driver.as_deref(), Some("581.57"));
        let odd = parse_query("0, [N/A], [N/A], [N/A], 470.57.02, 00000000:00:1E.0\ngarbage\n");
        assert_eq!((odd[0].id.as_str(), odd[0].name.as_str(), odd[0].memory_bytes), ("nvidia:0", "NVIDIA GPU 0", None));
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gpu").join(name)).unwrap()
    }

    #[test]
    fn the_table_header_gives_driver_and_cuda_versions() {
        // In WSL the header names the Windows driver, not the Linux build of nvidia-smi.
        assert_eq!(parse_header(&fixture("nvidia-smi-wsl.txt")), (Some("552.12".into()), Some("12.4".into())));
        assert_eq!(parse_header(&fixture("nvidia-smi-container.txt")), (Some("535.86.10".into()), Some("12.2".into())));
        assert_eq!(parse_header(&fixture("nvidia-smi-podman.txt")), (Some("535.183.01".into()), Some("12.2".into())));
        assert_eq!(parse_header("No devices were found"), (None, None));
    }

    #[test]
    fn nvidia_smi_list_reads_index_name_and_uuid() {
        let listed = parse_list(&fixture("nvidia-smi-L.txt"));
        assert_eq!(listed.len(), 8);
        assert_eq!(listed[0], (0, "NVIDIA A100-SXM4-40GB".to_string(), Some("GPU-4cf8db2d-06c0-7d70-1a51-e59b25b2c16c".to_string())));
        assert_eq!(listed[7].0, 7);
        let mig = parse_list("GPU 1: Tesla T4 (UUID: GPU-1234)\n  MIG 1g.5gb Device 0: (UUID: MIG-1)\n");
        assert_eq!(mig, [(1, "Tesla T4".to_string(), Some("GPU-1234".to_string()))], "MIG slices aren't GPUs of their own here");
    }

    #[test]
    fn values_nvidia_smi_cant_read_are_missing_not_zero() {
        let published = fixture("nvidia-smi-query-permissions.csv");
        let row: Vec<&str> = published.lines().nth(1).unwrap().split(',').collect();
        assert_eq!(csv_value(row[1]).as_deref(), Some("535.161.08"));
        assert_eq!(csv_value(row[3]), None, "[N/A]");
        assert_eq!(csv_value(row[5]), None, "[Insufficient Permissions]");
    }

    #[test]
    fn dxgi_and_nvidia_smi_merge_into_one_list() {
        let adapter = |vendor_id, name: &str, dedicated: u64| Adapter {
            vendor_id,
            device_id: 1,
            name: name.into(),
            dedicated,
            shared: 16 * GIB,
            driver: Some("32.0.31044.1004".into()),
            luid: format!("luid:{name}"),
        };
        let adapters = [
            adapter(0x1002, "AMD Radeon(TM) 860M Graphics", 512 << 20),
            adapter(0x10de, "NVIDIA GeForce RTX 4070 Laptop GPU", 8 * GIB),
            adapter(0x1414, "Microsoft Basic Render Driver", 0),
        ];
        let nvidia = parse_query("0, GPU-1, NVIDIA GeForce RTX 4070 Laptop GPU, 8188, 581.57, 00000000:01:00.0\n");
        let gpus = merge(&adapters, nvidia);
        assert_eq!(gpus.len(), 2, "Microsoft's adapters aren't GPUs");
        assert_eq!((gpus[0].vendor, gpus[0].integrated, gpus[0].memory_bytes), (Vendor::Amd, true, Some(512 << 20)));
        assert_eq!(
            (gpus[1].index, gpus[1].driver.as_deref(), gpus[1].integrated),
            (Some(0), Some("581.57"), false),
            "nvidia-smi's entry, with NVIDIA's driver version"
        );
        assert_eq!(merge(&adapters[..1], Vec::new())[0].driver.as_deref(), Some("32.0.31044.1004"));
    }

    #[test]
    fn dxgi_driver_versions_read_as_windows_shows_them() {
        assert_eq!(driver_version((32_i64 << 48) | (31044 << 16) | 1004), "32.0.31044.1004");
    }

    #[test]
    fn sentences_name_the_gpus() {
        let gpu = |name: &str| Gpu {
            id: name.into(),
            vendor: Vendor::Nvidia,
            name: name.into(),
            memory_bytes: None,
            shared_bytes: None,
            driver: None,
            integrated: false,
            index: None,
            uuid: None,
        };
        assert_eq!(GpuHost::named(&[gpu("NVIDIA GeForce RTX 4090")]), "the NVIDIA GeForce RTX 4090");
        assert_eq!(GpuHost::named(&[gpu("A"), gpu("B"), gpu("C")]), "the A, the B and the C");
        assert_eq!(GpuHost::named(&[]), "no GPU");
    }

    #[test]
    fn cdi_specs_name_their_devices() {
        assert_eq!(cdi_names(&fixture("docker-desktop-cdi.json")), ["docker.com/gpu=webgpu"]);
        assert_eq!(cdi_names(&fixture("cdi-nvidia-0.7.0.yaml")), ["nvidia.com/gpu=0"]);
        assert_eq!(cdi_names(&fixture("cdi-nvidia-gpu0.yaml")), ["nvidia.com/gpu=gpu0", "nvidia.com/gpu=all"]);
        assert_eq!(cdi_names(&fixture("cdi-nvidia-wsl.yaml")), ["nvidia.com/gpu=all"], "WSL's spec has one device, /dev/dxg");
        assert!(cdi_names("not: a spec").is_empty());
        assert!(cdi_names("kind: nogroup\ndevices: [{name: x}]").is_empty(), "a kind is vendor/class");
    }

    #[test]
    fn cdi_folders_are_read_in_order_once() {
        let dir = std::env::temp_dir().join(format!("quayside-cdi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("etc")).unwrap();
        std::fs::create_dir_all(dir.join("run")).unwrap();
        std::fs::write(dir.join("etc").join("nvidia.yaml"), fixture("cdi-nvidia-gpu0.yaml")).unwrap();
        std::fs::write(dir.join("etc").join("notes.txt"), "kind: x.com/y\ndevices: [{name: z}]\n").unwrap();
        std::fs::write(dir.join("run").join("docker-desktop.json"), fixture("docker-desktop-cdi.json")).unwrap();
        std::fs::write(dir.join("run").join("wsl.yaml"), fixture("cdi-nvidia-wsl.yaml")).unwrap();
        assert_eq!(
            cdi_devices(&[&dir.join("etc"), &dir.join("run"), &dir.join("missing")]),
            ["nvidia.com/gpu=gpu0", "nvidia.com/gpu=all", "docker.com/gpu=webgpu"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_nodes_name_their_gpus_from_sysfs() {
        let root = std::env::temp_dir().join(format!("quayside-dri-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dev, sys) = (root.join("dev"), root.join("sys"));
        std::fs::create_dir_all(&dev).unwrap();
        for (node, vendor, extra) in [("renderD128", "0x1002", Some(("product_name", "AMD Radeon RX 7800 XT"))), ("renderD129", "0x8086", None)] {
            std::fs::write(dev.join(node), "").unwrap();
            let device = sys.join(node).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
            std::fs::write(device.join("uevent"), format!("DRIVER={}\nPCI_SLOT_NAME=0000:03:00.0\n", if vendor == "0x1002" { "amdgpu" } else { "i915" }))
                .unwrap();
            if let Some((file, value)) = extra {
                std::fs::write(device.join(file), value).unwrap();
            }
        }
        std::fs::write(dev.join("card0"), "").unwrap();
        let (nodes, gpus) = render_nodes(&dev, &sys);
        assert_eq!(nodes, ["/dev/dri/renderD128", "/dev/dri/renderD129"]);
        assert_eq!((gpus[0].vendor, gpus[0].name.as_str()), (Vendor::Amd, "AMD Radeon RX 7800 XT"));
        assert_eq!((gpus[1].name.as_str(), gpus[1].integrated), ("Intel GPU (i915)", true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_mac_with_apple_silicon_has_a_gpu_on_its_chip() {
        let gpu = mac_gpu(Some("Apple M3 Pro"), Some(36 << 30)).unwrap();
        assert_eq!((gpu.name.as_str(), gpu.integrated, gpu.shared_bytes), ("Apple M3 Pro GPU", true, Some(36 << 30)));
        assert_eq!(mac_gpu(Some("Intel(R) Core(TM) i9-9980HK CPU @ 2.40GHz"), None), None);
    }

    #[test]
    fn samples_read_use_memory_and_unsupported_fields() {
        let out =
            "0, GPU-1, NVIDIA GeForce RTX 4090, 37, 6144, 24564, 61, 182.40\n1, GPU-2, NVIDIA GeForce RTX 3060, [N/A], 0, 12288, [N/A], [Not Supported]\n";
        let s = parse_sample(out);
        assert_eq!((s[0].utilization, s[0].memory_used_bytes, s[0].temperature_c, s[0].power_w), (Some(37.0), Some(6144 << 20), Some(61.0), Some(182.4)));
        assert_eq!((s[1].utilization, s[1].temperature_c, s[1].power_w), (None, None, None));
        let only = |ids: &[&str]| s.iter().filter(|g| wanted(g, &ids.iter().map(|i| i.to_string()).collect::<Vec<_>>())).map(|g| g.index).collect::<Vec<_>>();
        assert_eq!(only(&["1"]), [1]);
        assert_eq!(only(&["GPU-1"]), [0]);
        assert_eq!(only(&["nvidia.com/gpu=1"]), [1]);
        assert_eq!(only(&["nvidia.com/gpu=all"]), [0, 1]);
    }
}
