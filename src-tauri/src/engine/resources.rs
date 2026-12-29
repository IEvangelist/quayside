//! Engine resources and restart. WSL Containers reads `%LOCALAPPDATA%\wslc\settings.yaml` when its
//! session starts; Podman sizes its machine with `podman machine set`; Docker Engine's resources
//! belong to whatever hosts it, so Quayside only reports them.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
    error::{EngineError, EngineResult},
    model::EngineKind,
    strings,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceValues {
    /// `None` means the engine's default.
    pub cpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub idle_seconds: Option<u32>,
    /// Publish ports on every network interface instead of only this computer.
    pub expose_ports: Option<bool>,
    /// Podman: run containers as root inside the machine, which memory and CPU limits need on WSL.
    #[serde(default)]
    pub rootful: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineResources {
    pub editable: bool,
    pub reason: Option<String>,
    /// Which fields this engine supports.
    pub fields: Vec<&'static str>,
    pub values: ResourceValues,
    pub host_cpus: u32,
    pub host_memory_bytes: Option<u64>,
    pub location: Option<String>,
    /// Where Docker API clients can reach this engine (`DOCKER_HOST`), when it serves that API.
    pub api_endpoint: Option<String>,
}

const KEYS: [&str; 5] = ["cpuCount", "memorySize", "maxStorageSize", "idleTimeout", "defaultBindingAddress"];

fn wslc_settings_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("wslc").join("settings.yaml"))
}

/// `8GB` → bytes (binary units, as WSL Containers documents).
pub fn parse_wslc_size(value: &str) -> Option<u64> {
    let v = value.trim().to_ascii_uppercase();
    let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: u64 = digits.parse().ok()?;
    let unit = v[digits.len()..].trim().trim_end_matches('B');
    let shift = match unit {
        "" => 0,
        "K" => 10,
        "M" => 20,
        "G" => 30,
        "T" => 40,
        "P" => 50,
        _ => return None,
    };
    n.checked_mul(1u64 << shift)
}

fn format_wslc_size(bytes: u64) -> String {
    const GB: u64 = 1 << 30;
    const MB: u64 = 1 << 20;
    if bytes.is_multiple_of(GB) { format!("{}GB", bytes / GB) } else { format!("{}MB", bytes.div_ceil(MB)) }
}

/// Reads the `session:` block of a settings file; `default` and missing keys mean "engine default".
pub fn read_wslc_settings(text: &str) -> ResourceValues {
    let mut values = ResourceValues::default();
    let mut in_session = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            in_session = trimmed.trim_end_matches(':') == "session";
            continue;
        }
        if !in_session {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else { continue };
        let value = value.split('#').next().unwrap_or_default().trim().trim_matches('"');
        if value.eq_ignore_ascii_case("default") {
            continue;
        }
        match key.trim() {
            "cpuCount" => values.cpus = value.parse().ok(),
            "memorySize" => values.memory_bytes = parse_wslc_size(value),
            "maxStorageSize" => values.disk_bytes = parse_wslc_size(value),
            "idleTimeout" => values.idle_seconds = value.parse().ok(),
            "defaultBindingAddress" => values.expose_ports = Some(value == "0.0.0.0"),
            _ => {}
        }
    }
    values
}

/// Rewrites only the settings Quayside manages, keeping comments and every other setting in place.
pub fn write_wslc_settings(existing: &str, values: &ResourceValues) -> String {
    let managed: Vec<String> = [
        values.cpus.map(|c| format!("  cpuCount: {c}")),
        values.memory_bytes.map(|b| format!("  memorySize: {}", format_wslc_size(b))),
        values.disk_bytes.map(|b| format!("  maxStorageSize: {}", format_wslc_size(b))),
        values.idle_seconds.map(|s| format!("  idleTimeout: {s}")),
        values.expose_ports.map(|e| format!("  defaultBindingAddress: {}", if e { "0.0.0.0" } else { "127.0.0.1" })),
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut out: Vec<String> = Vec::new();
    let mut in_session = false;
    let mut found_session = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !trimmed.is_empty() && !trimmed.starts_with('#') {
            in_session = trimmed.trim_end_matches(':') == "session";
            out.push(line.to_string());
            if in_session {
                found_session = true;
                out.extend(managed.iter().cloned());
            }
            continue;
        }
        let is_managed = in_session && !trimmed.starts_with('#') && trimmed.split_once(':').is_some_and(|(k, _)| KEYS.contains(&k.trim()));
        if !is_managed {
            out.push(line.to_string());
        }
    }
    if !found_session && !managed.is_empty() {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push("session:".into());
        out.extend(managed);
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// `session.storagePath` from WSL Containers' settings: the folder its session disks live under.
pub fn read_wslc_storage_path(text: &str) -> Option<String> {
    let mut in_session = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            in_session = trimmed.trim_end_matches(':') == "session";
            continue;
        }
        if in_session && let Some(("storagePath", value)) = trimmed.split_once(':').map(|(k, v)| (k.trim(), v)) {
            let value = value.split(" #").next().unwrap_or_default().trim();
            let value = match value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
                Some(quoted) => quoted.replace("''", "'"),
                None => value.trim_matches('"').to_string(),
            };
            return (!value.is_empty() && !value.eq_ignore_ascii_case("default")).then_some(value);
        }
    }
    None
}

/// Sets (or, with `None`, removes) `session.storagePath`, keeping everything else in the file. The
/// path is single-quoted: in a double-quoted YAML string, `\` starts an escape, and WSL Containers
/// can't read `"D:\WSLC"`.
pub fn write_wslc_storage_path(existing: &str, path: Option<&str>) -> String {
    let line = path.map(|p| format!("  storagePath: '{}'", p.replace('\'', "''")));
    let mut out: Vec<String> = Vec::new();
    let mut in_session = false;
    let mut found_session = false;
    for l in existing.lines() {
        let trimmed = l.trim();
        if !l.starts_with(' ') && !trimmed.is_empty() && !trimmed.starts_with('#') {
            in_session = trimmed.trim_end_matches(':') == "session";
            out.push(l.to_string());
            if in_session {
                found_session = true;
                out.extend(line.clone());
            }
            continue;
        }
        let is_path = in_session && trimmed.split_once(':').is_some_and(|(k, _)| k.trim() == "storagePath");
        if !is_path {
            out.push(l.to_string());
        }
    }
    if !found_session && let Some(line) = line {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push("session:".into());
        out.push(line);
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

const NATIVE_PODMAN: &str = "Podman runs containers directly on this computer, so they share its CPUs and memory. Limit a container in its own settings.";

pub fn wslc_settings_file() -> Option<PathBuf> {
    wslc_settings_path()
}

pub(crate) fn host_memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: `status` is a valid, correctly sized MEMORYSTATUSEX.
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            return Some(status.ullTotalPhys);
        }
        None
    }
    #[cfg(unix)]
    {
        // SAFETY: sysconf only reads system configuration.
        let (pages, size) = unsafe { (libc::sysconf(libc::_SC_PHYS_PAGES), libc::sysconf(libc::_SC_PAGESIZE)) };
        (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

fn host_cpus() -> u32 {
    std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1)
}

/// The machine's Docker-compatible API pipe from `podman machine inspect`, as a `DOCKER_HOST` URL.
pub fn podman_api_endpoint(machine: &serde_json::Value) -> Option<String> {
    let pipe = machine.pointer("/ConnectionInfo/PodmanPipe/Path").and_then(|v| v.as_str()).filter(|p| !p.is_empty())?;
    Some(format!("npipe://{}", pipe.replace('\\', "/")))
}

impl Backend {
    pub async fn resources(&self) -> EngineResult<EngineResources> {
        let base = EngineResources {
            editable: false,
            reason: None,
            fields: Vec::new(),
            values: ResourceValues::default(),
            host_cpus: host_cpus(),
            host_memory_bytes: host_memory(),
            location: None,
            api_endpoint: None,
        };
        if let Some(place) = self.remote() {
            return Ok(EngineResources { reason: Some(format!("{} gets its CPU and memory from {}, so they're set there.", place.name, place.host)), ..base });
        }
        match self.kind {
            EngineKind::Wslc => {
                let path = wslc_settings_path();
                let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
                Ok(EngineResources {
                    editable: path.is_some(),
                    fields: vec!["cpus", "memory", "disk", "idle", "exposePorts"],
                    values: read_wslc_settings(&text),
                    location: path.map(|p| p.to_string_lossy().into_owned()),
                    ..base
                })
            }
            EngineKind::Podman if super::podman::NATIVE => Ok(EngineResources { reason: Some(NATIVE_PODMAN.into()), ..base }),
            EngineKind::Podman => {
                let out = self.run(strings(&["machine", "inspect"]), QUERY_TIMEOUT).await?;
                let value: serde_json::Value = serde_json::from_str(out.trim()).unwrap_or_default();
                let machine = value.get(0).cloned().unwrap_or(value);
                let resources = machine.get("Resources").cloned().unwrap_or_default();
                Ok(EngineResources {
                    editable: true,
                    fields: vec!["cpus", "memory", "disk", "rootful"],
                    values: ResourceValues {
                        cpus: resources.get("CPUs").and_then(|v| v.as_u64()).map(|v| v as u32),
                        memory_bytes: resources.get("Memory").and_then(|v| v.as_u64()).map(|mb| mb * 1024 * 1024),
                        disk_bytes: resources.get("DiskSize").and_then(|v| v.as_u64()).map(|gb| gb << 30),
                        rootful: machine.get("Rootful").and_then(|v| v.as_bool()),
                        ..Default::default()
                    },
                    location: machine.get("Name").and_then(|v| v.as_str()).map(|n| format!("Podman machine {n}")),
                    api_endpoint: podman_api_endpoint(&machine),
                    ..base
                })
            }
            EngineKind::Docker => Ok(EngineResources {
                reason: Some(if !self.in_wsl() {
                    "This Docker Engine runs elsewhere, so its CPU and memory are set where it's hosted.".into()
                } else {
                    "Docker Engine shares its WSL distro's resources. Set them in .wslconfig, which applies to every WSL distro.".into()
                }),
                ..base
            }),
            EngineKind::Apple => Ok(EngineResources {
                reason: Some("Each Apple container runs in its own VM, sized when the container is created. Give it CPUs and memory there.".into()),
                ..base
            }),
            EngineKind::WindowsContainers => Ok(EngineResources {
                reason: Some(WINDOWS_SHARES.into()),
                location: Some(super::windows::data_root().display().to_string()),
                api_endpoint: Some(crate::dockerapi::docker_host(super::windows::PIPE)),
                ..base
            }),
        }
    }

    pub async fn set_resources(&self, values: &ResourceValues) -> EngineResult<()> {
        if values.cpus == Some(0) || values.cpus.is_some_and(|c| c > host_cpus()) {
            return Err(EngineError::InvalidInput(format!("Choose between 1 and {} CPUs.", host_cpus())));
        }
        if values.memory_bytes.is_some_and(|m| m < 1 << 30) {
            return Err(EngineError::InvalidInput("Give the engine at least 1 GB of memory.".into()));
        }
        if values.idle_seconds == Some(0) {
            return Err(EngineError::InvalidInput("The idle timeout must be at least 1 second.".into()));
        }
        if let Some(refused) = super::remote::refusal(self, "engine.resources") {
            return Err(refused);
        }
        match self.kind {
            EngineKind::Wslc => {
                let path = wslc_settings_path().ok_or_else(|| EngineError::Io("Couldn't find your local app data folder.".into()))?;
                // Only a missing file starts empty; any other read failure must not wipe the user's settings.
                let existing = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => return Err(EngineError::Io(format!("Couldn't read {}: {e}", path.display()))),
                };
                crate::persist::write_atomic(&path, write_wslc_settings(&existing, values).as_bytes())?;
                Ok(())
            }
            EngineKind::Podman if super::podman::NATIVE => Err(EngineError::Unsupported(NATIVE_PODMAN.into())),
            EngineKind::Podman => {
                // A machine's size can only change while it's stopped.
                let _ = self.run(strings(&["machine", "stop"]), ACTION_TIMEOUT).await;
                let mut args = strings(&["machine", "set"]);
                if let Some(c) = values.cpus {
                    args.extend(["--cpus".into(), c.to_string()]);
                }
                if let Some(m) = values.memory_bytes {
                    args.extend(["--memory".into(), (m / (1024 * 1024)).to_string()]);
                }
                if let Some(d) = values.disk_bytes {
                    args.extend(["--disk-size".into(), (d >> 30).to_string()]);
                }
                if let Some(r) = values.rootful {
                    args.push(format!("--rootful={r}"));
                }
                let result = self.run(args, ACTION_TIMEOUT).await.map(drop);
                self.run(strings(&["machine", "start"]), ACTION_TIMEOUT).await?;
                result
            }
            EngineKind::Docker => Err(EngineError::Unsupported("Docker Engine's resources are set where it's hosted.".into())),
            EngineKind::Apple => Err(EngineError::Unsupported("Each Apple container gets its CPUs and memory when it's created.".into())),
            EngineKind::WindowsContainers => Err(EngineError::Unsupported(WINDOWS_SHARES.into())),
        }
    }

    /// Restarts the engine's VM or service and returns once it answers again. Running containers
    /// stop; ones with a restart policy come back.
    pub async fn restart_engine(&self) -> EngineResult<()> {
        self.stop_and_start().await?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut retried = false;
        loop {
            match self.containers().await {
                Ok(_) => return Ok(()),
                // A session caught mid-start can wedge; one more restart clears it.
                Err(EngineError::SessionStuck) if !retried => {
                    retried = true;
                    self.stop_and_start().await?;
                }
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(750)).await,
            }
        }
    }

    async fn stop_and_start(&self) -> EngineResult<()> {
        if let Some(refused) = super::remote::refusal(self, "engine.restart") {
            return Err(refused);
        }
        match self.kind {
            EngineKind::Wslc => self.run(strings(&["system", "session", "terminate"]), ACTION_TIMEOUT).await.map(drop),
            EngineKind::Podman if super::podman::NATIVE => Err(EngineError::Unsupported("Podman runs containers itself here, without a service or machine to restart.".into())),
            EngineKind::Podman => {
                let _ = self.run(strings(&["machine", "stop"]), ACTION_TIMEOUT).await;
                self.run(strings(&["machine", "start"]), ACTION_TIMEOUT).await.map(drop)
            }
            EngineKind::Docker if self.in_wsl() => {
                // Docker inside a WSL distro: restart the service as root with whichever init the distro uses.
                let distro = self.prefix.get(1).cloned().unwrap_or_default();
                let args = vec![
                    "-d".into(),
                    distro,
                    "-u".into(),
                    "root".into(),
                    "--exec".into(),
                    "sh".into(),
                    "-c".into(),
                    "systemctl restart docker 2>/dev/null || service docker restart".into(),
                ];
                super::cli::run(&self.exe, &args, ACTION_TIMEOUT).await.map(drop)
            }
            EngineKind::Docker => Err(EngineError::Unsupported("This Docker Engine runs elsewhere; restart it where it's hosted.".into())),
            EngineKind::Apple => super::apple::restart().await,
            EngineKind::WindowsContainers => super::windows::restart().await,
        }
    }
}

/// Why Windows containers have no engine resources to set.
const WINDOWS_SHARES: &str = "Windows containers share this PC's CPUs and memory, with no VM to size. Limit each container instead; with Hyper-V isolation, a container's limits size its own small VM.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podmans_api_pipe_reads_as_docker_host() {
        let machine: serde_json::Value = serde_json::from_str(r#"{"ConnectionInfo":{"PodmanPipe":{"Path":"\\\\.\\pipe\\podman-machine-default"}}}"#).unwrap();
        assert_eq!(podman_api_endpoint(&machine).as_deref(), Some("npipe:////./pipe/podman-machine-default"));
        assert_eq!(podman_api_endpoint(&serde_json::json!({})), None);
    }

    #[test]
    fn storage_path_is_read_and_written_in_place() {
        let text = "# mine\nsession:\n  cpuCount: 4\n  storagePath: \"D:\\data\" # moved\n";
        assert_eq!(read_wslc_storage_path(text).as_deref(), Some(r"D:\data"));
        let moved = write_wslc_storage_path(text, Some(r"E:\wslc"));
        assert_eq!(moved, "# mine\nsession:\n  storagePath: 'E:\\wslc'\n  cpuCount: 4\n");
        assert_eq!(read_wslc_storage_path(&moved).as_deref(), Some(r"E:\wslc"));
        assert_eq!(read_wslc_storage_path(&write_wslc_storage_path(&moved, None)), None);
        assert_eq!(write_wslc_storage_path("", Some(r"E:\w")), "session:\n  storagePath: 'E:\\w'\n");
        assert_eq!(read_wslc_storage_path(&write_wslc_storage_path("", Some(r"E:\it's"))).as_deref(), Some(r"E:\it's"));
        let yaml: oneyaml::Value = oneyaml::from_str(&moved).unwrap();
        assert_eq!(yaml["session"]["storagePath"].as_str(), Some(r"E:\wslc"), "WSL Containers reads it as written");
        assert_eq!(read_wslc_settings(&moved).cpus, Some(4), "other settings stay");
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(parse_wslc_size("8GB"), Some(8 << 30));
        assert_eq!(parse_wslc_size("512m"), Some(512 << 20));
        assert_eq!(parse_wslc_size("1T"), Some(1 << 40));
        assert_eq!(parse_wslc_size("lots"), None);
        assert_eq!(format_wslc_size(8 << 30), "8GB");
        assert_eq!(format_wslc_size(1536 << 20), "1536MB");
    }

    #[test]
    fn reads_session_settings_and_ignores_defaults() {
        let text = "session:\n  # cpuCount: default\n  cpuCount: 4\n  memorySize: 8GB\n  idleTimeout: default\n  defaultBindingAddress: 0.0.0.0\ncredentialStore: wincred\n";
        let v = read_wslc_settings(text);
        assert_eq!(v.cpus, Some(4));
        assert_eq!(v.memory_bytes, Some(8 << 30));
        assert_eq!(v.idle_seconds, None);
        assert_eq!(v.expose_ports, Some(true));
    }

    #[test]
    fn writes_only_managed_keys_and_keeps_everything_else() {
        let existing = "# my settings\nsession:\n  # cpuCount: default\n  cpuCount: 2\n  storagePath: D:\\data\n  hostLoopback: host.wslc.internal\ncredentialStore: file\n";
        let out = write_wslc_settings(existing, &ResourceValues { cpus: Some(6), memory_bytes: Some(4 << 30), ..Default::default() });
        assert!(out.contains("  cpuCount: 6\n"));
        assert!(!out.contains("cpuCount: 2"));
        assert!(out.contains("  memorySize: 4GB\n"));
        assert!(out.contains("  # cpuCount: default\n"));
        assert!(out.contains("  storagePath: D:\\data\n"));
        assert!(out.contains("credentialStore: file\n"));
        assert_eq!(read_wslc_settings(&out).cpus, Some(6));

        let fresh = write_wslc_settings("", &ResourceValues { idle_seconds: Some(120), ..Default::default() });
        assert_eq!(fresh, "session:\n  idleTimeout: 120\n");
        let cleared = write_wslc_settings(&out, &ResourceValues::default());
        assert!(!cleared.contains("cpuCount: 6"));
        assert!(cleared.contains("storagePath"));
    }
}
