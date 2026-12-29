//! What each engine does with the settings an app or container can ask for: one table, read by the
//! checks and printed under Portability in `docs/compatibility.md`, where a test keeps the two the
//! same. Each row names where Quayside knows it from. What nobody has checked says so, rather than
//! claiming a blocker.

use serde::Serialize;

use crate::engine::model::EngineKind;

/// What happens to a setting on one engine.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Quayside or the engine refuses it, or it can't work there: the app doesn't run as written.
    Blocker,
    /// It runs, but without the setting, or with it applied another way.
    Issue,
    /// Nobody has checked what this engine does with it.
    Unchecked,
    /// It runs as written, with something worth knowing.
    Note,
    /// Applied as written.
    Works,
}

impl Verdict {
    /// The word the docs table uses.
    #[cfg(test)]
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Blocker => "Blocker",
            Verdict::Issue => "Issue",
            Verdict::Unchecked => "Not checked",
            Verdict::Note => "Note",
            Verdict::Works => "Works",
        }
    }
}

/// The OS an engine runs on, which decides what a few settings do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    pub fn here() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }

    #[cfg(test)]
    pub fn name(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Mac => "macOS",
            Os::Linux => "Linux",
        }
    }
}

/// One engine's verdict on a setting, with one sentence about the engine (never about a service).
#[derive(Clone, Copy, Debug)]
pub enum Cell {
    Always(Verdict, &'static str),
    /// Docker Engine and Podman run natively on Linux and in a Linux VM elsewhere.
    ByOs {
        windows: (Verdict, &'static str),
        mac: (Verdict, &'static str),
        linux: (Verdict, &'static str),
    },
}

impl Cell {
    pub fn on(self, os: Os) -> (Verdict, &'static str) {
        match self {
            Cell::Always(v, why) => (v, why),
            Cell::ByOs { windows, mac, linux } => match os {
                Os::Windows => windows,
                Os::Mac => mac,
                Os::Linux => linux,
            },
        }
    }

    /// The cell as the docs table writes it: "Works", or "Works on Windows; Blocker on macOS and Linux".
    #[cfg(test)]
    pub fn text(self) -> String {
        match self {
            Cell::Always(v, _) => v.word().to_string(),
            Cell::ByOs { windows, mac, linux } => {
                let mut groups: Vec<(Verdict, Vec<&str>)> = Vec::new();
                for (os, (v, _)) in [(Os::Windows, windows), (Os::Mac, mac), (Os::Linux, linux)] {
                    match groups.iter_mut().find(|(g, _)| *g == v) {
                        Some((_, names)) => names.push(os.name()),
                        None => groups.push((v, vec![os.name()])),
                    }
                }
                if groups.len() == 1 {
                    return groups[0].0.word().to_string();
                }
                groups.iter().map(|(v, names)| format!("{} on {}", v.word(), names.join(" and "))).collect::<Vec<_>>().join("; ")
            }
        }
    }
}

/// A setting the checks look for.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Key {
    Privileged,
    Init,
    ReadOnly,
    SecurityOpt,
    Sysctls,
    Devices,
    PrivilegedHook,
    Restart,
    Healthcheck,
    HealthGate,
    NetworkHost,
    NetworkNone,
    NetworkShared,
    Hostname,
    AnonymousVolume,
    DockerSocket,
    WindowsPath,
    LocalBind,
    PortDefault,
    PortsOnHost,
    Platform,
    ImagePlatform,
    BuildHere,
    BuildSecrets,
    BuildPlatforms,
    VolumeDriver,
    GpuDevices,
    Gpus,
    Limits,
    FractionalCpus,
    ExtraHosts,
    Files,
    Names,
}

impl Key {
    /// The key as reports and fix ids spell it, the same as it serializes.
    pub fn id(self) -> &'static str {
        match self {
            Key::Privileged => "privileged",
            Key::Init => "init",
            Key::ReadOnly => "read-only",
            Key::SecurityOpt => "security-opt",
            Key::Sysctls => "sysctls",
            Key::Devices => "devices",
            Key::PrivilegedHook => "privileged-hook",
            Key::Restart => "restart",
            Key::Healthcheck => "healthcheck",
            Key::HealthGate => "health-gate",
            Key::NetworkHost => "network-host",
            Key::NetworkNone => "network-none",
            Key::NetworkShared => "network-shared",
            Key::Hostname => "hostname",
            Key::AnonymousVolume => "anonymous-volume",
            Key::DockerSocket => "docker-socket",
            Key::WindowsPath => "windows-path",
            Key::LocalBind => "local-bind",
            Key::PortDefault => "port-default",
            Key::PortsOnHost => "ports-on-host",
            Key::Platform => "platform",
            Key::ImagePlatform => "image-platform",
            Key::BuildHere => "build-here",
            Key::BuildSecrets => "build-secrets",
            Key::BuildPlatforms => "build-platforms",
            Key::VolumeDriver => "volume-driver",
            Key::GpuDevices => "gpu-devices",
            Key::Gpus => "gpus",
            Key::Limits => "limits",
            Key::FractionalCpus => "fractional-cpus",
            Key::ExtraHosts => "extra-hosts",
            Key::Files => "files",
            Key::Names => "names",
        }
    }
}

/// What a remote engine (Docker Engine or Podman on another computer) does with a setting. Its
/// sentences say `{host}` where the engine's name goes.
#[derive(Clone, Copy, Debug)]
pub enum Remote {
    /// What the engine does on Linux.
    Linux,
    /// The same on every remote engine.
    Always(Verdict, &'static str),
    /// It depends on what the host's `info` said (`portability::remote_cell` works it out); this
    /// is how the docs table says it.
    Host(#[cfg_attr(not(test), allow(dead_code))] &'static str),
    /// Reported under another row there (published ports), which the docs table names.
    Within(#[cfg_attr(not(test), allow(dead_code))] &'static str),
}

/// One row of the table.
pub struct Fact {
    pub key: Key,
    /// The setting as a compose file writes it, or what it describes, as the docs print it.
    pub setting: &'static str,
    /// WSL Containers, Docker Engine, Podman and Apple Containers, in `ENGINES`' order.
    pub cells: [Cell; 4],
    /// The engine capability this follows, and the verdict an engine whose detection says it can't
    /// gets. A detected engine that can turns `Unchecked` into `Works`.
    pub capability: Option<(&'static str, Verdict)>,
    /// A remote engine's verdict.
    pub remote: Remote,
    /// Where Quayside knows it from, as the docs table prints it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub source: &'static str,
}

/// The engines the table compares, in its columns' order: the ones that run Linux images. Windows
/// containers run Windows images only, so a Linux app's settings say nothing about them.
pub const ENGINES: [EngineKind; 4] = [EngineKind::Wslc, EngineKind::Docker, EngineKind::Podman, EngineKind::Apple];

/// What the table says for Windows containers, which it doesn't compare.
const WINDOWS_CELL: Cell =
    Cell::Always(Unchecked, "Windows containers run Windows images only, so Quayside doesn't check a Linux app's settings against them.");

impl Fact {
    pub fn cell(&self, engine: EngineKind) -> Cell {
        match ENGINES.iter().position(|e| *e == engine) {
            Some(i) => self.cells[i],
            None => WINDOWS_CELL,
        }
    }
}

use Verdict::*;

const fn all(v: Verdict, why: &'static str) -> Cell {
    Cell::Always(v, why)
}

const WORKS: Cell = Cell::Always(Works, "Applied as written.");
const VM_HOST_NETWORK: &str = "The container shares the network of the engine's Linux VM, not this computer's, so its ports open in the VM.";
const NOT_WINDOWS: &str = "A Windows path isn't a folder on this computer.";
const NO_COMPOSE_SECRETS: &str = "Quayside doesn't pass a compose file's build secrets yet, so the image builds without them.";
const OWN_PLATFORM: &str = "Quayside builds a compose service for this computer's platform only.";
const PLAIN_VOLUME: &str = "Quayside creates the volume as a plain one, so its driver and driver_opts aren't applied.";
const GPUS_HERE: &str = "Whether the engine can give GPUs depends on this computer; Settings > Engines > GPUs checks it.";
const NO_APPLE_GPUS: &str = "Apple's containers have no GPUs: Apple's Virtualization framework gives Linux VMs none.";
const EMULATION: &str = "It starts only if the engine emulates that processor (QEMU through binfmt_misc), which isn't checked.";
const DEVICE_THERE: &str = "The device has to exist where the engine runs, which Quayside doesn't check.";
const NOT_LOOKED_UP: &str = "Quayside looks up an image's processors for remote engines only; here an image runs as it does now.";
const REMOTE_GPUS: &str = "Blocker unless the host's docker info lists NVIDIA's runtime or a CDI device; Not checked on Podman, whose info lists neither";

/// The table. Rows keep this order in the docs and in each report.
pub const FACTS: &[Fact] = &[
    Fact {
        key: Key::Privileged,
        setting: "`privileged: true`",
        cells: [
            all(Blocker, "WSL Containers has no way to run privileged containers."),
            WORKS,
            WORKS,
            all(Blocker, "Apple's containers can't run privileged containers."),
        ],
        capability: None,
        remote: Remote::Host("Works; Note when the engine is rootless"),
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Init,
        setting: "`init: true`",
        cells: [all(Blocker, "WSL Containers can't run an init process in a container."), WORKS, WORKS, WORKS],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::ReadOnly,
        setting: "`read_only: true`",
        cells: [all(Blocker, "WSL Containers can't make a container's root filesystem read-only."), WORKS, WORKS, WORKS],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::SecurityOpt,
        setting: "`security_opt`",
        cells: [
            all(Blocker, "WSL Containers can't set security options."),
            WORKS,
            WORKS,
            all(Issue, "Apple's containers have no security options, so Quayside leaves them off."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Sysctls,
        setting: "`sysctls`",
        cells: [all(Blocker, "WSL Containers can't set kernel parameters."), WORKS, WORKS, all(Blocker, "Apple's containers can't set kernel parameters.")],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Devices,
        setting: "`devices`",
        cells: [
            all(Blocker, "WSL Containers can't pass devices into containers."),
            all(Note, DEVICE_THERE),
            all(Note, DEVICE_THERE),
            all(Blocker, "Apple's containers can't pass devices into containers."),
        ],
        capability: None,
        remote: Remote::Always(Note, "The device has to exist on {host}, which Quayside doesn't check."),
        source: "`engine::Backend::args_options`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::PrivilegedHook,
        setting: "`post_start` or `pre_stop` with `privileged: true`",
        cells: [
            all(Blocker, "WSL Containers can't run a privileged command in a container."),
            WORKS,
            WORKS,
            all(Unchecked, "Whether Apple's containers run a privileged command isn't checked."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`apps::run_hooks`",
    },
    Fact {
        key: Key::Restart,
        setting: "`restart`",
        cells: [
            all(Works, "WSL 3.1 and later apply every restart policy."),
            WORKS,
            WORKS,
            all(Issue, "Apple's containers don't restart on their own, so Quayside leaves the policy off."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::restart_fallback_here`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Healthcheck,
        setting: "`healthcheck`",
        cells: [WORKS, WORKS, WORKS, all(Issue, "Apple's containers run no health checks, so Quayside leaves it off.")],
        capability: None,
        remote: Remote::Linux,
        source: "`dockerapi::apple::create`",
    },
    Fact {
        key: Key::HealthGate,
        setting: "`depends_on` with `condition: service_healthy`",
        cells: [WORKS, WORKS, WORKS, all(Blocker, "Apple's containers never report healthy, so what waits for that doesn't start.")],
        capability: None,
        remote: Remote::Linux,
        source: "`apps::wait_for`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::NetworkHost,
        setting: "`network_mode: host`",
        cells: [
            all(Unchecked, "WSL Containers lists a host network, but what a container sees on it isn't checked."),
            Cell::ByOs { windows: (Issue, VM_HOST_NETWORK), mac: (Issue, VM_HOST_NETWORK), linux: (Works, "Applied as written.") },
            Cell::ByOs { windows: (Issue, VM_HOST_NETWORK), mac: (Issue, VM_HOST_NETWORK), linux: (Works, "Applied as written.") },
            all(Blocker, "Apple's containers can't use the host network."),
        ],
        capability: None,
        remote: Remote::Always(Note, "The container shares {host}'s network, so its ports open on {host}, not on this computer."),
        source: "`engine::wslc` network list, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::NetworkNone,
        setting: "`network_mode: none`",
        cells: [
            all(Unchecked, "WSL Containers lists a none network, but running a container on it isn't checked."),
            WORKS,
            WORKS,
            all(Blocker, "Apple's containers can't run without a network."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::wslc` network list, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::NetworkShared,
        setting: "`network_mode: service:<name>` or `container:<name>`",
        cells: [WORKS, WORKS, WORKS, all(Blocker, "Apple's containers each run in their own VM, so one can't share another's network.")],
        capability: None,
        remote: Remote::Linux,
        source: "`netdiag` probes (`--network container:`), `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Hostname,
        setting: "`hostname`",
        cells: [WORKS, WORKS, WORKS, all(Issue, "Apple's containers are named after themselves, so Quayside leaves hostname off.")],
        capability: None,
        remote: Remote::Linux,
        source: "`dockerapi::apple::create`",
    },
    Fact {
        key: Key::AnonymousVolume,
        setting: "A volume with no name",
        cells: [
            WORKS,
            WORKS,
            WORKS,
            all(Issue, "Apple's containers have no anonymous volumes, so Quayside mounts memory there, and what's written goes when the container stops."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`dockerapi::apple::create`",
    },
    Fact {
        key: Key::DockerSocket,
        setting: "A bind of `/var/run/docker.sock`",
        cells: [
            all(Blocker, "WSL Containers reads /var/run/docker.sock as a path on this PC, so the container gets an empty folder, not Docker's API."),
            all(Works, "It's the socket of Docker Engine where it runs."),
            all(Unchecked, "Podman answers Docker's API on a socket of its own; whether its machine has one at /var/run/docker.sock isn't checked."),
            all(
                Issue,
                "Apple's VMs can't mount a socket from the Mac, so Quayside sets DOCKER_HOST to its own Docker API instead. A program that opens the socket file itself won't find it.",
            ),
        ],
        capability: None,
        remote: Remote::Host("Note on Docker Engine: it's the host's own socket. Not checked on Podman"),
        source: "`docs/compatibility.md#docker-api`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::WindowsPath,
        setting: "A bind of a Windows path, like `C:\\data`",
        cells: [
            all(Works, "WSL Containers mounts folders on this PC by their Windows paths."),
            Cell::ByOs { windows: (Works, "Docker Engine in WSL reaches it under /mnt/<drive>."), mac: (Blocker, NOT_WINDOWS), linux: (Blocker, NOT_WINDOWS) },
            Cell::ByOs { windows: (Works, "Podman translates Windows paths itself."), mac: (Blocker, NOT_WINDOWS), linux: (Blocker, NOT_WINDOWS) },
            all(Blocker, "A Windows path isn't a folder on a Mac."),
        ],
        capability: None,
        remote: Remote::Always(Blocker, "A Windows path is a folder on this computer, which {host} can't reach."),
        source: "`engine::Backend::engine_path`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::LocalBind,
        setting: "A bind of a folder on this computer, like `./data`",
        cells: [WORKS, WORKS, WORKS, WORKS],
        capability: None,
        remote: Remote::Always(Blocker, "Files and folders on this computer don't reach {host}, so Quayside refuses to start it there."),
        source: "`engine::remote::check_project_mounts`, `engine::remote::mount_source`",
    },
    Fact {
        key: Key::PortDefault,
        setting: "`ports` without an address",
        cells: [
            all(Note, "WSL Containers picks the addresses it opens the port on; the Ports page shows them once the app runs."),
            all(Note, "Docker Engine opens the port on every address it has (0.0.0.0)."),
            all(Note, "Podman opens the port on every address it has (0.0.0.0)."),
            all(Note, "Apple's containers pick the addresses they open the port on; the Ports page shows them once the app runs."),
        ],
        capability: None,
        remote: Remote::Within("Note, with published ports"),
        source: "`engine::Backend::args_spec`",
    },
    Fact {
        key: Key::PortsOnHost,
        setting: "Published `ports`",
        cells: [WORKS, WORKS, WORKS, WORKS],
        capability: None,
        remote: Remote::Always(Note, "They open on {host}, not on this computer."),
        source: "`portHost` in `src/lib/remoteEngines.ts`, which links ports to the host",
    },
    Fact {
        key: Key::Platform,
        setting: "`platform` for another processor",
        cells: [
            all(Blocker, "WSL Containers runs containers for this PC's processor only."),
            all(Unchecked, EMULATION),
            all(Unchecked, EMULATION),
            all(Unchecked, "Apple's containers run arm64; another processor needs Rosetta or emulation, which isn't checked."),
        ],
        capability: None,
        remote: Remote::Host("Works for the host's processor; Not checked for another"),
        source: "`engine::Backend::args_options`",
    },
    Fact {
        key: Key::ImagePlatform,
        setting: "An image that doesn't come for the engine's processor",
        cells: [all(Unchecked, NOT_LOOKED_UP), all(Unchecked, NOT_LOOKED_UP), all(Unchecked, NOT_LOOKED_UP), all(Unchecked, NOT_LOOKED_UP)],
        capability: None,
        remote: Remote::Host("Blocker when the host's processor isn't this computer's and the image's registry lists none for it"),
        source: "The image's index in its registry (`layers::oci::platforms_os`)",
    },
    Fact {
        key: Key::BuildHere,
        setting: "`build` from a folder on this computer",
        cells: [WORKS, WORKS, WORKS, WORKS],
        capability: None,
        remote: Remote::Host("Works on Docker Engine, whose CLI sends the folder; Blocker on Podman, which builds on the host"),
        source: "`engine::remote::notes` (`builds.context`)",
    },
    Fact {
        key: Key::BuildSecrets,
        setting: "`build: secrets`",
        cells: [
            all(Issue, NO_COMPOSE_SECRETS),
            all(Issue, NO_COMPOSE_SECRETS),
            all(
                Issue,
                "Podman's Windows client can't pass build secrets (podman-container-tools/podman#29223), and Quayside doesn't pass a compose file's yet.",
            ),
            all(Issue, "Apple's builder takes no build secrets, and Quayside doesn't pass a compose file's yet."),
        ],
        capability: Some(("builds.secrets", Issue)),
        remote: Remote::Linux,
        source: "`apps::build_spec`, `engine::build::secrets_support`",
    },
    Fact {
        key: Key::BuildPlatforms,
        setting: "`build: platforms`",
        cells: [all(Issue, "WSL Containers builds for this PC's platform only."), all(Issue, OWN_PLATFORM), all(Issue, OWN_PLATFORM), all(Issue, OWN_PLATFORM)],
        capability: Some(("builds.platforms", Issue)),
        remote: Remote::Host("Issue for platforms other than the host's"),
        source: "`apps::build_spec`, `engine::build::platforms_support`",
    },
    Fact {
        key: Key::VolumeDriver,
        setting: "A volume's `driver` or `driver_opts`",
        cells: [all(Issue, PLAIN_VOLUME), all(Issue, PLAIN_VOLUME), all(Issue, PLAIN_VOLUME), all(Issue, PLAIN_VOLUME)],
        capability: None,
        remote: Remote::Linux,
        source: "`apps::ensure_resources`",
    },
    Fact {
        key: Key::GpuDevices,
        setting: "GPUs by device ID",
        cells: [
            all(Blocker, "WSL Containers gives a container every GPU or none."),
            all(Unchecked, "Which GPUs the engine can give depends on this computer; Settings > Engines > GPUs checks it."),
            all(Unchecked, "Which GPUs the engine can give depends on this computer; Settings > Engines > GPUs checks it."),
            all(Blocker, NO_APPLE_GPUS),
        ],
        capability: None,
        remote: Remote::Host(REMOTE_GPUS),
        source: "`engine::gpus::args`",
    },
    Fact {
        key: Key::Gpus,
        setting: "GPUs (`gpus`, or a GPU reservation under `deploy`)",
        cells: [
            all(Unchecked, "WSL Containers gives every GPU through DirectX 12, and CUDA with an NVIDIA GPU; Settings > Engines > GPUs checks which."),
            all(Unchecked, GPUS_HERE),
            all(Unchecked, GPUS_HERE),
            all(Blocker, NO_APPLE_GPUS),
        ],
        capability: None,
        remote: Remote::Host(REMOTE_GPUS),
        source: "`engine::gpus::args`",
    },
    Fact {
        key: Key::Limits,
        setting: "Memory and CPU limits",
        cells: [
            WORKS,
            WORKS,
            all(
                Unchecked,
                "Podman applies them on a rootful machine, or rootless with cgroup controllers delegated; Settings > Engines says which this one is.",
            ),
            WORKS,
        ],
        capability: Some(("containers.limits", Blocker)),
        remote: Remote::Host("From the host's info: Works where it applies them; Issue on Docker Engine and Blocker on Podman where it can't"),
        source: "`engine::capabilities`, Podman's detection",
    },
    Fact {
        key: Key::FractionalCpus,
        setting: "`cpus` with a fraction",
        cells: [WORKS, WORKS, WORKS, all(Note, "Apple's containers get whole CPUs, so a fraction rounds up.")],
        capability: None,
        remote: Remote::Linux,
        source: "`dockerapi::apple::create`",
    },
    Fact {
        key: Key::ExtraHosts,
        setting: "`extra_hosts`",
        cells: [
            all(
                Note,
                "WSL Containers has no --add-host, so Quayside writes them into the hosts file after each start it makes; a restart by the engine alone loses them.",
            ),
            WORKS,
            WORKS,
            all(Note, "Apple's containers have no --add-host, so Quayside writes them into /etc/hosts after each start."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`engine::hosts`, `dockerapi::apple::create`",
    },
    Fact {
        key: Key::Files,
        setting: "`secrets` and `configs`",
        cells: [
            WORKS,
            WORKS,
            WORKS,
            all(Unchecked, "Apple's containers unpack them with the image's own tar as they start; whether the image has tar isn't checked."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`apps::file_archive`, `docs/compatibility.md#apple-containers`",
    },
    Fact {
        key: Key::Names,
        setting: "Services that reach each other by name",
        cells: [
            WORKS,
            WORKS,
            WORKS,
            all(Unchecked, "Apple's containers find each other by name only under a DNS domain; whether that Mac has one isn't checked."),
        ],
        capability: None,
        remote: Remote::Linux,
        source: "`dockerapi::apple::create`",
    },
];

pub fn fact(key: Key) -> &'static Fact {
    FACTS.iter().find(|f| f.key == key).unwrap_or(&FACTS[0])
}

/// The OS an engine runs on: WSL Containers and Windows containers on Windows, Apple's on a Mac,
/// and Docker Engine and Podman wherever this computer is.
pub fn engine_os(engine: EngineKind, here: Os) -> Os {
    match engine {
        EngineKind::Wslc | EngineKind::WindowsContainers => Os::Windows,
        EngineKind::Apple => Os::Mac,
        EngineKind::Docker | EngineKind::Podman => here,
    }
}

/// The table as `docs/compatibility.md` prints it under Portability.
#[cfg(test)]
pub fn markdown() -> String {
    let mut out =
        String::from("| Setting | WSL Containers | Docker Engine | Podman | Apple Containers | Remote engine | Known from |\n|---|---|---|---|---|---|---|\n");
    for f in FACTS {
        let cells: Vec<String> = f.cells.iter().map(|c| c.text()).collect();
        out.push_str(&format!("| {} | {} | {} | {} |\n", f.setting, cells.join(" | "), remote_text(f), f.source));
    }
    out
}

/// A remote engine's cell as the docs table writes it.
#[cfg(test)]
pub fn remote_text(f: &Fact) -> String {
    match f.remote {
        Remote::Linux => {
            let on_linux = |engine: EngineKind| f.cell(engine).on(Os::Linux).0;
            match (on_linux(EngineKind::Docker), on_linux(EngineKind::Podman)) {
                (docker, podman) if docker == podman => docker.word().to_string(),
                (docker, podman) => format!("{} on Docker Engine; {} on Podman", docker.word(), podman.word()),
            }
        }
        Remote::Always(v, _) => v.word().to_string(),
        Remote::Host(text) | Remote::Within(text) => text.to_string(),
    }
}
