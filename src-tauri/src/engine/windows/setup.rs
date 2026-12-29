//! Setting up Windows containers, shown as a timeline of what this PC has and what Set Up changes:
//!
//! 1. the Windows edition, which has to have the Containers feature;
//! 2. the Containers feature, turned on with administrator rights (Windows restarts to finish);
//! 3. Hyper-V, for Hyper-V isolation, only if you ask for it;
//! 4. Docker's Windows engine, downloaded from its pinned URL into Quayside's tools folder and
//!    checked against its SHA-256;
//! 5. the service, `quayside-windows-engine`, listening on `\\.\pipe\quayside_windows_engine`.
//!
//! Everything that needs an administrator runs in one elevated PowerShell script that Quayside
//! writes in full and passes inline (`wsldoctor::elevate`), so Windows asks once. The script copies
//! the engine into Program Files and checks each copy's SHA-256 there, where your own account
//! can't change it, before registering the service. Removing reverses it.
//!
//! The data root, in ProgramData, is a folder any account can make first. The script reuses it
//! only if it's a real folder (not a link) that only SYSTEM and Administrators own and can open,
//! read from one handle that never follows links; otherwise it's moved aside, kept for you to look
//! through, and a new one is made with those permissions in the same call that creates it. The same
//! goes for `config` inside it, and `daemon.json` is written fresh every time. Removal deletes the
//! data root only when it passes that check, with `rd /s /q`, which deletes links inside it without
//! following them.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::{
    PIPE, Pipe, Record, SERVICE, SETUP_REASON, check_on, data_root, docker_prefix, host,
    host::{Account, FeatureState, HostFacts, Probe},
    program_dir, registered, tools_dir,
};
use crate::{
    dockertools,
    engine::{
        cli,
        error::{EngineError, EngineResult},
        model::EngineKind,
        strings,
    },
    state::AppState,
    wsldoctor::elevate::{self, ps_quote},
};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepId {
    Edition,
    Containers,
    Hyperv,
    Engine,
    Service,
}

/// A step's lamp: done, still to do, needs attention, can't be done, or left off on purpose.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Lamp {
    Ok,
    Todo,
    Warn,
    Fail,
    Off,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub label: String,
    pub value: String,
}

fn fact(label: &str, value: impl Into<String>) -> Fact {
    Fact { label: label.into(), value: value.into() }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: StepId,
    pub title: &'static str,
    pub lamp: Lamp,
    /// What's true now, in a sentence.
    pub result: String,
    /// What Quayside read to say so.
    pub evidence: Vec<Fact>,
}

/// Where setup stands, which picks the banner and its button.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Verdict {
    /// This PC can't run Windows containers.
    Blocked {
        reason: String,
    },
    /// Set Up makes the changes listed.
    Setup,
    /// Windows restarts to finish turning on a feature.
    Restart,
    /// Set up; the service is stopped until Quayside needs it.
    Stopped,
    Ready {
        version: String,
    },
    /// Set up, but the engine can't be used as it is.
    Broken {
        reason: String,
    },
    /// Set up, but something other than the engine's service holds its pipe's name. Setting up again
    /// doesn't change that, so the page offers no Set Up, only the reason.
    Held {
        reason: String,
    },
}

/// One thing Set Up changes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub text: String,
    /// Needs administrator rights.
    pub admin: bool,
    /// Windows restarts to finish it.
    pub restart: bool,
}

fn change(text: impl Into<String>, admin: bool, restart: bool) -> Change {
    Change { text: text.into(), admin, restart }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineFacts {
    pub service: &'static str,
    pub pipe: &'static str,
    pub program_dir: String,
    pub data_root: String,
    /// The version Set Up installs.
    pub pinned: String,
    /// The version installed, if any.
    pub installed: Option<String>,
    pub download: Option<String>,
    pub sha256: Option<String>,
    /// The account given the pipe, once set up.
    pub account: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub host: HostFacts,
    pub steps: Vec<Step>,
    pub verdict: Verdict,
    /// What Set Up changes now, in order.
    pub changes: Vec<Change>,
    /// Turning on Hyper-V, which Set Up does only when asked; None when it's on or can't be.
    pub hyperv_change: Option<Change>,
    /// Which isolation containers can use here.
    pub process: bool,
    pub hyperv: bool,
    pub engine: EngineFacts,
    /// What the setup or removal that just ran did with folders it didn't trust. Only on the
    /// status those return; reading the timeline again doesn't repeat it.
    pub notes: Vec<String>,
}

/// Everything `build` reads, gathered by `status`.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub host: HostFacts,
    pub blocked: Option<String>,
    pub probe: Option<Probe>,
    pub record: Record,
    pub binaries: bool,
    pub registered: bool,
    pub pipe: Option<Pipe>,
    pub version: Option<String>,
    pub reboot_pending: bool,
}

const MB: f64 = 1024.0 * 1024.0;
/// Docker's Windows zip, as pinned; it's the same size on x64 and Arm64 within a few MB.
const DOWNLOAD_MB: f64 = 54_092_216.0 / MB;

/// The timeline, verdict and changes for what `input` says. Pure, so tests pin every state.
pub fn build(input: &Input) -> Status {
    let h = &input.host;
    let pinned = dockertools::windows_engine_version().to_string();
    let probe = input.probe.clone().unwrap_or_default();
    let read = input.probe.is_some();
    let answering = input.pipe == Some(Pipe::Open) && input.version.is_some();
    // A running engine is proof enough the Containers feature is on.
    let containers = if answering && probe.containers == FeatureState::Unknown { FeatureState::On } else { probe.containers };
    let restart = input.record.restart_pending && input.reboot_pending;
    let outdated = input.record.installed() && input.record.version != pinned;
    let installed = input.registered && input.binaries && !outdated;

    let edition = match &input.blocked {
        Some(reason) => Step { id: StepId::Edition, title: "Windows edition", lamp: Lamp::Fail, result: reason.clone(), evidence: host_evidence(h) },
        None => Step {
            id: StepId::Edition,
            title: "Windows edition",
            lamp: Lamp::Ok,
            result: format!("{} runs Windows containers.", h.product),
            evidence: host_evidence(h),
        },
    };
    let blocked = input.blocked.is_some();
    let containers_step = Step {
        id: StepId::Containers,
        title: "Containers feature",
        evidence: vec![fact("Windows feature", "Containers"), fact("State", feature_word(containers, read))],
        ..match (blocked, containers, restart) {
            (true, ..) => lamp(Lamp::Off, "Not available here."),
            (_, FeatureState::On, _) => lamp(Lamp::Ok, "On."),
            (_, _, true) => lamp(Lamp::Warn, "Turned on. Windows restarts to finish."),
            (_, FeatureState::Absent, _) => lamp(Lamp::Fail, "This edition of Windows doesn't have it."),
            (_, FeatureState::Off, _) => lamp(Lamp::Todo, "Off. Set Up turns it on, and Windows restarts to finish."),
            (_, FeatureState::Unknown, _) => lamp(Lamp::Warn, "Quayside couldn't read it. Set Up turns it on if it's off."),
        }
        .with(StepId::Containers)
    };
    let hyperv_step = Step {
        id: StepId::Hyperv,
        title: "Hyper-V (optional)",
        evidence: vec![
            fact("Windows feature", "Microsoft-Hyper-V"),
            fact("State", feature_word(probe.hyperv, read)),
            fact("Hypervisor running", probe.hypervisor.map_or("Unknown", |on| if on { "Yes" } else { "No" })),
        ],
        ..match (blocked, probe.hyperv, restart && input.record.hyperv) {
            (true, ..) => lamp(Lamp::Off, "Not available here."),
            (_, FeatureState::On, _) => lamp(Lamp::Ok, "On. Containers can use Hyper-V isolation, so images built for older Windows run too."),
            (_, _, true) => lamp(Lamp::Warn, "Turned on. Windows restarts to finish."),
            (_, FeatureState::Absent, _) => lamp(Lamp::Off, "This edition of Windows doesn't have it, so containers use process isolation only."),
            (_, FeatureState::Off, _) => {
                lamp(Lamp::Off, "Off. Containers use process isolation, which runs images built for this PC's Windows. Turn it on to run older images too.")
            }
            (_, FeatureState::Unknown, _) => lamp(Lamp::Off, "Quayside couldn't read it. Containers use process isolation."),
        }
        .with(StepId::Hyperv)
    };
    let download = dockertools::windows_engine_download(h.rust_arch());
    let engine_step = Step {
        id: StepId::Engine,
        title: "Docker's Windows engine",
        evidence: [
            Some(fact("Version", pinned.clone())),
            download.as_ref().map(|d| fact("From", d.url.clone())),
            download.as_ref().map(|d| fact("SHA-256", d.sha256)),
            Some(fact("Tools folder", if input.binaries { "Checked against its pins" } else { "Not downloaded yet" })),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ..match (blocked, input.binaries, outdated) {
            (true, ..) => lamp(Lamp::Off, "Not available here."),
            (_, _, true) => lamp(Lamp::Warn, format!("Docker {} is installed. Quayside now pins {pinned}; Set Up updates it.", input.record.version)),
            (_, true, _) => lamp(Lamp::Ok, format!("Docker {pinned} for Windows, checked against its pinned SHA-256.")),
            (_, false, _) => lamp(
                Lamp::Todo,
                format!(
                    "Set Up downloads Docker {pinned} for Windows ({DOWNLOAD_MB:.0} MB) from download.docker.com and checks it against its pinned SHA-256."
                ),
            ),
        }
        .with(StepId::Engine)
    };
    let service_step = Step {
        id: StepId::Service,
        title: "Engine service",
        evidence: vec![fact("Service", SERVICE), fact("Pipe", PIPE), fact("Starts", "When Quayside needs it")],
        ..match (blocked, input.registered, &input.pipe) {
            (true, ..) => lamp(Lamp::Off, "Not available here."),
            (_, false, _) => lamp(Lamp::Todo, format!("Set Up registers {SERVICE}, which starts only when Quayside needs it.")),
            (_, true, Some(Pipe::Denied)) => lamp(Lamp::Fail, "Another account on this PC set it up, so this account can't use its pipe."),
            (_, true, Some(Pipe::Taken(who))) => lamp(Lamp::Fail, format!("{who} holds its pipe instead of the engine, so Quayside sends it nothing.")),
            (_, true, Some(Pipe::Open)) if answering => lamp(Lamp::Ok, format!("Running Docker Engine {}.", input.version.clone().unwrap_or_default())),
            (_, true, Some(Pipe::Open)) => lamp(Lamp::Warn, "Its pipe is open, but the engine didn't answer."),
            (_, true, _) if restart => lamp(Lamp::Off, "Registered. It starts after Windows restarts."),
            (_, true, _) => lamp(Lamp::Off, "Stopped. Quayside starts it when you use Windows containers."),
        }
        .with(StepId::Service)
    };

    let verdict = if let Some(reason) = &input.blocked {
        Verdict::Blocked { reason: reason.clone() }
    } else if containers == FeatureState::Absent {
        Verdict::Blocked { reason: format!("{} doesn't have Windows' Containers feature.", h.product) }
    } else if restart {
        Verdict::Restart
    } else if !installed || containers == FeatureState::Off {
        Verdict::Setup
    } else {
        match (&input.pipe, &input.version) {
            (Some(Pipe::Denied), _) => {
                Verdict::Broken { reason: "Another account on this PC set up the Windows engine. Set it up again from this account to use it here.".into() }
            }
            (Some(Pipe::Taken(who)), _) => Verdict::Held { reason: super::taken_reason(who) },
            (Some(Pipe::Open), Some(version)) => Verdict::Ready { version: version.clone() },
            (Some(Pipe::Open), None) => Verdict::Broken { reason: "The engine's pipe is open but it didn't answer. Restart it, or set it up again.".into() },
            _ => Verdict::Stopped,
        }
    };

    let mut changes = Vec::new();
    if !blocked {
        if !input.binaries || outdated {
            changes.push(change(
                format!(
                    "Download Docker {pinned} for Windows ({DOWNLOAD_MB:.0} MB) from download.docker.com into Quayside's tools folder, and check its SHA-256."
                ),
                false,
                false,
            ));
        }
        if matches!(containers, FeatureState::Off | FeatureState::Unknown) && !restart {
            changes.push(change("Turn on Windows' Containers feature.", true, true));
        }
        if !installed {
            changes.push(change(
                format!("Copy the engine into {}, where only administrators can change it, and check its SHA-256 there.", program_dir().display()),
                true,
                false,
            ));
            changes.push(change(format!("Register the service {SERVICE}, listening on {PIPE}. It starts only when Quayside needs it."), true, false));
            changes.push(change(
                format!("Keep its images, containers and volumes in {}, which only administrators can change. A folder there that others can change, or a link, is moved aside first.", data_root().display()),
                true,
                false,
            ));
            changes.push(change(
                "Let your account start and stop the service and use its pipe, so Quayside never asks for administrator rights again.",
                true,
                false,
            ));
        }
    }
    let hyperv_change = (!blocked && probe.hyperv == FeatureState::Off && !(restart && input.record.hyperv))
        .then(|| change("Turn on Hyper-V, so containers can use Hyper-V isolation.", true, true));

    Status {
        host: h.clone(),
        steps: vec![edition, containers_step, hyperv_step, engine_step, service_step],
        verdict,
        changes,
        hyperv_change,
        process: !blocked,
        hyperv: !blocked && probe.hyperv == FeatureState::On,
        engine: EngineFacts {
            service: SERVICE,
            pipe: PIPE,
            program_dir: program_dir().display().to_string(),
            data_root: data_root().display().to_string(),
            pinned,
            installed: input.record.installed().then(|| input.record.version.clone()),
            download: download.as_ref().map(|d| d.url.clone()),
            sha256: download.map(|d| d.sha256.to_string()),
            account: Some(input.record.account.clone()).filter(|a| !a.is_empty()),
        },
        notes: Vec::new(),
    }
}

/// A step's lamp and result, before its id, title and evidence are added.
struct Partial {
    lamp: Lamp,
    result: String,
}

fn lamp(lamp: Lamp, result: impl Into<String>) -> Partial {
    Partial { lamp, result: result.into() }
}

impl Partial {
    fn with(self, id: StepId) -> Step {
        Step { id, title: "", lamp: self.lamp, result: self.result, evidence: Vec::new() }
    }
}

fn feature_word(state: FeatureState, read: bool) -> &'static str {
    match state {
        FeatureState::On => "On",
        FeatureState::Off => "Off",
        FeatureState::Absent => "Not in this edition",
        FeatureState::Unknown if read => "Unknown",
        FeatureState::Unknown => "Not read",
    }
}

fn host_evidence(h: &HostFacts) -> Vec<Fact> {
    [
        Some(fact("Windows", h.product.clone())),
        Some(fact("Edition", h.edition.clone())).filter(|f| !f.value.is_empty()),
        h.release.clone().map(|r| fact("Release", r)),
        Some(fact("Build", h.version())),
        Some(fact(
            "Architecture",
            if h.arch == "arm64" {
                "Arm64"
            } else if h.arch == "x64" {
                "x64"
            } else {
                h.arch.as_str()
            },
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Reads everything the timeline shows. The probe of Windows' features takes a second or two and
/// is kept for ten minutes unless `fresh`.
pub async fn status(fresh: bool) -> EngineResult<Status> {
    check_on()?;
    let data_dir = super::data_dir().ok_or_else(|| EngineError::Io("Quayside's data folder isn't set.".into()))?;
    let facts = host::facts();
    let blocked = host::blocker(&facts);
    let probe = match blocked {
        Some(_) => None,
        None => host::probe(fresh).await.ok(),
    };
    let record = Record::load(data_dir);
    let registered = registered();
    let mut pipe = None;
    let mut version = None;
    if registered {
        let found = super::pipe().await;
        let open = found == Pipe::Open;
        pipe = Some(found);
        if open && let Some(exe) = super::cli_path(data_dir) {
            let mut args = docker_prefix();
            args.extend(strings(&["version", "--format", "{{.Server.Version}}"]));
            version = cli::run(&exe, &args, Duration::from_secs(20)).await.ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        }
    }
    let binaries = dockertools::windows_engine_current(&tools_dir(data_dir), facts.rust_arch());
    Ok(build(&Input { host: facts, blocked, probe, record, binaries, registered, pipe, version, reboot_pending: super::reboot_pending() }))
}

// ───────────── The administrator step ─────────────

/// What the administrator step does.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminPlan {
    pub containers: bool,
    pub hyperv: bool,
    pub install: Option<Install>,
}

impl AdminPlan {
    pub fn is_empty(&self) -> bool {
        !self.containers && !self.hyperv && self.install.is_none()
    }
}

/// Copying the engine into Program Files and registering its service.
#[derive(Clone, Debug, PartialEq)]
pub struct Install {
    /// Quayside's tools folder, with the checked programs.
    pub source: PathBuf,
    pub program_dir: PathBuf,
    pub data_root: PathBuf,
    pub account: Account,
    /// The engine's programs and their pinned SHA-256, which the copies have to match.
    pub files: Vec<(&'static str, &'static str)>,
}

/// A path the script may name: absolute, with nothing that could end a quoted string.
fn check_path(path: &Path) -> EngineResult<String> {
    let text = path.to_str().ok_or_else(|| EngineError::InvalidInput("A folder's path isn't text Windows can pass on.".into()))?;
    if !path.is_absolute() || text.chars().any(|c| c.is_control() || c == '"') {
        return Err(EngineError::InvalidInput(format!("{text} isn't a folder Quayside can hand to the administrator step.")));
    }
    Ok(ps_quote(text))
}

/// `Run`: a native program whose output is kept and whose exit code fails the step. PowerShell
/// would otherwise stop on the first line a program writes to stderr.
const HELPERS: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Mark([string]$name, [string]$text) { [IO.File]::WriteAllText((Join-Path $dir $name), $text) }
function Run([string]$exe, [string[]]$params) { $ErrorActionPreference = 'Continue'; $out = (& $exe @params 2>&1 | Out-String).Trim(); if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $exe) exited with $LASTEXITCODE. $out" } }
"#;

/// The engine's folders, checked and made without following links. `Check` opens the path itself,
/// never a link's target, and reads what it is and who may open it from that one handle: `missing`,
/// `ok` for a folder only SYSTEM and Administrators own and appear in, or why not (`link`, `file`,
/// `open`, `owner <account>`, `entry <account>`, `unreadable`). `Make` creates a folder with only
/// those two in the same call, and fails when anything is already there. `Claim` keeps a folder
/// that passes, and otherwise moves what's there aside, kept with a timestamp, noting it in the
/// `moved` marker as `path|moved to|why`, and makes a new one.
const ROOT_HELPERS: &str = r#"Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
public static class QuaysideRoot {
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateFileW(string p, uint a, uint s, IntPtr sa, uint d, uint f, IntPtr t);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("kernel32.dll")] static extern bool GetFileInformationByHandle(IntPtr h, [Out] uint[] i);
  [DllImport("advapi32.dll")] static extern int GetSecurityInfo(IntPtr h, int t, int i, IntPtr o, IntPtr g, IntPtr d, IntPtr s, out IntPtr sd);
  [DllImport("advapi32.dll")] static extern int GetSecurityDescriptorLength(IntPtr sd);
  [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr p);
  [StructLayout(LayoutKind.Sequential)] struct SA { public int n; public IntPtr d; public int i; }
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CreateDirectoryW(string p, ref SA sa);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool MoveFileExW(string a, string b, int f);
  static bool Admin(SecurityIdentifier s) { return s != null && (s.Value == "S-1-5-18" || s.Value == "S-1-5-32-544"); }
  static string Name(SecurityIdentifier s) { if (s == null) return "nobody"; try { return s.Translate(typeof(NTAccount)).Value; } catch { return s.Value; } }
  public static string Check(string p) {
    IntPtr h = CreateFileW(p, 0x20080, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
    if (h == new IntPtr(-1)) { int e = Marshal.GetLastWin32Error(); return e == 2 || e == 3 ? "missing" : "unreadable"; }
    try {
      uint[] i = new uint[13];
      if (!GetFileInformationByHandle(h, i)) return "unreadable";
      if ((i[0] & 0x400) != 0) return "link";
      if ((i[0] & 0x10) == 0) return "file";
      IntPtr sd;
      if (GetSecurityInfo(h, 1, 5, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, out sd) != 0) return "unreadable";
      try {
        byte[] b = new byte[GetSecurityDescriptorLength(sd)];
        Marshal.Copy(sd, b, 0, b.Length);
        RawSecurityDescriptor r = new RawSecurityDescriptor(b, 0);
        if (!Admin(r.Owner)) return "owner " + Name(r.Owner);
        if (r.DiscretionaryAcl == null) return "open";
        foreach (GenericAce a in r.DiscretionaryAcl) { KnownAce k = a as KnownAce; if (k == null) return "open"; if (!Admin(k.SecurityIdentifier)) return "entry " + Name(k.SecurityIdentifier); }
        return "ok";
      } finally { LocalFree(sd); }
    } finally { CloseHandle(h); }
  }
  public static int Make(string p) {
    RawSecurityDescriptor r = new RawSecurityDescriptor("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
    byte[] b = new byte[r.BinaryLength];
    r.GetBinaryForm(b, 0);
    GCHandle g = GCHandle.Alloc(b, GCHandleType.Pinned);
    try { SA sa = new SA(); sa.n = Marshal.SizeOf(typeof(SA)); sa.d = g.AddrOfPinnedObject(); return CreateDirectoryW(p, ref sa) ? 0 : Marshal.GetLastWin32Error(); } finally { g.Free(); }
  }
  public static int Move(string a, string b) { return MoveFileExW(a, b, 0) ? 0 : Marshal.GetLastWin32Error(); }
}
'@
function Claim([string]$p) {
  for ($n = 0; $n -lt 3; $n++) {
    $why = [QuaysideRoot]::Check($p)
    if ($why -eq 'ok') { return }
    if ($why -ne 'missing') {
      $stamp = $p + '.moved-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
      $to = $stamp
      for ($k = 1; (($e = [QuaysideRoot]::Move($p, $to)) -eq 183 -or $e -eq 80) -and $k -le 20; $k++) { $to = "$stamp-$k" }
      if ($e) { throw "Windows couldn't move $p aside (error $e)." }
      [IO.File]::AppendAllText((Join-Path $dir 'moved'), "$p|$to|$why`n")
    }
    $e = [QuaysideRoot]::Make($p)
    if (-not $e) { return }
    if ($e -ne 183) { throw "Windows couldn't make $p (error $e)." }
  }
  throw "Something else kept making $p while setup ran."
}
"#;

/// Makes the engine's data root and `config` as `ROOT_HELPERS` says, and writes `daemon.json`
/// fresh: deleting first removes a link there rather than writing through it.
const CLAIM_ROOT: &str = r#"  Claim $root
  $conf = Join-Path $root 'config'
  Claim $conf
  $json = Join-Path $conf 'daemon.json'
  [IO.File]::Delete($json)
  [IO.File]::WriteAllText($json, '{}')
"#;

/// Deletes the data root when it passes `Check`, with `rd /s /q`, which deletes a link inside it
/// rather than what it points to; the path reaches cmd through the environment, so nothing in it is
/// read as a command. One that doesn't pass is left as it is, noted in `kept` with why.
const REMOVE_ROOT: &str = r#"  Mark 'step' 'data'
  $why = [QuaysideRoot]::Check($root)
  if ($why -eq 'ok') {
    $env:QUAYSIDE_ROOT = $root
    & { $ErrorActionPreference = 'Continue'; & cmd.exe /d /c rd /s /q '"%QUAYSIDE_ROOT%"' 2>&1 | Out-Null }
    if ([QuaysideRoot]::Check($root) -ne 'missing') { Mark 'left' $root }
  } elseif ($why -ne 'missing') { Mark 'kept' "$root|$why" }
"#;

/// The script that sets up what `plan` says, reporting to the marker folder `dir`: `started` once
/// you approve, `step` as it goes, and `result` at the end: `done`, `restart`, `checksum: <file>
/// <expected> <actual>` or `failed: <message>`.
pub fn setup_script(plan: &AdminPlan, dir: &Path) -> EngineResult<String> {
    let helpers = if plan.install.is_some() { ROOT_HELPERS } else { "" };
    let mut s = format!("$dir = {}\n{HELPERS}{helpers}Mark 'started' \"$PID\"\n$restart = $false\ntry {{\n", check_path(dir)?);
    for (on, step, feature) in [(plan.containers, "containers", "Containers"), (plan.hyperv, "hyperv", "Microsoft-Hyper-V")] {
        if on {
            s.push_str(&format!(
                "  Mark 'step' '{step}'\n  if ((Enable-WindowsOptionalFeature -Online -FeatureName '{feature}' -All -NoRestart -WarningAction SilentlyContinue).RestartNeeded) {{ $restart = $true }}\n"
            ));
        }
    }
    if let Some(install) = &plan.install {
        let account = host::checked(install.account.clone())?;
        let files: Vec<String> = install.files.iter().map(|(file, sha)| format!("@('{file}', '{sha}')")).collect();
        s.push_str(&format!(
            r#"  Mark 'step' 'engine'
  $svc = '{SERVICE}'
  $src = {src}
  $bin = {bin}
  $root = {root}
  $dockerd = Join-Path $bin 'dockerd.exe'
  if (Get-Service -Name $svc -ErrorAction SilentlyContinue) {{
    Stop-Service -Name $svc -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $dockerd) {{ Run $dockerd @('--unregister-service', '--service-name', $svc) }} else {{ Run 'sc.exe' @('delete', $svc) }}
  }}
  Remove-Item -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\EventLog\Application\$svc" -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force -Path $bin | Out-Null
  foreach ($f in @({files})) {{
    $to = Join-Path $bin $f[0]
    Copy-Item -LiteralPath (Join-Path $src $f[0]) -Destination $to -Force
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $to).Hash.ToLowerInvariant()
    if ($got -ne $f[1]) {{ Remove-Item -LiteralPath $to -Force; Mark 'result' ('checksum: ' + $f[0] + ' ' + $f[1] + ' ' + $got); exit 2 }}
  }}
{CLAIM_ROOT}  Run $dockerd @('--register-service', '--service-name', $svc, '-H', 'npipe:////./pipe/quayside_windows_engine', '--data-root', $root, '--exec-root', (Join-Path $root 'exec-root'), '--pidfile', (Join-Path $root 'dockerd.pid'), '--config-file', $json, '--group', {name}, '--exec-opt', 'isolation=process')
  Run 'sc.exe' @('config', $svc, 'start=', 'demand', 'DisplayName=', 'Quayside Windows Engine')
  Run 'sc.exe' @('description', $svc, 'Docker''s Windows engine for Quayside. Quayside starts it when you use Windows containers.')
  $sd = ((& sc.exe sdshow $svc) | Out-String) -replace '\s', ''
  $ace = '(A;;CCLCSWRPWPLOCRRC;;;{sid})'
  if (-not $sd.Contains($ace)) {{
    $at = $sd.IndexOf('S:')
    if ($at -ge 0) {{ $sd = $sd.Insert($at, $ace) }} else {{ $sd = $sd + $ace }}
    Run 'sc.exe' @('sdset', $svc, $sd)
  }}
"#,
            src = check_path(&install.source)?,
            bin = check_path(&install.program_dir)?,
            root = check_path(&install.data_root)?,
            files = files.join(", "),
            name = ps_quote(&account.name),
            sid = account.sid,
        ));
    }
    s.push_str("} catch { Mark 'result' ('failed: ' + $_.Exception.Message); exit 1 }\nMark 'result' $(if ($restart) { 'restart' } else { 'done' })\nexit 0\n");
    Ok(s)
}

/// The script that removes the service and the engine's programs, and with `data`, its images,
/// containers and volumes. Windows' features stay as they are: other programs may use them.
pub fn remove_script(program_dir: &Path, data_root: &Path, data: bool, dir: &Path) -> EngineResult<String> {
    let helpers = if data { ROOT_HELPERS } else { "" };
    let mut s = format!(
        r#"$dir = {dir}
{HELPERS}{helpers}Mark 'started' "$PID"
try {{
  $svc = '{SERVICE}'
  $bin = {bin}
  $root = {root}
  $dockerd = Join-Path $bin 'dockerd.exe'
  Mark 'step' 'service'
  if (Get-Service -Name $svc -ErrorAction SilentlyContinue) {{
    Stop-Service -Name $svc -Force -ErrorAction SilentlyContinue
    if (Test-Path -LiteralPath $dockerd) {{ Run $dockerd @('--unregister-service', '--service-name', $svc) }} else {{ Run 'sc.exe' @('delete', $svc) }}
  }}
  Remove-Item -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\EventLog\Application\$svc" -Recurse -Force -ErrorAction SilentlyContinue
  Mark 'step' 'files'
  if (Test-Path -LiteralPath $bin) {{ Remove-Item -LiteralPath $bin -Recurse -Force }}
"#,
        dir = check_path(dir)?,
        bin = check_path(program_dir)?,
        root = check_path(data_root)?,
    );
    if data {
        s.push_str(REMOVE_ROOT);
    }
    s.push_str("} catch { Mark 'result' ('failed: ' + $_.Exception.Message); exit 1 }\nMark 'result' 'done'\nexit 0\n");
    Ok(s)
}

/// Only the data root's part of setup (`claim`) or of removal, on `root`, for the live tests,
/// which run it on a folder of their own.
#[cfg(test)]
pub fn root_script(claim: bool, root: &Path, dir: &Path) -> EngineResult<String> {
    Ok(format!(
        "$dir = {dir}\n{HELPERS}{ROOT_HELPERS}$root = {root}\ntry {{\n{part}}} catch {{ Mark 'result' ('failed: ' + $_.Exception.Message); exit 1 }}\nMark 'result' 'done'\nexit 0\n",
        dir = check_path(dir)?,
        root = check_path(root)?,
        part = if claim { CLAIM_ROOT } else { REMOVE_ROOT },
    ))
}

/// How the administrator step ended.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ended {
    pub code: Option<i32>,
    pub result: Option<String>,
    /// A folder Windows couldn't delete.
    pub left: Option<String>,
    /// Folders setup found unsafe to reuse and moved aside: where each was, where it went, and why.
    pub moved: Vec<(String, String, String)>,
    /// The data root, left as it is because it failed the check, and why.
    pub kept: Option<(String, String)>,
}

impl Ended {
    pub fn read(dir: &Path, code: Option<i32>) -> Ended {
        let text = |name: &str| std::fs::read_to_string(dir.join(name)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        let moved = text("moved")
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut parts = line.trim().splitn(3, '|');
                Some((parts.next()?.to_string(), parts.next()?.to_string(), parts.next()?.to_string()))
            })
            .collect();
        let kept = text("kept").and_then(|t| t.split_once('|').map(|(path, why)| (path.to_string(), why.to_string())));
        Ended { code, result: text("result"), left: text("left"), moved, kept }
    }

    /// What setup or removal did with folders it didn't trust, one sentence each.
    pub fn notes(&self) -> Vec<String> {
        let mut notes: Vec<String> = self
            .moved
            .iter()
            .map(|(from, to, why)| {
                format!("{from} wasn't safe to reuse: {}. Setup moved it to {to} and made a new one. Quayside doesn't use what's in it; look through it, then delete it.", unsafe_because(why))
            })
            .collect();
        if let Some((root, why)) = &self.kept {
            notes.push(format!("Quayside didn't delete {root}: {}. Check what's in it, then delete it yourself.", unsafe_because(why)));
        }
        notes
    }

    /// Whether Windows needs a restart to finish, or why the step failed.
    pub fn outcome(&self) -> EngineResult<bool> {
        match (self.code, self.result.as_deref()) {
            (Some(elevate::DECLINED), _) => {
                Err(EngineError::Command { message: "Windows didn't get administrator approval, so nothing changed.".into(), detail: None })
            }
            (_, Some("done")) => Ok(false),
            (_, Some("restart")) => Ok(true),
            (_, Some(r)) if r.starts_with("checksum:") => {
                let words: Vec<&str> = r.trim_start_matches("checksum:").split_whitespace().collect();
                let (file, expected, actual) =
                    (words.first().copied().unwrap_or("A program"), words.get(1).copied().unwrap_or("?"), words.get(2).copied().unwrap_or("?"));
                Err(EngineError::Command {
                    message: format!(
                        "The copy of {file} in Program Files didn't match its pinned checksum, so Quayside deleted it and stopped before registering the service."
                    ),
                    detail: Some(format!("expected {expected}, got {actual}")),
                })
            }
            (_, Some(r)) => Err(EngineError::Command {
                message: "Windows couldn't finish the administrator step.".into(),
                detail: Some(r.trim_start_matches("failed:").trim().to_string()),
            }),
            (code, None) => Err(EngineError::Command {
                message: "The administrator step ended before it finished.".into(),
                detail: code.map(|c| format!("It exited with {c}.")),
            }),
        }
    }
}

/// What setup or removal sends while it runs: the step under way and a line about it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub step: Option<&'static str>,
    pub line: String,
}

/// Why `Check` in the administrator step didn't trust a folder, from what it wrote.
fn unsafe_because(why: &str) -> String {
    match why.split_once(' ') {
        Some(("owner", who)) => format!("it belongs to {who}, not to SYSTEM or Administrators"),
        Some(("entry", who)) => format!("its permissions let {who} in, and only SYSTEM and Administrators should be"),
        _ => match why {
            "link" => "it's a link to another folder".into(),
            "file" => "it's a file, not a folder".into(),
            "open" => "its permissions let anyone in".into(),
            _ => "Windows wouldn't show an administrator its permissions".into(),
        },
    }
}

/// The step a marker names, as the timeline knows it.
fn step_name(marker: &str) -> Option<&'static str> {
    Some(match marker {
        "containers" => "containers",
        "hyperv" => "hyperv",
        "engine" => "engine",
        "service" => "service",
        "files" => "files",
        "data" => "data",
        _ => return None,
    })
}

/// What a step marker says while it runs.
fn step_line(step: &str) -> &'static str {
    match step {
        "containers" => "Turning on Windows' Containers feature. This takes a minute or two.",
        "hyperv" => "Turning on Hyper-V…",
        "engine" => "Copying the engine into Program Files, checking it and registering its service…",
        "service" => "Stopping and removing the service…",
        "files" => "Removing the engine's programs…",
        "data" => "Removing its images, containers and volumes…",
        _ => "Working…",
    }
}

/// Windows' administrator prompt has this long to be answered.
const APPROVAL_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Turning on Windows features can take a while on a slow disk.
const ADMIN_LIMIT: Duration = Duration::from_secs(60 * 60);

/// Runs `script` elevated: Windows asks first, and nothing runs until you approve. Steps the
/// script marks are sent as they start.
async fn elevated(script: &str, dir: &Path, token: &CancellationToken, send: &mut (dyn FnMut(Progress) + Send)) -> EngineResult<Ended> {
    let mut child = cli::command(&elevate::powershell()?, &elevate::launcher(script)).spawn()?;
    send(Progress { step: None, line: "Windows asks for administrator approval…".into() });
    let asked = Instant::now();
    let mut started = false;
    let mut said = String::new();
    let code = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.code();
        }
        if !started && dir.join("started").exists() {
            started = true;
            send(Progress { step: None, line: "Approved. Windows is making the changes.".into() });
        }
        if !started && (token.is_cancelled() || asked.elapsed() > APPROVAL_LIMIT) {
            let _ = child.start_kill();
            return Err(if token.is_cancelled() {
                EngineError::Cancelled
            } else {
                EngineError::Command { message: "Windows' administrator prompt wasn't answered within 5 minutes, so nothing changed.".into(), detail: None }
            });
        }
        if asked.elapsed() > ADMIN_LIMIT {
            return Err(EngineError::Timeout(ADMIN_LIMIT.as_secs()));
        }
        let now = std::fs::read_to_string(dir.join("step")).unwrap_or_default();
        if !now.is_empty() && now != said {
            send(Progress { step: step_name(now.trim()), line: step_line(now.trim()).into() });
            said = now;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    Ok(Ended::read(dir, code))
}

/// The marker folder for one job, emptied first.
fn markers(data_dir: &Path, kind: &str, job: &str) -> EngineResult<PathBuf> {
    let dir = data_dir.join(kind).join(job.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect::<String>());
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| EngineError::Io(format!("Couldn't make {}: {e}", dir.display())))?;
    Ok(dir)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Sets up Windows containers: downloads and checks the engine, makes the changes that need an
/// administrator behind one prompt, then starts the service unless Windows has to restart first.
pub async fn run_setup(data_dir: &Path, job: &str, hyperv: bool, token: &CancellationToken, send: &mut (dyn FnMut(Progress) + Send)) -> EngineResult<Status> {
    check_on()?;
    let facts = host::facts();
    if let Some(reason) = host::blocker(&facts) {
        return Err(EngineError::Unsupported(reason));
    }
    send(Progress { step: Some("edition"), line: format!("{} runs Windows containers.", facts.product) });
    let probe = host::probe(true).await?;
    if probe.containers == FeatureState::Absent {
        return Err(EngineError::Unsupported(format!("{} doesn't have Windows' Containers feature.", facts.product)));
    }
    let arch = facts.rust_arch();
    let tools = tools_dir(data_dir);
    send(Progress { step: Some("engine"), line: "Checking Docker's Windows engine…".into() });
    if !dockertools::windows_engine_current(&tools, arch) {
        dockertools::download_windows_engine(&tools, arch, token, &mut |line| send(Progress { step: Some("engine"), line })).await?;
    }
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let pins = dockertools::windows_engine_pins(arch)
        .ok_or_else(|| EngineError::Unsupported("Docker publishes its Windows engine for x64 and Arm64 PCs only.".into()))?;
    let pinned = dockertools::windows_engine_version();
    let record = Record::load(data_dir);
    let account = host::account().await?;
    let reinstall = !registered()
        || record.version != pinned
        || !record.account.eq_ignore_ascii_case(&account.name)
        || !program_dir().join("dockerd.exe").is_file()
        || super::pipe().await == Pipe::Denied;
    let plan = AdminPlan {
        containers: matches!(probe.containers, FeatureState::Off | FeatureState::Unknown) && !(record.restart_pending && super::reboot_pending()),
        hyperv: hyperv && probe.hyperv == FeatureState::Off,
        install: reinstall.then(|| Install {
            source: tools.clone(),
            program_dir: program_dir(),
            data_root: data_root(),
            account: account.clone(),
            files: pins.iter().filter(|(file, _)| *file != "docker.exe").copied().collect(),
        }),
    };
    let mut restart = record.restart_pending && super::reboot_pending();
    let mut notes = Vec::new();
    if !plan.is_empty() {
        let dir = markers(data_dir, "windows-engine", job)?;
        let script = setup_script(&plan, &dir)?;
        let ended = elevated(&script, &dir, token, send).await;
        let _ = std::fs::remove_dir_all(&dir);
        let ended = ended?;
        restart |= ended.outcome()?;
        notes = ended.notes();
        for line in &notes {
            send(Progress { step: Some("engine"), line: line.clone() });
        }
    }
    host::forget_probe();
    let dockerd = pins.iter().find(|(file, _)| *file == "dockerd.exe").map_or("", |(_, sha)| sha);
    let next = Record {
        version: pinned.into(),
        dockerd_sha256: dockerd.into(),
        program_dir: program_dir().display().to_string(),
        data_root: data_root().display().to_string(),
        account: account.name,
        restart_pending: restart,
        hyperv: record.hyperv || plan.hyperv,
        installed_at: if plan.install.is_some() { now_secs() } else { record.installed_at },
    };
    next.save(data_dir)?;
    if restart {
        send(Progress {
            step: Some("service"),
            line: "Registered. Windows has to restart to finish; after that, using Windows containers starts the engine.".into(),
        });
    } else {
        send(Progress { step: Some("service"), line: "Starting the engine…".into() });
        super::start().await?;
        send(Progress { step: Some("service"), line: "The engine is running.".into() });
    }
    Ok(Status { notes, ..status(true).await? })
}

/// Removes the service and the engine's programs, and with `data` its images, containers and
/// volumes too, which the engine is asked to delete first so Windows' layer folders go cleanly.
pub async fn run_remove(data_dir: &Path, job: &str, data: bool, token: &CancellationToken, send: &mut (dyn FnMut(Progress) + Send)) -> EngineResult<Status> {
    if data
        && super::pipe().await == Pipe::Open
        && let Some(exe) = super::cli_path(data_dir)
    {
        send(Progress { step: Some("data"), line: "Removing every container and image through the engine…".into() });
        let backend = crate::engine::Backend { kind: EngineKind::WindowsContainers, exe, prefix: docker_prefix() };
        for c in backend.containers().await.unwrap_or_default() {
            let _ = backend.remove(crate::engine::ObjectType::Container, &c.id, true).await;
        }
        let _ = backend.run(strings(&["system", "prune", "--all", "--volumes", "--force"]), Duration::from_secs(30 * 60)).await;
    }
    if token.is_cancelled() {
        return Err(EngineError::Cancelled);
    }
    let dir = markers(data_dir, "windows-engine", job)?;
    let script = remove_script(&program_dir(), &data_root(), data, &dir)?;
    let ended = elevated(&script, &dir, token, send).await;
    let _ = std::fs::remove_dir_all(&dir);
    let ended = ended?;
    ended.outcome()?;
    let _ = std::fs::remove_dir_all(tools_dir(data_dir));
    let _ = std::fs::remove_file(data_dir.join(super::RECORD_FILE));
    host::forget_probe();
    if let Some(left) = &ended.left {
        send(Progress { step: Some("data"), line: format!("Windows couldn't delete everything in {left}. Delete it after Windows restarts.") });
    }
    let notes = ended.notes();
    for line in &notes {
        send(Progress { step: Some("data"), line: line.clone() });
    }
    Ok(Status { notes, ..status(true).await? })
}

// ───────────── Commands ─────────────

/// The timeline. `fresh` reads Windows' features again rather than from the last ten minutes.
#[crate::telemetry::command]
pub async fn windows_engine_status(fresh: bool) -> EngineResult<Status> {
    status(fresh).await
}

/// Sets up Windows containers. Only ever invoked from an explicit user action, after the window
/// showed what changes; Windows then asks for administrator approval itself.
#[crate::telemetry::command]
pub async fn windows_engine_setup(state: State<'_, AppState>, job_id: String, hyperv: bool, on_progress: Channel<Progress>) -> EngineResult<Status> {
    let token = state.start_job(&job_id)?;
    let mut send = |p: Progress| drop(on_progress.send(p));
    let result = run_setup(&state.data_dir(), &job_id, hyperv, &token, &mut send).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("windows_engine.setup", "Set up Windows containers", &[("hyperv", hyperv.to_string())], &result);
    result
}

/// Removes Windows containers. Refused while they're the engine in use.
#[crate::telemetry::command]
pub async fn windows_engine_remove(state: State<'_, AppState>, job_id: String, data: bool, on_progress: Channel<Progress>) -> EngineResult<Status> {
    check_on()?;
    if state.active().is_some_and(|a| a.kind == EngineKind::WindowsContainers) {
        return Err(EngineError::InvalidInput("Switch to another engine before removing Windows containers.".into()));
    }
    let token = state.start_job(&job_id)?;
    let mut send = |p: Progress| drop(on_progress.send(p));
    let result = run_remove(&state.data_dir(), &job_id, data, &token, &mut send).await;
    state.finish_job(&job_id);
    crate::telemetry::outcome("windows_engine.remove", "Remove Windows containers", &[("data", data.to_string())], &result);
    result
}

/// Starts or stops the engine's service, which your account may do without administrator rights.
#[crate::telemetry::command]
pub async fn windows_engine_service(run: bool) -> EngineResult<Status> {
    check_on()?;
    let result = if run { super::start().await } else { super::stop().await };
    crate::telemetry::outcome("windows_engine.service", if run { "Start the Windows engine" } else { "Stop the Windows engine" }, &[], &result);
    result?;
    status(false).await
}

/// The Windows build and fit of each image, by ID, for the Images page.
#[crate::telemetry::command]
pub async fn windows_images_os(
    state: State<'_, AppState>,
    engine: EngineKind,
    ids: Vec<String>,
) -> EngineResult<std::collections::BTreeMap<String, super::images::ImageOs>> {
    if engine != EngineKind::WindowsContainers {
        return Err(EngineError::Unsupported("Only Windows containers have Windows builds to compare.".into()));
    }
    check_on()?;
    let backend = state.backend_for(engine)?;
    super::images::images_os(&backend, &host::facts(), &ids).await
}

/// This PC's Windows build and how images of `builds` fit it, for Explore: no engine needed.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostFit {
    pub host: HostFacts,
    pub hyperv: bool,
}

/// What Explore needs to say whether a tag runs here: the PC's build and whether Hyper-V is on.
#[crate::telemetry::command]
pub async fn windows_host() -> EngineResult<HostFit> {
    check_on()?;
    let probe = host::probe(false).await.ok();
    Ok(HostFit { host: host::facts(), hyperv: probe.is_some_and(|p| p.hyperv == FeatureState::On) })
}

/// What a stopped engine's next step is, for `engine_prepare`.
pub fn prepare_refusal() -> EngineError {
    EngineError::Unsupported(format!("{SETUP_REASON} Open Windows containers in Quayside to set them up: Windows asks for administrator approval."))
}
