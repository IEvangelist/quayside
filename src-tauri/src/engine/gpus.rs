//! GPUs in run specs (docs/specs/w1-gpu.md): what `gpus` asks for, the flags each engine takes for
//! it, which containers have GPUs, and NVIDIA's toolkit errors in plain words. What this computer
//! has, and what each engine can do with it, is `crate::host::gpu`.
//!
//! Each engine passes GPUs its own way:
//!
//! - WSL Containers: `--gpus all`, which gives a container WSL's DirectX 12 device (`/dev/dxg`) and
//!   Direct3D 12 libraries on any GPU, and CUDA too where NVIDIA's driver put its WSL libraries.
//!   It takes all GPUs or none, and records the choice in its own metadata label.
//! - Docker Engine: device requests (`--gpus`), which NVIDIA's container toolkit serves, or CDI
//!   devices (`--device nvidia.com/gpu=0`). Without an NVIDIA GPU, a Docker Engine in WSL can still
//!   give containers DirectX 12 with `/dev/dxg` and WSL's libraries.
//! - Podman: CDI devices only.
//! - Apple Containers: none.

use std::{collections::HashMap, sync::Mutex};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::Value;

use super::{
    Backend, QUERY_TIMEOUT,
    cli::{self, operand},
    error::{EngineError, EngineResult},
    model::EngineKind,
    strings,
};
use crate::locks::LockExt;

/// What a container gets: no GPU, every GPU, a number of them, or the ones named (indexes,
/// NVIDIA UUIDs or CDI device names).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Gpus {
    #[default]
    None,
    All,
    Count(u32),
    Devices(Vec<String>),
}

impl Gpus {
    pub fn any(&self) -> bool {
        *self != Gpus::None
    }
}

/// Accepts what the run spec has sent over time: `true` (every GPU) and `false`, `"all"`, a
/// count, or a list.
impl<'de> Deserialize<'de> for Gpus {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Flag(bool),
            Count(u32),
            Word(String),
            List(Vec<String>),
        }
        Ok(match Option::<Raw>::deserialize(d)? {
            None | Some(Raw::Flag(false)) | Some(Raw::Count(0)) => Gpus::None,
            Some(Raw::Flag(true)) => Gpus::All,
            Some(Raw::Count(n)) => Gpus::Count(n),
            Some(Raw::Word(w)) => match w.trim() {
                "" | "none" => Gpus::None,
                "all" => Gpus::All,
                other => return Err(D::Error::custom(format!("GPUs are all, a number or a list, not {other}."))),
            },
            Some(Raw::List(list)) if list.is_empty() => Gpus::None,
            Some(Raw::List(list)) => Gpus::Devices(list),
        })
    }
}

impl Serialize for Gpus {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Gpus::None => s.serialize_none(),
            Gpus::All => s.serialize_str("all"),
            Gpus::Count(n) => s.serialize_u32(*n),
            Gpus::Devices(list) => list.serialize(s),
        }
    }
}

/// How a container reaches its GPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuDriver {
    /// NVIDIA's container toolkit, through device requests (`--gpus`).
    Nvidia,
    /// CDI devices, such as `nvidia.com/gpu=all`.
    Cdi,
    /// WSL's DirectX 12 device and Direct3D 12 libraries, for any GPU Windows has.
    Directx,
    /// Linux's `/dev/dri`, for VA-API, Vulkan and OpenGL.
    Dri,
}

/// WSL's DirectX 12 device, and the folder with its Direct3D 12 libraries (and NVIDIA's CUDA
/// libraries, when its driver put them there).
pub const DXG: &str = "/dev/dxg";
pub const WSL_LIBS: &str = "/usr/lib/wsl";
pub const DRI: &str = "/dev/dri";

pub const APPLE_REASON: &str = "Apple containers each run in their own VM, and Apple's Virtualization framework gives Linux VMs no GPU.";
pub const WSLC_ALL_OR_NONE: &str = "WSL Containers gives a container every GPU or none, so it can't take a list. Choose All.";
/// DirectX's GPU device class, which gives a process-isolated Windows container every GPU
/// Windows has (learn.microsoft.com/virtualization/windowscontainers/deploy-containers/gpu-acceleration).
pub const WINDOWS_GPU_CLASS: &str = "class/5B45201D-F2F2-4F3B-85BB-30FF1F953599";
pub const WINDOWS_ALL_OR_NONE: &str =
    "Windows containers reach every GPU through DirectX's device class, or none, so they can't take a list or a count. Choose All.";

/// A GPU index, NVIDIA UUID (`GPU-…`, `MIG-…`) or CDI device name (`nvidia.com/gpu=0`).
fn device_id(id: &str) -> EngineResult<String> {
    let id = operand(id, "GPU")?;
    let ok = id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || "._:/=-".contains(c));
    if ok { Ok(id) } else { Err(EngineError::InvalidInput(format!("“{id}” isn't a GPU index, UUID or CDI device name."))) }
}

fn cdi_name(id: &str) -> String {
    if id.contains('=') { id.to_string() } else { format!("nvidia.com/gpu={id}") }
}

/// The flags that give a container the GPUs `gpus` asks for on `kind`. `driver` picks how where
/// an engine has more than one way; unset is NVIDIA's on Docker Engine and CDI on Podman.
pub fn args(kind: EngineKind, gpus: &Gpus, driver: Option<GpuDriver>) -> EngineResult<Vec<String>> {
    if !gpus.any() {
        return Ok(Vec::new());
    }
    match kind {
        EngineKind::Apple => Err(EngineError::Unsupported(APPLE_REASON.into())),
        EngineKind::Wslc => match gpus {
            Gpus::Devices(_) => Err(EngineError::Unsupported(WSLC_ALL_OR_NONE.into())),
            _ => Ok(strings(&["--gpus", "all"])),
        },
        EngineKind::WindowsContainers => match gpus {
            Gpus::Devices(_) | Gpus::Count(_) => Err(EngineError::Unsupported(WINDOWS_ALL_OR_NONE.into())),
            _ => Ok(vec!["--device".into(), WINDOWS_GPU_CLASS.into()]),
        },
        EngineKind::Docker | EngineKind::Podman => {
            let fallback = if kind == EngineKind::Podman { GpuDriver::Cdi } else { GpuDriver::Nvidia };
            match driver.unwrap_or(fallback) {
                // Podman has no device requests: NVIDIA's GPUs reach it through CDI.
                GpuDriver::Nvidia if kind == EngineKind::Docker => nvidia_args(gpus),
                GpuDriver::Nvidia | GpuDriver::Cdi => cdi_args(gpus),
                GpuDriver::Directx => match gpus {
                    Gpus::Devices(_) => Err(EngineError::InvalidInput("DirectX 12 gives a container every GPU through one device, so choose All.".into())),
                    _ => Ok(vec!["--device".into(), DXG.into(), "--volume".into(), format!("{WSL_LIBS}:{WSL_LIBS}:ro")]),
                },
                GpuDriver::Dri => match gpus {
                    Gpus::Devices(_) => Err(EngineError::InvalidInput("/dev/dri gives a container every GPU it holds, so choose All.".into())),
                    _ => Ok(vec!["--device".into(), DRI.into()]),
                },
            }
        }
    }
}

fn nvidia_args(gpus: &Gpus) -> EngineResult<Vec<String>> {
    Ok(match gpus {
        Gpus::None => Vec::new(),
        Gpus::All => strings(&["--gpus", "all"]),
        Gpus::Count(n) => vec!["--gpus".into(), n.to_string()],
        Gpus::Devices(ids) => {
            let ids = ids.iter().map(|id| device_id(id)).collect::<EngineResult<Vec<_>>>()?;
            // CDI names go as devices; the rest as one device request.
            let (cdi, plain): (Vec<String>, Vec<String>) = ids.into_iter().partition(|id| id.contains('='));
            let mut out: Vec<String> = cdi.into_iter().flat_map(|id| ["--device".to_string(), id]).collect();
            match plain.len() {
                0 => {}
                // Docker reads the value as CSV, so a list needs quotes around it.
                1 => out.extend(["--gpus".into(), format!("device={}", plain[0])]),
                _ => out.extend(["--gpus".into(), format!("\"device={}\"", plain.join(","))]),
            }
            out
        }
    })
}

fn cdi_args(gpus: &Gpus) -> EngineResult<Vec<String>> {
    let names: Vec<String> = match gpus {
        Gpus::None => Vec::new(),
        Gpus::All => vec!["nvidia.com/gpu=all".into()],
        Gpus::Count(n) => (0..*n).map(|i| format!("nvidia.com/gpu={i}")).collect(),
        Gpus::Devices(ids) => ids.iter().map(|id| device_id(id).map(|id| cdi_name(&id))).collect::<EngineResult<_>>()?,
    };
    Ok(names.into_iter().flat_map(|n| ["--device".to_string(), n]).collect())
}

// ───────────── Which containers have GPUs ─────────────

/// A container that has GPUs, and how it reaches them. `driver` is unset on WSL Containers, which
/// gives DirectX 12, and CUDA where NVIDIA's driver allows.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContainerGpus {
    pub id: String,
    pub gpus: Gpus,
    pub driver: Option<GpuDriver>,
}

const METADATA_LABEL: &str = "com.microsoft.wsl.container.metadata=";
/// Bit 2 of the metadata's `Flags` is `--gpus all`; bit 1 is `--rm` (WSL Containers 3.1.0).
const WSLC_GPU_FLAG: u64 = 2;

/// Whether each container in `wslc list --format json` output was started with `--gpus all`, read
/// from the metadata label WSL Containers keeps on it. Its `inspect` doesn't say.
pub fn wslc_gpu_flags(list: &str) -> Vec<(String, bool)> {
    super::json_records(list)
        .into_iter()
        .filter_map(|r| {
            let id = super::field(&r, "ID")?;
            let labels = super::field(&r, "Labels").unwrap_or_default();
            Some((id, wslc_flags(&labels).is_some_and(|f| f & WSLC_GPU_FLAG != 0)))
        })
        .collect()
}

/// The `Flags` in a `Labels` string. The metadata is JSON with commas of its own, so it's read as
/// one JSON value rather than split on commas.
fn wslc_flags(labels: &str) -> Option<u64> {
    let start = labels.find(METADATA_LABEL)? + METADATA_LABEL.len();
    let value: Value = serde_json::Deserializer::from_str(&labels[start..]).into_iter::<Value>().next()?.ok()?;
    value.pointer("/V1/Flags")?.as_u64()
}

fn text_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty()).collect(),
        _ => Vec::new(),
    }
}

/// The GPUs a container's `inspect` says it has: Docker's device requests (`--gpus`, and CDI
/// devices, which Docker keeps as requests too); CDI devices as Podman records them, in the
/// command that created the container (its `Devices` list only has the device nodes they expand
/// to); then GPU device nodes (`/dev/nvidia0`, `/dev/dxg`, `/dev/dri`).
pub fn from_inspect(value: &Value) -> Option<(Gpus, Option<GpuDriver>)> {
    let host = value.get("HostConfig");
    for request in host.and_then(|h| h.get("DeviceRequests")).and_then(Value::as_array).into_iter().flatten() {
        let driver = request.get("Driver").and_then(Value::as_str).unwrap_or_default();
        let ids = text_list(request.get("DeviceIDs"));
        if driver == "cdi" && !ids.is_empty() {
            return Some((cdi_gpus(ids), Some(GpuDriver::Cdi)));
        }
        let gpu = driver == "nvidia"
            || request.get("Capabilities").and_then(Value::as_array).into_iter().flatten().any(|set| text_list(Some(set)).iter().any(|c| c == "gpu"));
        if !gpu {
            continue;
        }
        let count = request.get("Count").and_then(Value::as_i64).unwrap_or(0);
        let gpus = if !ids.is_empty() {
            Gpus::Devices(ids)
        } else if count > 0 {
            Gpus::Count(count.min(u32::MAX as i64) as u32)
        } else {
            Gpus::All
        };
        return Some((gpus, Some(GpuDriver::Nvidia)));
    }
    let paths: Vec<String> = host
        .and_then(|h| h.get("Devices"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| d.get("PathOnHost").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut cdi: Vec<String> = paths.iter().filter(|p| is_cdi_name(p)).cloned().collect();
    let command = text_list(value.pointer("/Config/CreateCommand"));
    for pair in command.windows(2) {
        let flag = pair[0].as_str();
        if matches!(flag, "--device" | "--gpus") && is_cdi_name(&pair[1]) {
            cdi.push(pair[1].clone());
        } else if flag == "--gpus" && pair[1] == "all" {
            cdi.push("nvidia.com/gpu=all".into());
        }
    }
    for arg in &command {
        if let Some(value) = arg.strip_prefix("--device=").or_else(|| arg.strip_prefix("--gpus="))
            && is_cdi_name(value)
        {
            cdi.push(value.to_string());
        }
    }
    if !cdi.is_empty() {
        return Some((cdi_gpus(cdi), Some(GpuDriver::Cdi)));
    }
    let nvidia: Vec<String> = paths
        .iter()
        .filter_map(|p| p.strip_prefix("/dev/nvidia"))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect();
    if !nvidia.is_empty() {
        return Some((Gpus::Devices(nvidia), Some(GpuDriver::Nvidia)));
    }
    if paths.iter().any(|p| p == DXG || p.eq_ignore_ascii_case(WINDOWS_GPU_CLASS) || p.eq_ignore_ascii_case(&WINDOWS_GPU_CLASS.replace("class/", "class://"))) {
        return Some((Gpus::All, Some(GpuDriver::Directx)));
    }
    if paths.iter().any(|p| p == DRI || p.starts_with("/dev/dri/")) {
        return Some((Gpus::All, Some(GpuDriver::Dri)));
    }
    None
}

/// `vendor.com/class=name`, as CDI names devices.
pub fn is_cdi_name(value: &str) -> bool {
    let Some((kind, name)) = value.split_once('=') else { return false };
    let Some((vendor, class)) = kind.split_once('/') else { return false };
    vendor.contains('.') && !class.is_empty() && !name.is_empty() && !value.starts_with('/')
}

fn cdi_gpus(mut ids: Vec<String>) -> Gpus {
    ids.dedup();
    if ids.len() == 1 && ids[0].ends_with("=all") { Gpus::All } else { Gpus::Devices(ids) }
}

/// What each container is known to have: `None` for a container without GPUs. A container's GPUs
/// can't change once it's created, so a container is inspected once.
type Known = HashMap<(EngineKind, String), Option<ContainerGpus>>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
const KNOWN_CAP: usize = 4096;

fn remember(kind: EngineKind, found: impl IntoIterator<Item = (String, Option<ContainerGpus>)>) {
    let mut known = KNOWN.lock_safe();
    let map = known.get_or_insert_with(HashMap::new);
    if map.len() > KNOWN_CAP {
        map.clear();
    }
    for (id, gpus) in found {
        map.insert((kind, id), gpus);
    }
}

fn known(kind: EngineKind, id: &str) -> Option<Option<ContainerGpus>> {
    KNOWN.lock_safe().as_ref().and_then(|m| m.get(&(kind, id.to_string())).cloned())
}

/// Records what a `wslc list` said, so the GPU chips need no call of their own.
pub fn note_wslc_list(list: &str) {
    remember(
        EngineKind::Wslc,
        wslc_gpu_flags(list).into_iter().map(|(id, gpu)| {
            let gpus = gpu.then(|| ContainerGpus { id: id.clone(), gpus: Gpus::All, driver: None });
            (id, gpus)
        }),
    );
}

fn container_id(id: &str) -> EngineResult<String> {
    let id = operand(id, "container")?;
    if id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        Ok(id)
    } else {
        Err(EngineError::InvalidInput(format!("“{id}” isn't a container name or ID.")))
    }
}

impl Backend {
    /// Which of these containers have GPUs. Each is looked at once: WSL Containers' from its list,
    /// the others with one `inspect` for every container not seen before.
    pub async fn container_gpus(&self, ids: &[String]) -> EngineResult<Vec<ContainerGpus>> {
        let ids: Vec<String> = ids.iter().map(|id| container_id(id)).collect::<EngineResult<_>>()?;
        let unknown: Vec<String> = ids.iter().filter(|id| known(self.kind, id).is_none()).cloned().collect();
        if !unknown.is_empty() {
            match self.kind {
                EngineKind::Wslc => {
                    let list = self.run(self.args_list(super::ObjectType::Container), QUERY_TIMEOUT).await?;
                    note_wslc_list(&list);
                }
                EngineKind::Apple => remember(self.kind, unknown.iter().map(|id| (id.clone(), None))),
                EngineKind::Docker | EngineKind::Podman | EngineKind::WindowsContainers => {
                    let mut args =
                        if self.kind == EngineKind::Podman { strings(&["container", "inspect"]) } else { strings(&["inspect", "--type", "container"]) };
                    args.extend(unknown.iter().cloned());
                    // A container removed in the meantime fails the command, which still prints the rest.
                    let out = cli::capture(&self.exe, &self.argv(args), QUERY_TIMEOUT).await?;
                    let items = match serde_json::from_str::<Value>(out.stdout.trim()) {
                        Ok(Value::Array(items)) => items,
                        _ if !out.success => return Err(cli::command_error(&out.stderr, &out.stdout)),
                        _ => Vec::new(),
                    };
                    let mut found = Vec::new();
                    for item in &items {
                        let Some(full) = item.get("Id").and_then(Value::as_str) else { continue };
                        let gpus = from_inspect(item).map(|(gpus, driver)| ContainerGpus { id: full.to_string(), gpus, driver });
                        for id in unknown.iter().filter(|id| {
                            full.starts_with(id.as_str()) || item.get("Name").and_then(Value::as_str).is_some_and(|n| n.trim_start_matches('/') == id.as_str())
                        }) {
                            found.push((id.clone(), gpus.clone().map(|g| ContainerGpus { id: id.clone(), ..g })));
                        }
                    }
                    remember(self.kind, found);
                }
            }
        }
        Ok(ids.iter().filter_map(|id| known(self.kind, id).flatten()).collect())
    }
}

// ───────────── NVIDIA's errors, in plain words ─────────────

/// A plain sentence for a failure NVIDIA's container toolkit or CDI caused, from the engine's
/// error output. `None` when the output isn't one of them.
pub fn explain_failure(output: &str) -> Option<String> {
    let lower = output.to_lowercase();
    if lower.contains("wsl environment detected but no adapters were found") {
        return Some("NVIDIA's container toolkit found no NVIDIA GPU in WSL, and Docker passes GPUs only through it. Give the container DirectX 12 instead (GPUs > All in Quayside's Run dialog does), or run it on WSL Containers.".into());
    }
    if lower.contains("could not select device driver") && lower.contains("capabilities: [[gpu]]") {
        return Some(
            "Docker has nothing to give GPUs with: install NVIDIA's container toolkit and restart Docker. Settings > Engines > GPUs lists the steps.".into(),
        );
    }
    if let Some(at) = lower.find("unsatisfied condition: cuda>=") {
        let wanted: String = lower[at + "unsatisfied condition: cuda>=".len()..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        return Some(format!(
            "This image needs CUDA {wanted} or later, which is newer than this computer's NVIDIA driver supports. Update the driver, or use an image built for an older CUDA."
        ));
    }
    if lower.contains("unresolvable cdi devices") {
        let device = output
            .split("unresolvable CDI devices")
            .nth(1)
            .map(|s| s.trim_matches(|c: char| c == ':' || c.is_whitespace()).lines().next().unwrap_or_default().to_string())
            .unwrap_or_default();
        let named = if device.is_empty() { String::new() } else { format!(" ({device})") };
        return Some(format!(
            "The engine has no CDI spec for that GPU{named}. Generate one with sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml; Settings > Engines > GPUs lists the steps."
        ));
    }
    if lower.contains("nvidia-container-cli") && lower.contains("driver not loaded") {
        return Some("NVIDIA's driver isn't loaded on this computer, so containers can't use its GPU. Install or repair the driver, then try again.".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(json: Value) -> Gpus {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn gpus_read_every_shape_the_run_spec_has_sent() {
        assert_eq!(spec(json!(true)), Gpus::All, "the old boolean");
        assert_eq!(spec(json!(false)), Gpus::None);
        assert_eq!(spec(Value::Null), Gpus::None);
        assert_eq!(spec(json!("all")), Gpus::All);
        assert_eq!(spec(json!(2)), Gpus::Count(2));
        assert_eq!(spec(json!(0)), Gpus::None);
        assert_eq!(spec(json!(["0", "GPU-5d5a"])), Gpus::Devices(vec!["0".into(), "GPU-5d5a".into()]));
        assert_eq!(spec(json!([])), Gpus::None);
        assert!(serde_json::from_value::<Gpus>(json!("some")).is_err());
        for gpus in [Gpus::None, Gpus::All, Gpus::Count(3), Gpus::Devices(vec!["1".into()])] {
            assert_eq!(spec(serde_json::to_value(&gpus).unwrap()), gpus, "round trip");
        }
    }

    #[test]
    fn each_engine_takes_gpus_its_own_way() {
        use EngineKind::*;
        let all = Gpus::All;
        let two = Gpus::Devices(vec!["0".into(), "2".into()]);
        assert_eq!(args(Wslc, &all, None).unwrap(), ["--gpus", "all"]);
        assert_eq!(args(Wslc, &Gpus::Count(1), None).unwrap(), ["--gpus", "all"], "WSL Containers gives every GPU");
        assert!(matches!(args(Wslc, &two, None), Err(EngineError::Unsupported(_))));
        assert_eq!(args(Docker, &all, None).unwrap(), ["--gpus", "all"]);
        assert_eq!(args(Docker, &Gpus::Count(2), None).unwrap(), ["--gpus", "2"]);
        assert_eq!(args(Docker, &Gpus::Devices(vec!["1".into()]), None).unwrap(), ["--gpus", "device=1"]);
        assert_eq!(args(Docker, &two, None).unwrap(), ["--gpus", "\"device=0,2\""], "quoted, since Docker reads it as CSV");
        assert_eq!(args(Docker, &all, Some(GpuDriver::Cdi)).unwrap(), ["--device", "nvidia.com/gpu=all"]);
        assert_eq!(args(Docker, &Gpus::Devices(vec!["docker.com/gpu=webgpu".into()]), None).unwrap(), ["--device", "docker.com/gpu=webgpu"]);
        assert_eq!(args(Docker, &all, Some(GpuDriver::Directx)).unwrap(), ["--device", "/dev/dxg", "--volume", "/usr/lib/wsl:/usr/lib/wsl:ro"]);
        assert_eq!(args(Docker, &all, Some(GpuDriver::Dri)).unwrap(), ["--device", "/dev/dri"]);
        assert_eq!(args(Podman, &all, None).unwrap(), ["--device", "nvidia.com/gpu=all"]);
        assert_eq!(args(Podman, &all, Some(GpuDriver::Nvidia)).unwrap(), ["--device", "nvidia.com/gpu=all"], "Podman has no --gpus");
        assert_eq!(args(Podman, &two, None).unwrap(), ["--device", "nvidia.com/gpu=0", "--device", "nvidia.com/gpu=2"]);
        assert_eq!(args(Podman, &Gpus::Count(2), None).unwrap(), ["--device", "nvidia.com/gpu=0", "--device", "nvidia.com/gpu=1"]);
        assert_eq!(args(Podman, &all, Some(GpuDriver::Directx)).unwrap(), ["--device", "/dev/dxg", "--volume", "/usr/lib/wsl:/usr/lib/wsl:ro"]);
        assert!(matches!(args(Apple, &all, None), Err(EngineError::Unsupported(r)) if r == APPLE_REASON));
        assert!(args(Apple, &Gpus::None, None).unwrap().is_empty(), "no GPUs asks nothing of any engine");
    }

    #[test]
    fn gpu_names_are_checked_before_they_reach_a_flag() {
        for bad in ["--privileged", "0,1", "\"0\"", "a b", "0;rm", ""] {
            assert!(args(EngineKind::Docker, &Gpus::Devices(vec![bad.into()]), None).is_err(), "{bad}");
            assert!(args(EngineKind::Podman, &Gpus::Devices(vec![bad.into()]), None).is_err(), "{bad}");
        }
        assert!(args(EngineKind::Docker, &Gpus::Devices(vec!["GPU-5d5a1b2c-0000-1111-2222-333344445555".into()]), None).is_ok());
        assert!(args(EngineKind::Docker, &Gpus::Devices(vec!["0".into()]), Some(GpuDriver::Directx)).is_err(), "DirectX can't pick one GPU");
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gpu").join(name)).unwrap()
    }

    #[test]
    fn wsl_containers_marks_gpu_containers_in_its_metadata() {
        // wslc list on WSL Containers 3.1.0: one container started with --gpus all, one without.
        let flags = wslc_gpu_flags(&fixture("wslc-list-gpus.json"));
        assert_eq!(
            flags,
            [
                ("81f6a595e0cd0f97aa08e50e84a105022065b879de7b595dacd6bd55ec7dd612".to_string(), false),
                ("8852b7977dd548ac22e0fb93460e5897e777fb709bf3d3759d21ebe99c7a3f16".to_string(), true)
            ]
        );
        assert_eq!(
            wslc_flags(r#"com.microsoft.wsl.container.metadata={"V1":{"Flags":3}},com.docker.compose.project=lab"#),
            Some(3),
            "--gpus all with --rm, then more labels"
        );
        assert_eq!(wslc_flags("com.docker.compose.project=shop"), None);
        // Its inspect says nothing about GPUs, so the list is the only place to read them.
        let inspect: Value = serde_json::from_str(&fixture("wslc-inspect-gpus.json")).unwrap();
        assert_eq!(from_inspect(&inspect[0]), None);
    }

    #[test]
    fn docker_inspect_says_which_containers_have_gpus() {
        // HostConfig from docker inspect on Docker Desktop 29.10.2.
        let shapes: Value = serde_json::from_str(&fixture("docker-inspect-gpus.json")).unwrap();
        let read = |name: &str| from_inspect(&json!({ "Id": "abc", "HostConfig": shapes[name] }));
        assert_eq!(read("gpus-all"), Some((Gpus::All, Some(GpuDriver::Nvidia))));
        assert_eq!(read("gpus-device-0-1"), Some((Gpus::Devices(vec!["0".into(), "1".into()]), Some(GpuDriver::Nvidia))));
        assert_eq!(read("gpus-2"), Some((Gpus::Count(2), Some(GpuDriver::Nvidia))));
        assert_eq!(read("cdi-webgpu"), Some((Gpus::Devices(vec!["docker.com/gpu=webgpu".into()]), Some(GpuDriver::Cdi))));
        assert_eq!(read("dxg"), Some((Gpus::All, Some(GpuDriver::Directx))));
        let usb = json!({ "HostConfig": { "Devices": [{"PathOnHost":"/dev/ttyUSB0","PathInContainer":"/dev/ttyUSB0","CgroupPermissions":"rwm"}] } });
        assert_eq!(from_inspect(&usb), None, "other devices aren't GPUs");
    }

    #[test]
    fn podman_cdi_devices_come_from_the_command_that_made_the_container() {
        // Podman lists the device nodes a CDI device expands to, /dev/dri included; the CDI name
        // is only in CreateCommand.
        let inspect: Value = serde_json::from_str(&fixture("podman-inspect-cdi.json")).unwrap();
        assert_eq!(from_inspect(&inspect), Some((Gpus::All, Some(GpuDriver::Cdi))));
        let mut nodes = inspect.clone();
        nodes["Config"]["CreateCommand"] = json!(["podman", "run", "--device", "/dev/nvidia0"]);
        assert_eq!(from_inspect(&nodes), Some((Gpus::Devices(vec!["0".into()]), Some(GpuDriver::Nvidia))), "NVIDIA's nodes before /dev/dri");
        let command = json!({ "HostConfig": { "Devices": [] }, "Config": { "CreateCommand": ["podman", "run", "-d", "--device", "nvidia.com/gpu=0", "--device=nvidia.com/gpu=1", "ollama/ollama"] } });
        assert_eq!(from_inspect(&command), Some((Gpus::Devices(vec!["nvidia.com/gpu=0".into(), "nvidia.com/gpu=1".into()]), Some(GpuDriver::Cdi))));
        assert!(is_cdi_name("nvidia.com/gpu=GPU-5d5a") && is_cdi_name("amd.com/gpu=all"));
        assert!(!is_cdi_name("/dev/dri") && !is_cdi_name("gpu=all") && !is_cdi_name("nvidia.com/=0") && !is_cdi_name("a=b"));
    }

    #[test]
    fn nvidia_toolkit_failures_read_as_plain_sentences() {
        // Docker Desktop 29.10.2 on a PC whose only GPU is an AMD Radeon 860M, given --gpus all.
        let amd = explain_failure(&fixture("docker-desktop-gpus-amd.txt")).unwrap();
        assert!(amd.starts_with("NVIDIA's container toolkit found no NVIDIA GPU in WSL"), "{amd}");
        let published = fixture("errors.txt");
        let lines: Vec<&str> = published.lines().collect();
        assert!(explain_failure(lines[0]).unwrap().starts_with("This image needs CUDA 12.8 or later"));
        assert!(explain_failure(lines[1]).unwrap().starts_with("Docker has nothing to give GPUs with"));
        assert!(explain_failure(lines[2]).unwrap().contains("(nvidia.com/gpu=all)"));
        assert!(explain_failure(lines[3]).unwrap().starts_with("NVIDIA's container toolkit found no NVIDIA GPU in WSL"));
        assert_eq!(explain_failure("Error: No such image: nginx"), None);
        // And the engine's error says it, with the toolkit's own words kept as the detail.
        let EngineError::Command { message, detail } = cli::command_error(&fixture("docker-desktop-gpus-amd.txt"), "") else { panic!("a command error") };
        assert!(message.starts_with("NVIDIA's container toolkit") && detail.unwrap().contains("no adapters were found"));
    }
}
