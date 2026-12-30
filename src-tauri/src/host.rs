//! Things on this PC, outside any engine, that stop an engine from starting, and their fixes.
//!
//! WSL loads plug-ins (registered under `HKLM\...\Lxss\Plugins`) into every VM it starts, and a
//! plug-in that fails stops the VM, so WSL Containers can't start a session. WSL reports only
//! `E_UNEXPECTED` and the plug-in's registered name. Quayside reads which plug-ins are registered
//! from the registry, and only when an engine's error names one does it go on to read which
//! installed product the plug-in belongs to and this PC's name, then says what's wrong:
//!
//! - The Microsoft Defender for Endpoint plug-in for WSL fails when the PC's DNS host name has a
//!   character outside ASCII (an em dash, say), because it writes the name into JSON in the ANSI
//!   code page (microsoft/WSL#42539). Renaming the PC to an ASCII name and restarting fixes it.
//! - Otherwise, repairing the plug-in's installation is the fix Windows offers.
//!
//! `gpu` finds this PC's GPUs and says what each engine can do with them.

pub mod gpu;

use std::{path::Path, time::Duration};

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        strings,
    },
    state::AppState,
};

/// What stops an engine from starting, and what fixes it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Blocker {
    /// A WSL plug-in fails on this PC's name. `suggested` is an ASCII name to rename it to;
    /// `pending` is the name Windows takes at its next restart, once renamed.
    HostName { plugin: String, hostname: String, suggested: Option<String>, pending: Option<String> },
    /// A WSL plug-in fails for another reason. `product` is its installation, when Windows can repair it.
    Plugin { plugin: String, product: Option<Product> },
}

impl Blocker {
    /// The engine's reason, in place of WSL's error.
    pub fn explain(&self) -> String {
        match self {
            Blocker::HostName { plugin, pending: Some(next), .. } => {
                format!("This PC will be named {next} after Windows restarts, and {plugin} needs that to start WSL Containers. Restart Windows to finish.")
            }
            Blocker::HostName { plugin, hostname, suggested, .. } => format!(
                "{plugin} can't start WSL Containers on this PC because its name, {hostname}, has characters outside ASCII. Rename the PC{} and restart Windows.",
                suggested.as_deref().map(|s| format!(" to {s}")).unwrap_or_default()
            ),
            Blocker::Plugin { plugin, product: Some(_) } => format!("The WSL plug-in {plugin} failed while WSL Containers started. Repairing the plug-in may fix it."),
            Blocker::Plugin { plugin, product: None } => format!("The WSL plug-in {plugin} failed while WSL Containers started. Reinstall or update it, or ask whoever manages this PC."),
        }
    }
}

/// An installed product, from Windows' uninstall entries.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    /// The uninstall entry's key: the product code for Windows Installer products.
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    /// Windows Installer can repair it.
    #[serde(default)]
    pub msi: bool,
    #[serde(default, skip_serializing)]
    pub location: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct Plugin {
    /// The name WSL registered it under, which WSL's errors use.
    name: String,
    path: String,
    #[serde(default)]
    product_name: Option<String>,
    #[serde(default)]
    product_version: Option<String>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    #[serde(default)]
    hostname: String,
    /// The DNS host name Windows takes at its next restart.
    #[serde(default)]
    pending_hostname: Option<String>,
    #[serde(default)]
    plugins: Option<Vec<Plugin>>,
    #[serde(default)]
    products: Option<Vec<Product>>,
}

const PROBE: &str = r#"[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$tcp = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters' -ErrorAction SilentlyContinue
$plugins = @()
$key = Get-Item 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Lxss\Plugins' -ErrorAction SilentlyContinue
if ($key) { foreach ($n in $key.GetValueNames()) { $path = [string]$key.GetValue($n); $vi = $null; if ($path -and (Test-Path -LiteralPath $path)) { $vi = (Get-Item -LiteralPath $path).VersionInfo }; $plugins += [pscustomobject]@{ name = $n; path = $path; productName = $vi.ProductName; productVersion = $vi.ProductVersion } } }
$products = @()
if ($plugins.Count) { $products = @(foreach ($r in 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall','HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall') { Get-ChildItem $r -ErrorAction SilentlyContinue | ForEach-Object { $e = Get-ItemProperty $_.PSPath; if ($e.DisplayName) { [pscustomobject]@{ code = $_.PSChildName; name = $e.DisplayName; version = $e.DisplayVersion; msi = ($e.WindowsInstaller -eq 1); location = $e.InstallLocation } } } }) }
[pscustomobject]@{ hostname = $tcp.Hostname; pendingHostname = $tcp.'NV Hostname'; plugins = $plugins; products = $products } | ConvertTo-Json -Compress -Depth 4"#;

/// Reads this PC's name, WSL's plug-ins and their products.
pub async fn probe() -> Probe {
    let Some(powershell) = cli::find_executable("powershell", &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"]) else { return Probe::default() };
    let out = cli::run(&powershell, &strings(&["-NoProfile", "-NonInteractive", "-Command", PROBE]), Duration::from_secs(30)).await.unwrap_or_default();
    serde_json::from_str(out.trim()).unwrap_or_default()
}

/// Where Windows registers WSL's plug-ins: one value each, its name and its DLL.
#[cfg(windows)]
const PLUGINS_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Lxss\Plugins";

/// WSL's plug-ins from the registry, by name, with their DLLs. Reading them starts nothing.
fn registered_plugins() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        match crate::policy::registry::read(HKEY_LOCAL_MACHINE, PLUGINS_KEY) {
            Ok(Some(key)) => plugins_from_registry(&key),
            _ => Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(any(windows, test))]
fn plugins_from_registry(key: &crate::policy::RegKey) -> Vec<(String, String)> {
    use crate::policy::RegValue;
    key.values
        .iter()
        .filter_map(|(name, value)| match value {
            RegValue::Sz(path) if !name.trim().is_empty() => Some((name.clone(), path.clone())),
            _ => None,
        })
        .collect()
}

/// The registered plug-in an engine's error names, if it names one.
fn named_plugin<'a>(plugins: &'a [(String, String)], error: &str) -> Option<&'a str> {
    plugins.iter().map(|(name, _)| name.as_str()).find(|name| !name.is_empty() && error.contains(name))
}

/// What stops an engine, from its error: WSL's plug-ins are read from the registry, and only an
/// error that names one goes on to this PC's name and the installed product the plug-in came from,
/// which takes PowerShell. Every other failure shows its reason without starting anything.
pub async fn blocker_for(error: &str) -> Option<Blocker> {
    let plugins = tokio::task::spawn_blocking(registered_plugins).await.unwrap_or_default();
    named_plugin(&plugins, error)?;
    diagnose(&probe().await, error)
}

/// The installed product a plug-in's DLL came from: the one its version resource names, or the one
/// installed in a folder holding it.
fn product_of<'a>(plugin: &Plugin, products: &'a [Product]) -> Option<&'a Product> {
    let named = plugin.product_name.as_deref().filter(|n| !n.is_empty());
    products
        .iter()
        .find(|p| named == Some(p.name.as_str()) && (plugin.product_version.is_none() || p.version == plugin.product_version))
        .or_else(|| products.iter().find(|p| named == Some(p.name.as_str())))
        .or_else(|| {
            let path = plugin.path.to_ascii_lowercase();
            products.iter().find(|p| p.location.as_deref().is_some_and(|l| !l.is_empty() && path.starts_with(&l.trim_end_matches('\\').to_ascii_lowercase())))
        })
}

/// What stopped an engine, from its error and this PC's facts: a registered plug-in the error names.
pub fn diagnose(probe: &Probe, error: &str) -> Option<Blocker> {
    let products = probe.products.as_deref().unwrap_or_default();
    let plugin = probe.plugins.as_deref().unwrap_or_default().iter().find(|p| !p.name.is_empty() && error.contains(&p.name))?;
    let product = product_of(plugin, products);
    let label = product.map(|p| p.name.clone()).or_else(|| plugin.product_name.clone().filter(|n| !n.is_empty())).unwrap_or_else(|| plugin.name.clone());
    if !probe.hostname.is_ascii() {
        let pending = probe.pending_hostname.clone().filter(|p| !p.is_empty() && *p != probe.hostname && p.is_ascii());
        return Some(Blocker::HostName { plugin: label, hostname: probe.hostname.clone(), suggested: ascii_name(&probe.hostname), pending });
    }
    Some(Blocker::Plugin { plugin: label, product: product.filter(|p| p.msi && is_product_code(&p.code)).cloned() })
}

/// An ASCII computer name close to `name`: dashes and spaces become hyphens and other characters
/// go. Windows keeps computer names to 15 characters.
pub fn ascii_name(name: &str) -> Option<String> {
    let mut out = String::new();
    for c in name.chars() {
        let next = match c {
            c if c.is_ascii_alphanumeric() => Some(c),
            '-' | '_' | ' ' | '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{FE58}' | '\u{FE63}' | '\u{FF0D}' => Some('-'),
            _ => None,
        };
        if let Some(n) = next
            && !(n == '-' && (out.is_empty() || out.ends_with('-')))
        {
            out.push(n);
        }
    }
    let out: String = out.chars().take(15).collect::<String>().trim_end_matches('-').to_string();
    valid_name(&out).then_some(out)
}

/// A name Windows accepts for a computer: 1 to 15 letters, digits and inner hyphens, not only digits.
pub fn valid_name(name: &str) -> bool {
    (1..=15).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.chars().all(|c| c.is_ascii_digit())
}

/// A Windows Installer product code, like `{AEC7B881-1F9F-4919-825D-1A37A7543FFF}`.
pub fn is_product_code(code: &str) -> bool {
    let Some(inner) = code.strip_prefix('{').and_then(|c| c.strip_suffix('}')) else { return false };
    let groups: Vec<&str> = inner.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]) && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Windows' "the user said no" exit codes: a declined permission prompt (`ERROR_CANCELLED`) and a
/// cancelled installer (`ERROR_INSTALL_USEREXIT`).
const CANCELLED: [i32; 2] = [1223, 1602];
/// Windows Installer finished and needs a restart.
const RESTART_NEEDED: [i32; 2] = [3010, 1641];

async fn exit_code(exe: &Path, args: &[String], timeout: Duration) -> EngineResult<i32> {
    let output = cli::finish(cli::command(exe, args).spawn()?, timeout, None).await?;
    Ok(output.status.code().unwrap_or(-1))
}

/// Renames this PC to `name`, after Windows asks for permission. The new name applies at the next restart.
#[crate::telemetry::command]
pub async fn host_rename(name: String) -> EngineResult<()> {
    if !valid_name(&name) {
        return Err(EngineError::InvalidInput("Use 1 to 15 letters, digits and hyphens, not only digits.".into()));
    }
    let powershell = cli::find_executable("powershell", &[r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"]).ok_or_else(|| EngineError::Unsupported("PowerShell isn't available.".into()))?;
    // `name` is only letters, digits and hyphens, so it's safe inside the elevated command.
    let script = format!(
        "try {{ $p = Start-Process -FilePath powershell.exe -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-Command','Rename-Computer -NewName {name} -Force -ErrorAction Stop'; exit $p.ExitCode }} catch {{ if ($_.Exception.NativeErrorCode -eq 1223) {{ exit 1223 }}; exit 1 }}"
    );
    match exit_code(&powershell, &strings(&["-NoProfile", "-NonInteractive", "-Command", &script]), Duration::from_secs(10 * 60)).await? {
        0 => Ok(()),
        code if CANCELLED.contains(&code) => Err(EngineError::Cancelled),
        code => Err(EngineError::Command { message: "Windows didn't rename this PC.".into(), detail: Some(format!("Rename-Computer exited with {code}")) }),
    }
}

/// Restarts Windows now. Only ever run from an explicit, confirmed user action.
#[crate::telemetry::command]
pub async fn host_restart() -> EngineResult<()> {
    let shutdown = cli::find_executable("shutdown", &[r"C:\Windows\System32\shutdown.exe"]).ok_or_else(|| EngineError::Unsupported("shutdown.exe isn't available.".into()))?;
    cli::run(&shutdown, &strings(&["/r", "/t", "0"]), Duration::from_secs(30)).await.map(drop)
}

/// Repairs a WSL plug-in's Windows Installer product, which reinstalls its files. Windows asks for
/// permission.
#[crate::telemetry::command]
pub async fn wsl_plugin_repair(state: tauri::State<'_, AppState>, code: String, job_id: String, on_output: Channel<String>) -> EngineResult<()> {
    if !is_product_code(&code) {
        return Err(EngineError::InvalidInput("That isn't a Windows Installer product code.".into()));
    }
    let token = state.start_job(&job_id)?;
    let log = |line: &str| drop(on_output.send(line.to_string()));
    log("Repairing the plug-in. Windows may ask for permission.");
    let args = vec!["/fa".to_string(), code, "/passive".into(), "/norestart".into()];
    let result = tokio::select! {
        r = exit_code(Path::new("msiexec.exe"), &args, Duration::from_secs(30 * 60)) => r,
        () = token.cancelled() => Err(EngineError::Cancelled),
    };
    state.finish_job(&job_id);
    match result? {
        0 => Ok(()),
        code if RESTART_NEEDED.contains(&code) => {
            log("Repaired. Restart Windows to finish.");
            Ok(())
        }
        code if CANCELLED.contains(&code) => Err(EngineError::Cancelled),
        code => Err(EngineError::Command { message: "Windows Installer couldn't repair the plug-in.".into(), detail: Some(format!("msiexec exited with {code}")) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERROR: &str = "A fatal error was returned by plugin 'DefenderforEndpointPlug-in'";

    fn probe(hostname: &str, pending: Option<&str>) -> Probe {
        let json = serde_json::json!({
            "hostname": hostname,
            "pendingHostname": pending,
            "plugins": [{ "name": "DefenderforEndpointPlug-in", "path": "C:\\Program Files\\MDE WSL\\plug-in\\DefenderforEndpointPlug-in.dll", "productName": "Microsoft Defender for Endpoint plug-in for WSL", "productVersion": "2.26.1102.1" }],
            "products": [
                { "code": "{11111111-2222-3333-4444-555555555555}", "name": "Something else", "version": "1.0", "msi": true, "location": "C:\\Program Files\\Other" },
                { "code": "{AEC7B881-1F9F-4919-825D-1A37A7543FFF}", "name": "Microsoft Defender for Endpoint plug-in for WSL", "version": "2.26.1102.1", "msi": true, "location": "" }
            ]
        });
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_plugin_failing_on_a_non_ascii_name_asks_for_a_rename() {
        let blocker = diagnose(&probe("Pine\u{2014}Tower", Some("Pine\u{2014}Tower")), ERROR).unwrap();
        assert_eq!(
            blocker,
            Blocker::HostName { plugin: "Microsoft Defender for Endpoint plug-in for WSL".into(), hostname: "Pine\u{2014}Tower".into(), suggested: Some("Pine-Tower".into()), pending: None }
        );
        assert!(blocker.explain().contains("Rename the PC to Pine-Tower"));
    }

    #[test]
    fn a_rename_waiting_for_a_restart_asks_for_the_restart() {
        let blocker = diagnose(&probe("Pine\u{2014}Tower", Some("Pine-Tower")), ERROR).unwrap();
        assert!(matches!(&blocker, Blocker::HostName { pending: Some(p), .. } if p == "Pine-Tower"));
        assert!(blocker.explain().contains("Restart Windows"));
    }

    #[test]
    fn a_plugin_failing_otherwise_offers_its_repair() {
        let Some(Blocker::Plugin { product: Some(product), .. }) = diagnose(&probe("Pine-Tower", None), ERROR) else { panic!("a repairable plug-in") };
        assert_eq!(product.code, "{AEC7B881-1F9F-4919-825D-1A37A7543FFF}", "matched by the DLL's product name, not the unrelated entry");
    }

    #[test]
    fn an_error_naming_no_registered_plugin_is_left_alone() {
        assert_eq!(diagnose(&probe("Pine\u{2014}Tower", None), "Error code: E_UNEXPECTED"), None);
        assert_eq!(diagnose(&Probe::default(), ERROR), None, "nothing registered");
        assert_eq!(serde_json::from_str::<Probe>(r#"{"hostname":"PC","pendingHostname":null,"plugins":null,"products":null}"#).map(|p| diagnose(&p, ERROR)).unwrap(), None);
    }

    #[test]
    fn wsls_plugins_come_from_the_registry_and_gate_the_probe() {
        use crate::policy::{RegKey, RegValue};
        let dll = r"C:\Program Files\MDE WSL\plug-in\DefenderforEndpointPlug-in.dll";
        let key = RegKey {
            values: vec![
                ("DefenderforEndpointPlug-in".into(), RegValue::Sz(dll.into())),
                (String::new(), RegValue::Sz("the key's default value".into())),
                ("NotAPath".into(), RegValue::Dword(1)),
            ],
            keys: Vec::new(),
        };
        let plugins = plugins_from_registry(&key);
        assert_eq!(plugins, [("DefenderforEndpointPlug-in".to_string(), dll.to_string())]);
        assert_eq!(named_plugin(&plugins, ERROR), Some("DefenderforEndpointPlug-in"), "WSL's error names the plug-in, so the probe runs");
        assert_eq!(named_plugin(&plugins, "Error code: E_UNEXPECTED"), None, "any other failure shows its reason without the probe");
        assert_eq!(named_plugin(&[], ERROR), None, "with no plug-ins registered nothing can be blamed");
    }

    /// Every engine failure used to start a PowerShell probe of installed programs before its
    /// reason showed.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_failure_that_names_no_plugin_starts_nothing() {
        let before = crate::telemetry::since(0).last().map_or(0, |c| c.id);
        assert_eq!(blocker_for("Cannot connect to the Docker daemon. Is the docker daemon running?").await, None);
        let started: Vec<String> = crate::telemetry::since(before).into_iter().filter(|c| c.detail.contains("Lxss")).map(|c| c.detail).collect();
        assert!(started.is_empty(), "the failure started {started:?}");
    }

    #[test]
    fn suggests_an_ascii_computer_name() {
        assert_eq!(ascii_name("Pine\u{2014}Tower").as_deref(), Some("Pine-Tower"));
        assert_eq!(ascii_name("Café \u{2013} Büro").as_deref(), Some("Caf-Bro"));
        assert_eq!(ascii_name("A-very-long-machine-name").as_deref(), Some("A-very-long-mac"));
        assert_eq!(ascii_name("\u{2014}12345\u{2014}"), None, "only digits isn't allowed");
        assert_eq!(ascii_name("日本"), None);
    }

    #[test]
    fn checks_names_and_product_codes_before_running_anything() {
        assert!(valid_name("Pine-Tower"));
        for bad in ["", "-pc", "pc-", "1234", "pc;calc", "a b", "Sixteen-chars-xx"] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(is_product_code("{AEC7B881-1F9F-4919-825D-1A37A7543FFF}"));
        for bad in ["AEC7B881-1F9F-4919-825D-1A37A7543FFF", "{AEC7B881-1F9F-4919-825D-1A37A7543FF}", "{AEC7B881-1F9F-4919-825D-1A37A7543FFG}", "{x} /qn"] {
            assert!(!is_product_code(bad), "{bad}");
        }
    }
}
