//! What a remote engine says about the computer it runs on, from one `docker info` or
//! `podman info`, which the connection test's Version step reads. Quayside keeps it with the engine
//! in `remote-engines.json`, so the portability check works out what runs there (its processor,
//! whether it's rootless, its cgroups, runtimes and GPUs) without asking the host again.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::RemoteKind;

/// The host's facts that portability verdicts depend on.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostFacts {
    /// The engine's OS: `linux`.
    pub os: String,
    /// The host's processor in OCI terms: `amd64`, `arm64`.
    pub arch: String,
    /// The engine runs as a user other than root.
    #[serde(default)]
    pub rootless: bool,
    /// The cgroup version, 1 or 2, when the engine says.
    #[serde(default)]
    pub cgroup: Option<u8>,
    /// Whether containers there get memory and CPU limits, when the engine says.
    #[serde(default)]
    pub limits: Option<bool>,
    /// The OCI runtimes the engine lists, such as `runc` and `nvidia`.
    #[serde(default)]
    pub runtimes: Vec<String>,
    /// CDI devices the engine found, such as `nvidia.com/gpu=0`.
    #[serde(default)]
    pub cdi_devices: Vec<String>,
    /// Whether this engine's info lists GPUs at all: Docker's lists its runtimes and CDI devices;
    /// Podman's lists neither.
    #[serde(default)]
    pub lists_gpus: bool,
    /// The host's system, as the engine names it: `Ubuntu 24.04.1 LTS`.
    #[serde(default)]
    pub system: Option<String>,
    /// When Quayside read it, in milliseconds since 1970.
    #[serde(default)]
    pub read_ms: u64,
}

impl HostFacts {
    /// `linux/arm64`.
    pub fn platform(&self) -> String {
        format!("{}/{}", self.os, self.arch)
    }

    /// Whether a container can get an NVIDIA GPU there: the engine lists NVIDIA's runtime or a GPU
    /// it found through CDI. `None` when its info can't say.
    pub fn gpus(&self) -> Option<bool> {
        self.lists_gpus.then(|| self.runtimes.iter().any(|r| r == "nvidia") || !self.cdi_devices.is_empty())
    }

    /// What the connection test says it found: `linux/arm64, rootless, cgroup v2, the NVIDIA runtime`.
    pub fn summary(&self) -> String {
        let mut parts = vec![self.platform()];
        if self.rootless {
            parts.push("rootless".into());
        }
        if let Some(v) = self.cgroup {
            parts.push(format!("cgroup v{v}"));
        }
        if self.runtimes.iter().any(|r| r == "nvidia") {
            parts.push("the NVIDIA runtime".into());
        }
        match self.cdi_devices.len() {
            0 => {}
            1 => parts.push(format!("GPU {}", self.cdi_devices[0])),
            n => parts.push(format!("{n} CDI devices")),
        }
        parts.join(", ")
    }
}

/// The info command for an engine: one call, printing JSON.
pub fn command(kind: RemoteKind) -> [&'static str; 4] {
    match kind {
        RemoteKind::Docker => ["docker", "info", "--format", "{{json .}}"],
        RemoteKind::Podman => ["podman", "info", "--format", "json"],
    }
}

/// A processor as `uname -m` or Go names it, in OCI terms.
pub fn oci_arch(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => "amd64".into(),
        "aarch64" | "arm64" | "armv8" | "armv8l" => "arm64".into(),
        "armv7l" | "armv7" | "armv6l" | "armhf" | "arm" => "arm".into(),
        "i386" | "i686" | "x86" | "386" => "386".into(),
        other => other.into(),
    }
}

fn text(v: &Value, pointer: &str) -> Option<String> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The JSON object an info command printed, skipping lines a login shell or the engine printed
/// before it.
fn object(out: &str) -> Option<Value> {
    let parsed = serde_json::from_str::<Value>(out.trim()).ok().filter(Value::is_object);
    parsed.or_else(|| {
        let start = out.find('{')?;
        serde_json::from_str::<Value>(out[start..].trim()).ok().filter(Value::is_object)
    })
}

/// Reads `docker info --format '{{json .}}'`. `None` when it isn't Docker's info.
pub fn from_docker(out: &str) -> Option<HostFacts> {
    let v = object(out)?;
    let arch = text(&v, "/Architecture")?;
    let flag = |key: &str| v.get(key).and_then(Value::as_bool);
    let mut runtimes: Vec<String> = v.get("Runtimes").and_then(Value::as_object).map(|r| r.keys().cloned().collect()).unwrap_or_default();
    runtimes.sort();
    let cdi_devices = v
        .get("DiscoveredDevices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| d.get("Source").and_then(Value::as_str).is_none_or(|s| s.eq_ignore_ascii_case("cdi")))
        .filter_map(|d| text(d, "/ID"))
        .collect();
    Some(HostFacts {
        os: text(&v, "/OSType").unwrap_or_else(|| "linux".into()).to_ascii_lowercase(),
        arch: oci_arch(&arch),
        rootless: v
            .get("SecurityOptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|o| o.split(',').any(|p| p == "name=rootless")),
        cgroup: text(&v, "/CgroupVersion").and_then(|c| c.trim_start_matches('v').parse().ok()),
        limits: match (flag("MemoryLimit"), flag("CpuCfsQuota")) {
            (Some(memory), Some(cpu)) => Some(memory && cpu),
            _ => None,
        },
        runtimes,
        cdi_devices,
        lists_gpus: true,
        system: text(&v, "/OperatingSystem"),
        read_ms: 0,
    })
}

/// Reads `podman info --format json`. `None` when it isn't Podman's info.
pub fn from_podman(out: &str) -> Option<HostFacts> {
    let v = object(out)?;
    let arch = text(&v, "/host/arch")?;
    let controllers: Option<Vec<&str>> = v.pointer("/host/cgroupControllers").and_then(Value::as_array).map(|c| c.iter().filter_map(Value::as_str).collect());
    let system = match (text(&v, "/host/distribution/distribution"), text(&v, "/host/distribution/version")) {
        (Some(name), Some(version)) => Some(format!("{name} {version}")),
        (name, _) => name,
    };
    Some(HostFacts {
        os: text(&v, "/host/os").unwrap_or_else(|| "linux".into()).to_ascii_lowercase(),
        arch: oci_arch(&arch),
        rootless: v.pointer("/host/security/rootless").and_then(Value::as_bool).unwrap_or(false),
        cgroup: text(&v, "/host/cgroupVersion").and_then(|c| c.trim_start_matches('v').parse().ok()),
        // As Podman's detection on this computer reads it (`engine::podman::notes`): limits need the
        // memory and cpu controllers.
        limits: controllers.map(|c| c.contains(&"memory") && c.contains(&"cpu")),
        runtimes: text(&v, "/host/ociRuntime/name").into_iter().collect(),
        cdi_devices: Vec::new(),
        lists_gpus: false,
        system,
        read_ms: 0,
    })
}

/// Reads either engine's info.
pub fn read(kind: RemoteKind, out: &str) -> Option<HostFacts> {
    match kind {
        RemoteKind::Docker => from_docker(out),
        RemoteKind::Podman => from_podman(out),
    }
}

/// Podman's API socket from its info, as the connection test gives the Podman connection.
pub fn podman_socket(out: &str) -> Option<String> {
    object(out).and_then(|v| text(&v, "/host/remoteSocket/path"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn recorded(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/remote-info").join(name)).unwrap()
    }

    #[test]
    fn docker_engine_on_linux_x86_64() {
        let facts = from_docker(&recorded("docker-29-linux-amd64.json")).unwrap();
        assert_eq!(facts.platform(), "linux/amd64");
        assert!(!facts.rootless);
        assert_eq!(facts.cgroup, Some(2));
        assert_eq!(facts.limits, Some(true));
        assert_eq!(facts.runtimes, ["io.containerd.runc.v2", "runc"]);
        assert_eq!(facts.gpus(), Some(false), "no NVIDIA runtime and no CDI devices");
        assert_eq!(facts.system.as_deref(), Some("Alpine Linux v3.25 (containerized)"));
        assert_eq!(facts.summary(), "linux/amd64, cgroup v2");
    }

    #[test]
    fn docker_engine_on_linux_arm64() {
        let facts = from_docker(&recorded("docker-29-linux-arm64.json")).unwrap();
        assert_eq!(facts.platform(), "linux/arm64", "aarch64 is arm64");
        assert_eq!(facts.limits, Some(true));
        assert_eq!(facts.gpus(), Some(false));
    }

    #[test]
    fn docker_lists_nvidias_runtime_and_cdi_gpus() {
        let nvidia = from_docker(&recorded("docker-29-linux-amd64-nvidia.json")).unwrap();
        assert!(nvidia.runtimes.contains(&"nvidia".to_string()));
        assert_eq!(nvidia.gpus(), Some(true));
        assert_eq!(nvidia.summary(), "linux/amd64, cgroup v2, the NVIDIA runtime");
        let cdi = from_docker(&recorded("docker-29-linux-amd64-cdi.json")).unwrap();
        assert_eq!(cdi.cdi_devices, ["nvidia.com/gpu=0"]);
        assert_eq!(cdi.gpus(), Some(true));
        assert_eq!(cdi.summary(), "linux/amd64, cgroup v2, GPU nvidia.com/gpu=0");
    }

    #[test]
    fn rootless_docker_and_hosts_without_limits() {
        let mut info: Value = serde_json::from_str(&recorded("docker-29-linux-amd64.json")).unwrap();
        info["SecurityOptions"] = serde_json::json!(["name=seccomp,profile=builtin", "name=rootless", "name=cgroupns"]);
        info["CpuCfsQuota"] = Value::Bool(false);
        let facts = from_docker(&info.to_string()).unwrap();
        assert!(facts.rootless);
        assert_eq!(facts.limits, Some(false), "the kernel there has no CPU quota");
        assert_eq!(facts.summary(), "linux/amd64, rootless, cgroup v2");
    }

    #[test]
    fn podman_rootful_and_rootless() {
        let rootful = from_podman(&recorded("podman-5-linux-amd64-rootful.json")).unwrap();
        assert_eq!(rootful.platform(), "linux/amd64");
        assert!(!rootful.rootless);
        assert_eq!(rootful.limits, Some(true));
        assert_eq!(rootful.runtimes, ["crun"]);
        assert_eq!(rootful.gpus(), None, "Podman's info doesn't list GPUs");
        assert_eq!(rootful.system.as_deref(), Some("fedora 44"));
        assert_eq!(podman_socket(&recorded("podman-5-linux-amd64-rootful.json")).as_deref(), Some("/run/podman/podman.sock"));

        let rootless = from_podman(&recorded("podman-5-linux-amd64-rootless.json")).unwrap();
        assert!(rootless.rootless);
        assert_eq!(rootless.cgroup, Some(2));
        assert_eq!(rootless.limits, Some(true), "systemd delegated cpu and memory to it");
        assert_eq!(rootless.summary(), "linux/amd64, rootless, cgroup v2");

        // A rootless Podman that was given only memory and pids, or none on cgroup v1.
        let mut info: Value = serde_json::from_str(&recorded("podman-5-linux-amd64-rootless.json")).unwrap();
        info["host"]["cgroupControllers"] = serde_json::json!(["memory", "pids"]);
        assert_eq!(from_podman(&info.to_string()).unwrap().limits, Some(false));
        info["host"]["cgroupControllers"] = serde_json::json!([]);
        info["host"]["cgroupVersion"] = Value::String("v1".into());
        let v1 = from_podman(&info.to_string()).unwrap();
        assert_eq!((v1.cgroup, v1.limits), (Some(1), Some(false)));
    }

    #[test]
    fn output_around_the_json_and_other_engines_info() {
        let banner = format!("Welcome to build-box\n{}", recorded("docker-29-linux-arm64.json"));
        assert_eq!(from_docker(&banner).unwrap().arch, "arm64", "a login banner before the JSON");
        assert_eq!(from_docker(&recorded("podman-5-linux-amd64-rootful.json")), None, "Podman's info isn't Docker's");
        assert_eq!(from_podman(&recorded("docker-29-linux-amd64.json")), None);
        assert_eq!(from_docker("permission denied while trying to connect to the Docker daemon socket"), None);
        assert_eq!(read(RemoteKind::Podman, "{}"), None);
        for (raw, oci) in [("x86_64", "amd64"), ("aarch64", "arm64"), ("armv7l", "arm"), ("riscv64", "riscv64"), ("s390x", "s390x")] {
            assert_eq!(oci_arch(raw), oci, "{raw}");
        }
    }

    #[test]
    fn facts_round_trip_and_missing_fields_default() {
        let facts = from_docker(&recorded("docker-29-linux-amd64-cdi.json")).unwrap();
        let json = serde_json::to_string(&facts).unwrap();
        assert_eq!(serde_json::from_str::<HostFacts>(&json).unwrap(), facts);
        let sparse: HostFacts = serde_json::from_str(r#"{"os":"linux","arch":"arm64"}"#).unwrap();
        assert_eq!((sparse.limits, sparse.gpus(), sparse.rootless), (None, None, false));
    }
}
