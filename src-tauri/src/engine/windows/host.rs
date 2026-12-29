//! What this PC is, as Windows containers care: its edition and build from the registry (no
//! process, no administrator), and, for the setup page only, its optional features and the
//! engine's service from one PowerShell call, which takes a second or two and is kept for ten
//! minutes.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

/// Windows 10 version 1809 and Windows Server 2019, the first releases Docker's Windows engine
/// runs on (it refuses anything older).
pub const MINIMUM_BUILD: u32 = 17763;
/// Windows 11 24H2 and Windows Server 2025, the first releases Microsoft publishes Arm64 Windows
/// base images for.
pub const MINIMUM_ARM64_BUILD: u32 = 26100;
/// Windows 11 starts here; ProductName still says Windows 10 on it.
const WINDOWS_11: u32 = 22000;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostFacts {
    /// What Windows is called here: "Windows 11 Pro", "Windows Server 2025 Datacenter".
    pub product: String,
    /// The registry's EditionID: Professional, Core (Home), Enterprise, ServerDatacenter…
    pub edition: String,
    /// The release people know it by, such as 24H2, when Windows says.
    pub release: Option<String>,
    pub build: u32,
    /// The update revision (UBR), such as 2894.
    pub revision: u32,
    pub server: bool,
    /// The PC's own architecture, `x64` or `arm64`, whatever Quayside itself was built for.
    pub arch: String,
}

impl HostFacts {
    /// The version as Windows images name theirs: 10.0.26100.2894.
    pub fn version(&self) -> String {
        format!("10.0.{}.{}", self.build, self.revision)
    }

    /// The `std::env::consts::ARCH` name of the PC's architecture, which picks Docker's download.
    pub fn rust_arch(&self) -> &'static str {
        if self.arch == "arm64" { "aarch64" } else { "x86_64" }
    }
}

/// The facts from the registry values Windows keeps under `CurrentVersion`, and the system's
/// `PROCESSOR_ARCHITECTURE`.
pub fn read_facts(values: &dyn Fn(&str) -> Option<String>, processor: Option<&str>) -> HostFacts {
    let build = values("CurrentBuildNumber").or_else(|| values("CurrentBuild")).and_then(|b| b.trim().parse().ok()).unwrap_or(0);
    let server = values("InstallationType").is_some_and(|t| t.to_ascii_lowercase().contains("server"));
    let mut product = values("ProductName").unwrap_or_else(|| "Windows".into());
    if !server && build >= WINDOWS_11 {
        product = product.replacen("Windows 10", "Windows 11", 1);
    }
    let arch = match processor.map(|p| p.trim().to_ascii_uppercase()).as_deref() {
        Some("ARM64") => "arm64",
        Some("AMD64") | None => "x64",
        Some("X86") => "x86",
        Some(_) => "other",
    };
    HostFacts {
        product,
        edition: values("EditionID").unwrap_or_default(),
        release: values("DisplayVersion").or_else(|| values("ReleaseId")).filter(|r| !r.trim().is_empty()),
        build,
        revision: values("UBR").and_then(|r| r.trim().parse().ok()).unwrap_or(0),
        server,
        arch: arch.into(),
    }
}

/// This PC's facts, read from the registry in microseconds.
#[cfg(windows)]
pub fn facts() -> HostFacts {
    let key = windows_registry::LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok();
    let values = |name: &str| -> Option<String> {
        let key = key.as_ref()?;
        key.get_string(name).ok().or_else(|| key.get_u32(name).ok().map(|n| n.to_string()))
    };
    let processor = windows_registry::LOCAL_MACHINE
        .open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
        .and_then(|k| k.get_string("PROCESSOR_ARCHITECTURE"))
        .ok();
    read_facts(&values, processor.as_deref())
}

#[cfg(not(windows))]
pub fn facts() -> HostFacts {
    HostFacts { product: std::env::consts::OS.into(), arch: if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }.into(), ..HostFacts::default() }
}

/// Why this PC can't run Windows containers at all, if it can't: an edition without the
/// Containers feature, a build older than Docker's engine runs on, or an architecture Docker
/// publishes no Windows engine for.
pub fn blocker(f: &HostFacts) -> Option<String> {
    blocker_on(f, cfg!(windows))
}

/// `blocker`, for a PC that runs Windows or doesn't, so tests on every OS pin the rules.
pub fn blocker_on(f: &HostFacts, windows: bool) -> Option<String> {
    if !windows {
        return Some("Windows containers run only on Windows.".into());
    }
    if f.build == 0 {
        return Some("Quayside couldn't read this PC's Windows build from the registry.".into());
    }
    if f.edition.to_ascii_lowercase().starts_with("core") {
        return Some(format!(
            "{} doesn't have Windows' Containers feature. Windows containers need Windows 10 or 11 Pro, Enterprise or Education, or Windows Server.",
            f.product
        ));
    }
    if f.build < MINIMUM_BUILD {
        return Some(format!("Windows containers need Windows 10 version 1809 (build {MINIMUM_BUILD}) or later. This PC runs build {}.", f.build));
    }
    match f.arch.as_str() {
        "x64" => None,
        "arm64" if f.build >= MINIMUM_ARM64_BUILD => None,
        "arm64" => Some(format!(
            "Windows containers on Arm64 need Windows 11 24H2 (build {MINIMUM_ARM64_BUILD}) or later, the first release Microsoft publishes Arm64 base images for. This PC runs build {}.",
            f.build
        )),
        _ => Some("Docker publishes its Windows engine for x64 and Arm64 PCs only.".into()),
    }
}

/// An optional feature's state, as `Win32_OptionalFeature.InstallState` gives it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FeatureState {
    On,
    Off,
    /// This edition doesn't have it.
    Absent,
    #[default]
    Unknown,
}

impl FeatureState {
    fn parse(value: &str) -> FeatureState {
        match value.trim() {
            "1" => FeatureState::On,
            "2" => FeatureState::Off,
            "3" => FeatureState::Absent,
            _ => FeatureState::Unknown,
        }
    }
}

/// The service as Windows lists it.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceFacts {
    /// Running, Stopped, Start Pending…
    pub state: String,
    /// Manual, Auto, Disabled.
    pub start_mode: String,
    /// The command line it runs.
    pub path: String,
}

/// What the setup page's probe found.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub containers: FeatureState,
    pub hyperv: FeatureState,
    /// Whether a hypervisor runs: Hyper-V, or WSL's Virtual Machine Platform.
    pub hypervisor: Option<bool>,
    pub service: Option<ServiceFacts>,
    /// Windows has a restart waiting from a feature or update change.
    pub restart_pending: bool,
}

/// The probe, in Windows PowerShell. Each answer is a `key=value` line; `InstallState` 1 is on.
pub const PROBE_SCRIPT: &str = r#"foreach ($n in 'Containers','Microsoft-Hyper-V') { $s = ''; try { $s = ([wmi]"root\cimv2:Win32_OptionalFeature.Name='$n'").InstallState } catch {}; "feature $n=$s" }
'hypervisor=' + (Get-CimInstance -ClassName Win32_ComputerSystem).HypervisorPresent
$v = Get-CimInstance -ClassName Win32_Service -Filter "Name='quayside-windows-engine'"
if ($v) { 'service=' + $v.State + '|' + $v.StartMode + '|' + $v.PathName } else { 'service=' }
'restart=' + (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending')"#;

pub fn read_probe(out: &str) -> Probe {
    let mut probe = Probe::default();
    for line in out.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("feature ") {
            let Some((name, value)) = rest.split_once('=') else { continue };
            match name {
                "Containers" => probe.containers = FeatureState::parse(value),
                "Microsoft-Hyper-V" => probe.hyperv = FeatureState::parse(value),
                _ => {}
            }
        } else if let Some(value) = line.strip_prefix("hypervisor=") {
            probe.hypervisor = match value.trim().to_ascii_lowercase().as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        } else if let Some(value) = line.strip_prefix("service=") {
            let mut parts = value.splitn(3, '|');
            if let (Some(state), Some(mode)) = (parts.next().filter(|s| !s.is_empty()), parts.next()) {
                probe.service = Some(ServiceFacts { state: state.into(), start_mode: mode.into(), path: parts.next().unwrap_or_default().into() });
            }
        } else if let Some(value) = line.strip_prefix("restart=") {
            probe.restart_pending = value.trim().eq_ignore_ascii_case("true");
        }
    }
    probe
}

static PROBED: Mutex<Option<(Instant, Probe)>> = Mutex::new(None);
const PROBE_TTL: Duration = Duration::from_secs(600);

/// Runs the probe, or returns the one from the last ten minutes unless `fresh`.
pub async fn probe(fresh: bool) -> EngineResult<Probe> {
    if !fresh
        && let Some((at, probe)) = PROBED.lock_safe().as_ref()
        && at.elapsed() < PROBE_TTL
    {
        return Ok(probe.clone());
    }
    let shell = crate::wsldoctor::elevate::powershell()?;
    let args = crate::engine::strings(&["-NoProfile", "-NonInteractive", "-Command", PROBE_SCRIPT]);
    let out = crate::engine::cli::capture(&shell, &args, Duration::from_secs(60)).await?;
    if !out.success {
        return Err(crate::engine::cli::command_error(&out.stderr, &out.stdout));
    }
    let probe = read_probe(&out.stdout);
    *PROBED.lock_safe() = Some((Instant::now(), probe.clone()));
    Ok(probe)
}

/// Forgets the probe, after setup changed what it would say.
pub fn forget_probe() {
    *PROBED.lock_safe() = None;
}

/// The signed-in account, as dockerd's `--group` reads it (`DOMAIN\user`) and as a service's
/// security descriptor names it (its SID).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub name: String,
    pub sid: String,
}

/// Refuses a name or SID that could end a quoted string in the administrator step's script.
pub fn checked(account: Account) -> EngineResult<Account> {
    let sid_ok = crate::mcp::pipe::valid_sid(&account.sid);
    let name = &account.name;
    let name_ok = !name.is_empty()
        && name.len() <= 256
        && !name.chars().any(|c| c.is_control() || matches!(c, '"' | ',' | '\'' | '`' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}'));
    if sid_ok && name_ok {
        Ok(account)
    } else {
        let shown: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
        Err(EngineError::InvalidInput(format!(
            "Quayside can't give the account {shown} the engine's pipe: its name has characters Windows' tools can't pass on."
        )))
    }
}

/// The account Quayside runs as. Naming a domain account can wait on the network, so this runs
/// off the async workers.
#[cfg(windows)]
pub async fn account() -> EngineResult<Account> {
    tokio::task::spawn_blocking(|| {
        let sid = crate::mcp::pipe::current_user_sid().map_err(|e| EngineError::Io(format!("Quayside couldn't read your account: {e}")))?;
        let name = crate::mcp::pipe::account_name(&sid).ok_or_else(|| EngineError::Io("Windows couldn't name your account.".into()))?;
        checked(Account { name, sid })
    })
    .await
    .map_err(|e| EngineError::Io(e.to_string()))?
}

#[cfg(not(windows))]
pub async fn account() -> EngineResult<Account> {
    Err(EngineError::Unsupported("Windows containers run only on Windows.".into()))
}
