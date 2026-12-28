//! Compact Now, Make Sparse and Restart WSL: what each will do, said in full before anything
//! changes, then doing it in that order. Every step goes through a `Host`, so tests run the real
//! order against a recorder, and `wsl --shutdown` only ever runs when the plan said so and you
//! approved it.
//!
//! WSL keeps a distro's own disk open while its VM runs, even after the distro stops, so changing
//! one means WSL shuts down, stopping every distro: the plan names each, and Quayside starts its
//! own engines again after. A data disk Quayside attached is let go of on its own, and WSL
//! Containers' session disk when its session ends, so neither stops anything else.

use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{Disk, Owner, Role, elevate};
use crate::engine::{
    ACTION_TIMEOUT, cli, datadisk, docker,
    error::{EngineError, EngineResult},
    model::EngineKind,
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Compact,
    Sparse,
}

/// Where a command runs: a WSL distro, or a WSL Containers session.
#[derive(Debug, Clone, PartialEq)]
pub enum Inside {
    Distro(String),
    Session(String),
}

/// One thing a plan does, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Windows' administrator prompt for these disks, before anything stops.
    Approve(Vec<PathBuf>),
    StopDocker(String),
    StopCluster,
    StopMachine(String),
    StopSession(String),
    /// `fstrim` on a mount, so the disk learns which blocks deleted files left free.
    Trim(Inside, String),
    /// Unmounts a data disk inside its distro and detaches it from WSL.
    Detach(String),
    Terminate(String),
    /// `wsl --shutdown`, which stops these distros too.
    Shutdown(Vec<String>),
    /// The administrator step: compacts the disks `Approve` named.
    Compact,
    SetSparse(String),
    StartDocker(String),
    StartCluster,
    StartMachine(String),
    StartSession(String),
}

/// Which program a step's command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Wsl,
    Wslc,
    Podman,
}

const K3S: &str = crate::kube::cluster::DISTRO;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

impl Step {
    pub fn is_stop(&self) -> bool {
        matches!(self, Step::StopDocker(_) | Step::StopCluster | Step::StopMachine(_) | Step::StopSession(_) | Step::Terminate(_) | Step::Shutdown(_))
    }

    pub fn is_start(&self) -> bool {
        matches!(self, Step::StartDocker(_) | Step::StartCluster | Step::StartMachine(_) | Step::StartSession(_))
    }

    /// The exact command a step runs, for those that are one command.
    pub fn command(&self) -> Option<(Program, Vec<String>)> {
        Some(match self {
            Step::StopDocker(d) => (Program::Wsl, strings(&["-d", d, "-u", "root", "--exec", "sh", "-c", datadisk::docker_stop()])),
            Step::StopCluster => (Program::Wsl, strings(&["--terminate", K3S])),
            Step::StopMachine(m) => (Program::Podman, strings(&["machine", "stop", m])),
            Step::StopSession(s) => (Program::Wslc, strings(&["--session", s, "system", "session", "terminate"])),
            Step::Trim(Inside::Distro(d), mount) => (Program::Wsl, strings(&["-d", d, "-u", "root", "--exec", "fstrim", "-v", mount])),
            Step::Trim(Inside::Session(s), mount) => (Program::Wslc, strings(&["--session", s, "system", "session", "run", "fstrim", "-v", mount])),
            Step::Terminate(d) => (Program::Wsl, strings(&["--terminate", d])),
            Step::Shutdown(_) => (Program::Wsl, strings(&["--shutdown"])),
            Step::SetSparse(d) => (Program::Wsl, strings(&["--manage", d, "--set-sparse", "true"])),
            Step::StartDocker(d) => (Program::Wsl, docker::start_args(d)),
            Step::StartMachine(m) => (Program::Podman, strings(&["machine", "start", m])),
            // WSL Containers starts its session for the next command that needs it.
            Step::StartSession(_) => (Program::Wslc, strings(&["list"])),
            Step::Approve(_) | Step::Detach(_) | Step::Compact | Step::StartCluster => return None,
        })
    }

    /// What Activity says while it runs.
    pub fn doing(&self) -> String {
        match self {
            Step::Approve(_) => "Asking Windows for administrator approval…".into(),
            Step::StopDocker(d) => format!("Stopping Docker Engine in {d}…"),
            Step::StopCluster => "Stopping Kubernetes…".into(),
            Step::StopMachine(m) => format!("Stopping the {m} machine…"),
            Step::StopSession(_) => "Stopping WSL Containers' session…".into(),
            Step::Trim(_, mount) => format!("Trimming {mount}…"),
            Step::Detach(_) => "Letting go of the data disk…".into(),
            Step::Terminate(d) => format!("Stopping {d}…"),
            Step::Shutdown(_) => "Shutting WSL down…".into(),
            Step::Compact => "Compacting. This can take a few minutes, and can't be stopped once it starts…".into(),
            Step::SetSparse(d) => format!("Making {d}'s disk sparse…"),
            Step::StartDocker(d) => format!("Starting Docker Engine in {d}…"),
            Step::StartCluster => "Starting Kubernetes…".into(),
            Step::StartMachine(m) => format!("Starting the {m} machine…"),
            Step::StartSession(_) => "Starting WSL Containers…".into(),
        }
    }
}

/// A command as a person would type it.
pub fn shown(program: Program, args: &[String]) -> String {
    let name = match program {
        Program::Wsl => "wsl",
        Program::Wslc => "wslc",
        Program::Podman => "podman",
    };
    let quoted = args.iter().map(|a| if a.contains([' ', '"', ';']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.clone() });
    std::iter::once(name.to_string()).chain(quoted).collect::<Vec<_>>().join(" ")
}

// ───────────── Plans ─────────────

/// What's running, as a plan needs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Situation {
    /// WSL distros running now.
    pub running: Vec<String>,
    /// WSL Containers sessions running now.
    pub sessions: Vec<String>,
    /// The distro Docker Engine runs in.
    pub docker: Option<String>,
    /// `Optimize-VHD`, or `diskpart` without Hyper-V's module.
    pub tool: String,
}

impl Situation {
    fn up(&self, distro: &str) -> bool {
        self.running.iter().any(|r| r.eq_ignore_ascii_case(distro))
    }

    /// Quayside's own engines running in WSL besides `except`, and what starts each again.
    fn restarts(&self, except: &str) -> Vec<Step> {
        let mut out = Vec::new();
        for name in self.running.iter().filter(|r| !r.eq_ignore_ascii_case(except)) {
            if self.docker.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(name)) {
                out.push(Step::StartDocker(name.clone()));
            } else if name.eq_ignore_ascii_case(K3S) {
                out.push(Step::StartCluster);
            } else if name.to_ascii_lowercase().starts_with("podman-") {
                out.push(Step::StartMachine(name.clone()));
            }
        }
        out
    }

    /// Every distro running besides `except`, which WSL's shutdown stops.
    fn others(&self, except: &str) -> Vec<String> {
        self.running.iter().filter(|r| !r.eq_ignore_ascii_case(except)).cloned().collect()
    }
}

fn not_here(reason: &str) -> EngineError {
    EngineError::Unsupported(reason.to_string())
}

/// The steps of an action on a disk, in order.
pub fn steps(disk: &Disk, action: Action, at: &Situation) -> EngineResult<Vec<Step>> {
    if !disk.owner.managed() || (disk.owner == Owner::Wslc && !disk.managed) {
        return Err(not_here("Quayside changes only its engines' disks. The steps on the page shrink this one."));
    }
    let distro = disk.distro.clone().unwrap_or_default();
    let path = PathBuf::from(&disk.path);
    let up = at.up(&distro);
    let mut out = Vec::new();
    match (action, disk.owner, disk.role) {
        (Action::Compact, Owner::Wslc, _) => {
            let up = at.sessions.iter().any(|s| s == &distro);
            out.push(Step::Approve(vec![path]));
            if up {
                out.extend([Step::Trim(Inside::Session(distro.clone()), "/var/lib/docker".into()), Step::StopSession(distro.clone())]);
            }
            out.push(Step::Compact);
            if up {
                out.push(Step::StartSession(distro));
            }
        }
        (Action::Compact, Owner::Docker, Role::Data) => {
            out.push(Step::Approve(vec![path]));
            if up {
                out.extend([Step::StopDocker(distro.clone()), Step::Trim(Inside::Distro(distro.clone()), "/mnt/quayside-data".into())]);
            }
            out.extend([Step::Detach(distro.clone()), Step::Compact]);
            if up {
                out.push(Step::StartDocker(distro));
            }
        }
        (Action::Compact, Owner::Kubernetes, Role::Data) => {
            out.push(Step::Approve(vec![path]));
            if up {
                out.extend([Step::Trim(Inside::Distro(K3S.into()), "/mnt/quayside-data".into()), Step::StopCluster]);
            }
            out.extend([Step::Detach(K3S.into()), Step::Compact]);
            if up {
                out.push(Step::StartCluster);
            }
        }
        (Action::Compact, Owner::Docker | Owner::Kubernetes | Owner::Podman, Role::System) => {
            out.push(Step::Approve(vec![path]));
            if up {
                out.push(Step::Trim(Inside::Distro(distro.clone()), "/".into()));
                out.extend(stop(disk.owner, &distro));
            }
            out.push(Step::Shutdown(at.others(&distro)));
            out.push(Step::Compact);
            if up {
                out.push(start(disk.owner, &distro));
            }
            out.extend(at.restarts(&distro));
        }
        (Action::Sparse, Owner::Docker | Owner::Kubernetes | Owner::Podman, Role::System) => {
            if disk.sparse {
                return Err(not_here("It's sparse already, so it gives space back on its own."));
            }
            if up {
                out.extend(stop(disk.owner, &distro));
            }
            out.push(Step::Shutdown(at.others(&distro)));
            out.push(Step::SetSparse(distro.clone()));
            if up {
                out.push(start(disk.owner, &distro));
            }
            out.extend(at.restarts(&distro));
        }
        (Action::Sparse, _, _) => return Err(not_here("Only a distro's own disk can be made sparse. Compact Now shrinks this one.")),
        _ => return Err(not_here("Quayside can't compact this disk.")),
    }
    Ok(out)
}

fn stop(owner: Owner, distro: &str) -> Vec<Step> {
    match owner {
        Owner::Docker => vec![Step::StopDocker(distro.into()), Step::Terminate(distro.into())],
        Owner::Kubernetes => vec![Step::StopCluster],
        _ => vec![Step::StopMachine(distro.into())],
    }
}

fn start(owner: Owner, distro: &str) -> Step {
    match owner {
        Owner::Docker => Step::StartDocker(distro.into()),
        Owner::Kubernetes => Step::StartCluster,
        _ => Step::StartMachine(distro.into()),
    }
}

/// Restarting WSL so it reads `.wslconfig`: it shuts down, then Quayside starts its own engines
/// that were running.
pub fn restart_steps(at: &Situation) -> Vec<Step> {
    let mut out = vec![Step::Shutdown(at.running.clone())];
    out.extend(at.restarts(""));
    out
}

/// One line of the "What will change" list.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: ItemKind,
    pub title: String,
    /// The command it runs, when it's one.
    pub command: Option<String>,
    pub detail: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Approve,
    Stop,
    Trim,
    Detach,
    Shutdown,
    Compact,
    Sparse,
    Start,
}

/// A distro WSL's shutdown stops, and whether Quayside starts it again.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stopping {
    pub name: String,
    pub restarts: bool,
}

/// What an action will do, before it does anything.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub disk: Disk,
    pub action: Action,
    pub items: Vec<Item>,
    /// About what compacting frees, when it's known.
    pub frees_bytes: Option<u64>,
    /// The engine, cluster, machine or session that stops while it runs.
    pub stops: Option<String>,
    /// Every other distro WSL's shutdown stops. Empty when WSL doesn't shut down.
    pub shutdown: Vec<Stopping>,
    pub shuts_down: bool,
    pub admin: bool,
    pub tool: Option<String>,
    /// The engine the job belongs to in Activity, and whose idle time Compact When Idle waits for.
    pub engine: Option<EngineKind>,
    /// Something to know first, such as WSL calling sparse disks experimental.
    pub note: Option<String>,
}

fn item(step: &Step, disk: &Disk, at: &Situation) -> Item {
    let command = step.command().map(|(p, args)| match step {
        // The stop script tries systemd, then SysV init; this is what it runs on most distros.
        Step::StopDocker(d) => format!("wsl -d {d} -u root -- systemctl stop docker.socket docker.service containerd.service"),
        Step::StartDocker(d) => format!("wsl -d {d} -u root -- systemctl start docker"),
        _ => shown(p, &args),
    });
    let (kind, title, detail) = match step {
        Step::Approve(_) => {
            (ItemKind::Approve, "Ask Windows for administrator approval".to_string(), "Decline Windows' prompt and nothing changes.".to_string())
        }
        Step::StopDocker(d) => {
            (ItemKind::Stop, format!("Stop Docker Engine in {d}"), "Its running containers stop; ones with a restart policy start again after.".into())
        }
        Step::StopCluster => (ItemKind::Stop, "Stop Kubernetes".into(), "Everything the cluster runs stops.".into()),
        Step::StopMachine(m) => (ItemKind::Stop, format!("Stop the {m} machine"), "Its running containers stop.".into()),
        Step::StopSession(_) => {
            (ItemKind::Stop, "Stop WSL Containers' session".into(), "Its running containers stop; ones with a restart policy start again after.".into())
        }
        Step::Trim(_, mount) => {
            (ItemKind::Trim, format!("Trim {mount}"), "Tells the disk which blocks deleted files left free, so compacting can give them back.".into())
        }
        Step::Detach(_) => {
            (ItemKind::Detach, "Let go of the data disk".into(), format!("Unmounts it inside the distro, then detaches it: wsl --unmount {}", disk.path))
        }
        Step::Terminate(d) => (ItemKind::Stop, format!("Stop {d}"), "Anything else running in it stops too.".into()),
        Step::Shutdown(others) => (
            ItemKind::Shutdown,
            "Shut WSL down".into(),
            if others.is_empty() {
                "WSL keeps a distro's disk open until it shuts down. Nothing else is running in WSL.".to_string()
            } else {
                format!("WSL keeps a distro's disk open until it shuts down, so {} stop too.", super::list(others))
            },
        ),
        Step::Compact => {
            (ItemKind::Compact, format!("Compact {}", file_name(&disk.path)), format!("With {}, as administrator. It can take a few minutes.", at.tool))
        }
        Step::SetSparse(_) => (ItemKind::Sparse, "Make the disk sparse".into(), "From now on it gives space back on its own as files are deleted.".into()),
        Step::StartDocker(d) => (ItemKind::Start, format!("Start Docker Engine in {d}"), "With its data disk, when it has one.".into()),
        Step::StartCluster => (ItemKind::Start, "Start Kubernetes".into(), "The cluster's workloads start again.".into()),
        Step::StartMachine(m) => (ItemKind::Start, format!("Start the {m} machine"), "Its containers with a restart policy start again.".into()),
        Step::StartSession(_) => (ItemKind::Start, "Start WSL Containers".into(), "Its session starts again for the next command.".into()),
    };
    Item { kind, title, command: if matches!(step, Step::Detach(_)) { None } else { command }, detail }
}

fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// The preview of an action on a disk.
pub fn plan(disk: &Disk, action: Action, at: &Situation) -> EngineResult<Plan> {
    let list = steps(disk, action, at)?;
    let shutdown = list.iter().find_map(|s| match s {
        Step::Shutdown(others) => Some(others.clone()),
        _ => None,
    });
    let restarts = |name: &str| {
        list.iter().any(|s| {
            matches!(s, Step::StartDocker(d) | Step::StartMachine(d) if d.eq_ignore_ascii_case(name))
                || (name.eq_ignore_ascii_case(K3S) && list.contains(&Step::StartCluster))
        })
    };
    let stops = list.iter().any(|s| s.is_stop() && !matches!(s, Step::Shutdown(_))).then(|| match disk.owner {
        Owner::Wslc => "WSL Containers".to_string(),
        Owner::Kubernetes => "Kubernetes".to_string(),
        Owner::Podman => format!("The {} machine", disk.distro.as_deref().unwrap_or("Podman")),
        _ => disk.label.clone(),
    });
    Ok(Plan {
        items: list.iter().map(|s| item(s, disk, at)).collect(),
        frees_bytes: (action == Action::Compact).then_some(disk.reclaimable_bytes).flatten(),
        stops,
        shuts_down: shutdown.is_some(),
        shutdown: shutdown.unwrap_or_default().into_iter().map(|name| Stopping { restarts: restarts(&name), name }).collect(),
        admin: list.iter().any(|s| matches!(s, Step::Approve(_))),
        tool: (action == Action::Compact).then(|| at.tool.clone()),
        engine: disk.owner.engine(),
        note: match action {
            Action::Sparse => Some("WSL calls sparse disks experimental: it asks you to report anything unexpected to its project on GitHub.".into()),
            Action::Compact if !list.iter().any(|s| matches!(s, Step::Trim(..))) => Some(format!(
                "{} isn't running, so Quayside can't trim it first, and compacting frees only what WSL already gave back. Start it first to free the most.",
                disk.label
            )),
            Action::Compact => None,
        },
        disk: disk.clone(),
        action,
    })
}

// ───────────── Running a plan ─────────────

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Does each step. The real one runs commands; tests record the order.
pub trait Host: Send + Sync {
    /// Runs one step, returning anything worth telling you.
    fn step<'a>(&'a self, step: &'a Step) -> Fut<'a, EngineResult<Option<String>>>;
}

/// What starts things again if a plan ends early: owed once anything stops.
struct Restarts {
    host: Arc<dyn Host>,
    pending: Vec<Step>,
}

impl Restarts {
    async fn now(&mut self) {
        for step in std::mem::take(&mut self.pending) {
            let _ = self.host.step(&step).await;
        }
    }
}

impl Drop for Restarts {
    fn drop(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        if !pending.is_empty()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let host = self.host.clone();
            runtime.spawn(async move {
                for step in pending {
                    let _ = host.step(&step).await;
                }
            });
        }
    }
}

/// Runs a plan's steps in order. Once something stops, whatever starts it again runs even when a
/// later step fails or you cancel; the compaction itself, once it starts, runs to its end.
pub async fn execute(host: Arc<dyn Host>, steps: &[Step], log: &(dyn Fn(String) + Send + Sync), token: &CancellationToken) -> EngineResult<Vec<String>> {
    let mut restarts = Restarts { host: host.clone(), pending: Vec::new() };
    let mut notes = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        log(step.doing());
        let result = if matches!(step, Step::Compact) {
            host.step(step).await
        } else {
            tokio::select! {
                biased;
                () = token.cancelled() => Err(EngineError::Cancelled),
                r = host.step(step) => r,
            }
        };
        match result {
            Ok(note) => notes.extend(note),
            Err(e) => {
                if !restarts.pending.is_empty() {
                    log("Starting what stopped again…".into());
                }
                restarts.now().await;
                return Err(e);
            }
        }
        if step.is_stop() {
            restarts.pending = steps[i + 1..].iter().filter(|s| s.is_start()).cloned().collect();
        }
        if step.is_start() {
            restarts.pending.retain(|s| s != step);
        }
    }
    Ok(notes)
}

/// What `wsl --manage --set-sparse` printed, as an outcome: WSL's own note on success, or why it
/// couldn't. Quayside never passes `--allow-unsafe`, which older WSL wants before it makes a disk
/// sparse.
pub fn sparse_outcome(success: bool, stdout: &str, stderr: &str, distro: &str) -> EngineResult<Option<String>> {
    let text = format!("{stdout}\n{stderr}").replace('\0', "");
    if success {
        return Ok(cli::meaningful_lines(&text).into_iter().find(|l| l.to_ascii_lowercase().contains("experimental")).map(str::to_string));
    }
    if text.contains("--allow-unsafe") {
        return Err(EngineError::Unsupported(
            "This version of WSL keeps sparse disks off for now because of a data corruption risk. Update WSL with wsl --update to use them; Compact Now frees the space meanwhile.".into(),
        ));
    }
    if cli::wsl_error_code(&text).is_some_and(|c| c.ends_with("ERROR_SHARING_VIOLATION")) {
        return Err(EngineError::Command {
            message: format!("WSL still has {distro}'s disk open, so it couldn't be made sparse. Shut WSL down and try again."),
            detail: Some(cli::meaningful_lines(&text).join("\n")),
        });
    }
    Err(cli::command_error(stderr, stdout))
}

/// The administrator step started by `Approve`, waiting for `Compact`.
struct Admin {
    child: tokio::process::Child,
    dir: PathBuf,
}

impl Drop for Admin {
    fn drop(&mut self) {
        // Ends the elevated step if it hasn't started compacting.
        let _ = std::fs::write(self.dir.join("cancel"), b"");
    }
}

/// Runs plans on this PC.
pub struct Real {
    pub wsl: PathBuf,
    pub wslc: Option<PathBuf>,
    pub podman: Option<PathBuf>,
    pub data_dir: PathBuf,
    /// The elevated step's marker folder, one per job.
    pub markers: PathBuf,
    pub token: CancellationToken,
    pub log: Arc<dyn Fn(String) + Send + Sync>,
    admin: tokio::sync::Mutex<Option<Admin>>,
    /// How long Windows' prompt may wait for an answer.
    pub approval_timeout: Duration,
}

impl Real {
    pub fn new(wsl: PathBuf, data_dir: PathBuf, markers: PathBuf, token: CancellationToken, log: Arc<dyn Fn(String) + Send + Sync>) -> Real {
        Real {
            wsl,
            wslc: super::wslc_exe(),
            podman: cli::find_executable("podman", &[r"C:\Program Files\RedHat\Podman\podman.exe"]),
            data_dir,
            markers,
            token,
            log,
            admin: tokio::sync::Mutex::new(None),
            approval_timeout: Duration::from_secs(5 * 60),
        }
    }

    fn exe(&self, program: Program) -> EngineResult<&Path> {
        match program {
            Program::Wsl => Ok(&self.wsl),
            Program::Wslc => self.wslc.as_deref().ok_or_else(|| EngineError::Unsupported("WSL Containers isn't installed.".into())),
            Program::Podman => self.podman.as_deref().ok_or_else(|| EngineError::Unsupported("Podman isn't installed.".into())),
        }
    }

    async fn run(&self, step: &Step) -> EngineResult<()> {
        let Some((program, args)) = step.command() else { return Ok(()) };
        let timeout = if matches!(step, Step::Trim(..)) { Duration::from_secs(30 * 60) } else { ACTION_TIMEOUT };
        cli::run(self.exe(program)?, &args, timeout).await.map(drop)
    }

    async fn approve(&self, disks: &[PathBuf]) -> EngineResult<()> {
        for disk in disks {
            elevate::check_disk(disk)?;
        }
        let _ = std::fs::remove_dir_all(&self.markers);
        std::fs::create_dir_all(&self.markers).map_err(|e| EngineError::Io(format!("Couldn't make {}: {e}", self.markers.display())))?;
        let script = elevate::script(disks, &self.markers, elevate::DEADLINE_MINUTES);
        let mut child = cli::command(&elevate::powershell()?, &elevate::launcher(&script)).spawn()?;
        let asked = Instant::now();
        loop {
            if self.markers.join("started").exists() {
                *self.admin.lock().await = Some(Admin { child, dir: self.markers.clone() });
                return Ok(());
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(match status.code() {
                    Some(elevate::DECLINED) => {
                        EngineError::Command { message: "Windows didn't get administrator approval, so nothing changed.".into(), detail: None }
                    }
                    code => EngineError::Command {
                        message: "The administrator step didn't start, so nothing changed.".into(),
                        detail: code.map(|c| format!("It exited with {c}.")),
                    },
                });
            }
            if self.token.is_cancelled() || asked.elapsed() > self.approval_timeout {
                let _ = std::fs::write(self.markers.join("cancel"), b"");
                return Err(if self.token.is_cancelled() {
                    EngineError::Cancelled
                } else {
                    EngineError::Command { message: "Windows' administrator prompt wasn't answered within 5 minutes, so nothing changed.".into(), detail: None }
                });
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn compact(&self) -> EngineResult<Option<String>> {
        let mut admin =
            self.admin.lock().await.take().ok_or_else(|| EngineError::Command { message: "The administrator step isn't running.".into(), detail: None })?;
        std::fs::write(admin.dir.join("go"), b"").map_err(|e| EngineError::Io(e.to_string()))?;
        let started = Instant::now();
        let mut said = String::new();
        let code = loop {
            match tokio::time::timeout(Duration::from_secs(1), admin.child.wait()).await {
                Ok(status) => break status.ok().and_then(|s| s.code()),
                Err(_) if started.elapsed() > Duration::from_secs(2 * 60 * 60) => break None,
                Err(_) => {
                    let now = std::fs::read_to_string(admin.dir.join("progress")).unwrap_or_default();
                    if !now.is_empty() && now != said {
                        let tool = std::fs::read_to_string(admin.dir.join("tool")).unwrap_or_default();
                        (self.log)(format!("Compacting {now} with {}…", tool.trim()));
                        said = now;
                    }
                }
            }
        };
        let tool = elevate::Ended::read(&admin.dir, code).outcome()?;
        Ok(Some(format!("Compacted with {tool}.")))
    }
}

impl Host for Real {
    fn step<'a>(&'a self, step: &'a Step) -> Fut<'a, EngineResult<Option<String>>> {
        Box::pin(async move {
            match step {
                Step::Approve(disks) => self.approve(disks).await.map(|()| None),
                Step::Compact => self.compact().await,
                Step::Detach(distro) => datadisk::let_go(&self.wsl, distro, "true").await.map(|_| None),
                Step::StopCluster => crate::kube::cluster::stop().await.map(|()| None),
                Step::StartCluster => {
                    let log = self.log.clone();
                    let mut say = move |line: String| log(line);
                    crate::kube::cluster::start(&self.data_dir, &self.token, &mut say).await.map(|()| None)
                }
                Step::StartDocker(distro) => {
                    datadisk::attach_for(distro).await?;
                    crate::engine::wsl::keep_alive(&self.wsl, distro);
                    self.run(step).await.map(|()| None)
                }
                Step::SetSparse(distro) => {
                    let Some((_, args)) = step.command() else { return Ok(None) };
                    let out = cli::capture(&self.wsl, &args, ACTION_TIMEOUT).await?;
                    sparse_outcome(out.success, &out.stdout, &out.stderr, distro)
                }
                // Stopping something already stopped, or trimming what has nothing to trim, isn't a failure.
                Step::Trim(..) | Step::StopDocker(_) | Step::Terminate(_) | Step::StopSession(_) => {
                    if let Err(e) = self.run(step).await {
                        (self.log)(format!("{} didn't finish: {e}", step.doing().trim_end_matches('…')));
                    }
                    Ok(None)
                }
                _ => self.run(step).await.map(|()| None),
            }
        })
    }
}

/// Records the steps it's asked to run instead of running them, failing the one it's told to and
/// cancelling the job after another.
#[cfg(test)]
#[derive(Default)]
pub struct Recorder {
    pub done: std::sync::Mutex<Vec<Step>>,
    pub fail: Option<Step>,
    pub cancel_after: Option<(Step, CancellationToken)>,
}

#[cfg(test)]
impl Host for Recorder {
    fn step<'a>(&'a self, step: &'a Step) -> Fut<'a, EngineResult<Option<String>>> {
        use crate::locks::LockExt;
        Box::pin(async move {
            self.done.lock_safe().push(step.clone());
            if self.fail.as_ref() == Some(step) {
                return Err(EngineError::Command { message: "It failed.".into(), detail: None });
            }
            if let Some((after, token)) = &self.cancel_after
                && after == step
            {
                token.cancel();
            }
            Ok(None)
        })
    }
}
