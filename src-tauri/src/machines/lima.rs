//! Lima instances on macOS and Linux, when `limactl` is there: listed from
//! `limactl list --format json`, made from Lima's own templates (which pin each image by digest),
//! started, stopped, copied with `limactl clone`, deleted, and, on QEMU instances, snapshotted with
//! `limactl snapshot`. Lima has no default instance to choose, and shares your home folder rather
//! than its own files, so those actions say so.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    Abilities, Action, CreatePlan, CreateRequest, Look, Machine, MachineState, Owner, PlanStep, Provider, ProviderView, Report, StepStatus, Timeline, catalog,
    machine_id, now_ms, shown,
    snapshots::{self, Made, Reason, Snapshot, Store},
};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        json_records,
        parse::parse_time,
        strings,
    },
    streams::Signal,
    wsldoctor::Ability,
};

const ELSEWHERE: &str = "Lima runs on macOS and Linux.";
const MISSING: &str = "Lima isn't installed. Install it (brew install lima) to manage its instances here.";
const QUICK: Duration = Duration::from_secs(60);
/// Stopping waits for the guest to shut down.
const STOP: Duration = Duration::from_secs(5 * 60);

pub fn exe() -> Option<PathBuf> {
    cli::find_executable("limactl", &["/opt/homebrew/bin/limactl", "/usr/local/bin/limactl", "/home/linuxbrew/.linuxbrew/bin/limactl"])
}

/// An instance as `limactl list --format json` gives it, one JSON object a line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Instance {
    pub name: String,
    /// Running, Stopped, Broken, Installing, Uninitialized.
    pub status: String,
    pub dir: Option<String>,
    pub vm_type: Option<String>,
    pub arch: Option<String>,
    pub cpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub message: Option<String>,
}

pub fn parse_list(out: &str) -> Vec<Instance> {
    let text = |r: &serde_json::Map<String, Value>, key: &str| r.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    json_records(out)
        .iter()
        .filter_map(|r| {
            Some(Instance {
                name: text(r, "name")?,
                status: text(r, "status").unwrap_or_default(),
                dir: text(r, "dir"),
                vm_type: text(r, "vmType"),
                arch: text(r, "arch"),
                cpus: r.get("cpus").and_then(Value::as_u64).map(|c| c as u32),
                memory_bytes: r.get("memory").and_then(Value::as_u64),
                disk_bytes: r.get("disk").and_then(Value::as_u64),
                message: text(r, "message"),
            })
        })
        .collect()
}

pub fn state(status: &str) -> MachineState {
    match status.to_ascii_lowercase().as_str() {
        "running" => MachineState::Running,
        "stopped" | "uninitialized" => MachineState::Stopped,
        "installing" => MachineState::Starting,
        "broken" => MachineState::Broken,
        _ => MachineState::Unknown,
    }
}

/// Lima keeps snapshots inside QEMU's disk images; its other VM types have none.
pub fn snapshots_on(vm_type: Option<&str>) -> bool {
    vm_type.is_some_and(|v| v.eq_ignore_ascii_case("qemu"))
}

pub fn abilities(state: MachineState, vm_type: Option<&str>) -> Abilities {
    let running = state == MachineState::Running;
    let snapshots = if snapshots_on(vm_type) {
        Ability::yes()
    } else {
        Ability::no(format!("Lima takes snapshots of QEMU instances only; this one runs on {}.", vm_type.unwrap_or("another VM type")))
    };
    Abilities {
        start: if running { Ability::no("It's running.") } else { Ability::yes() },
        stop: if running { Ability::yes() } else { Ability::no("It isn't running.") },
        terminal: if running { Ability::yes() } else { Ability::no("Start it first.") },
        files: Ability::no("Lima shares your home folder with the instance; open a terminal to reach the rest of its files."),
        set_default: Ability::no("Lima's default instance is the one named default."),
        duplicate: if running { Ability::no("Stop it first: Lima copies a stopped instance.") } else { Ability::yes() },
        delete: Ability::yes(),
        restore: snapshots.clone(),
        snapshot: snapshots,
    }
}

/// What a file takes on the drive: Lima's disks are sparse, so their length overstates it.
fn allocated(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.blocks() * 512)
    }
    #[cfg(not(unix))]
    {
        Some(meta.len())
    }
}

pub fn machine(store: &Store, instance: &Instance) -> Machine {
    let id = machine_id(Provider::Lima, &instance.name);
    let state = state(&instance.status);
    let made = store.made.get(&id);
    let disk = instance.dir.as_deref().and_then(|d| allocated(&Path::new(d).join("diffdisk")));
    Machine {
        id: id.clone(),
        provider: Provider::Lima,
        name: instance.name.clone(),
        state,
        default: instance.name == "default",
        version: None,
        os: made.and_then(|m| m.image.as_deref()).and_then(catalog::distro).map(|d| d.title.to_string()),
        arch: instance.arch.clone(),
        cpus: instance.cpus,
        memory_bytes: instance.memory_bytes,
        disk_bytes: disk,
        disk_limit_bytes: instance.disk_bytes,
        path: instance.dir.clone(),
        owner: Owner::You,
        engine: None,
        docker: false,
        user: None,
        created_ms: made.map(|m| m.created_ms),
        image: made.and_then(|m| m.image.clone()),
        snapshots: store.summary(&id),
        note: instance.message.clone().or_else(|| instance.vm_type.as_ref().map(|v| format!("Runs on {v}."))),
        can: abilities(state, instance.vm_type.as_deref()),
    }
}

fn view(look: &Look) -> ProviderView {
    let reason = if cfg!(windows) {
        Some(ELSEWHERE.to_string())
    } else if look.limactl.is_none() {
        Some(MISSING.to_string())
    } else {
        None
    };
    let yes = |r: &Option<String>| match r {
        Some(r) => Ability::no(r.clone()),
        None => Ability::yes(),
    };
    ProviderView {
        provider: Provider::Lima,
        label: Provider::Lima.label(),
        available: reason.is_none(),
        create: yes(&reason),
        snapshots: yes(&reason),
        reason,
        version: None,
    }
}

fn limactl(look: &Look) -> EngineResult<PathBuf> {
    if cfg!(windows) {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    look.limactl.clone().ok_or_else(|| EngineError::Unsupported(MISSING.into()))
}

async fn instances(limactl: &Path) -> EngineResult<Vec<Instance>> {
    let out = cli::capture(limactl, &strings(&["list", "--format", "json"]), Duration::from_secs(30)).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    Ok(parse_list(&out.stdout))
}

pub async fn list(look: &Look, store: &Store) -> (ProviderView, Vec<Machine>) {
    let view = view(look);
    let Ok(limactl) = limactl(look) else { return (view, Vec::new()) };
    match instances(&limactl).await {
        Ok(list) => (view, list.iter().map(|i| machine(store, i)).collect()),
        Err(e) => (ProviderView { available: false, reason: Some(format!("Lima didn't list its instances: {e}")), ..view }, Vec::new()),
    }
}

async fn run(limactl: &Path, args: &[&str], timeout: Duration) -> EngineResult<String> {
    let out = cli::capture(limactl, &strings(args), timeout).await?;
    if out.success { Ok(out.stdout) } else { Err(crate::streams::exit_error(limactl, None, &out.stderr, &out.stdout)) }
}

/// Runs a long `limactl` command, its latest line showing as the running step's summary.
async fn stream(limactl: &Path, args: &[String], id: &str, t: &mut Timeline<'_>, token: &CancellationToken) -> EngineResult<()> {
    crate::streams::stream_lines(limactl, args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            t.say(id, &plain(&text));
        }
    })
    .await
}

/// Lima logs as `time="…" level=info msg="Downloading the image"`; the message is what to show.
pub fn plain(line: &str) -> String {
    match line.split_once("msg=") {
        Some((_, msg)) => {
            let msg = msg.trim();
            let msg = msg.strip_prefix('"').map(|m| m.split('"').next().unwrap_or(m)).unwrap_or(msg);
            msg.to_string()
        }
        None => line.trim().to_string(),
    }
}

pub async fn create_plan(look: &Look, request: &CreateRequest) -> EngineResult<CreatePlan> {
    let limactl = limactl(look)?;
    let distro =
        catalog::distro(&request.image).ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no image called {}.", shown(&request.image))))?;
    let template = distro.lima.ok_or_else(|| EngineError::Unsupported(format!("Lima has no template for {}.", distro.title)))?;
    let name = super::check_name(&request.name)?;
    if instances(&limactl).await?.iter().any(|i| i.name.eq_ignore_ascii_case(&name)) {
        return Err(EngineError::InvalidInput(format!("Lima already has an instance called {name}.")));
    }
    let locator = format!("template://{template}");
    Ok(CreatePlan {
        provider: Provider::Lima,
        name: name.clone(),
        image: distro.id.into(),
        title: distro.title.into(),
        location: None,
        user: None,
        download_bytes: None,
        source: locator.clone(),
        sha256: None,
        steps: vec![
            PlanStep {
                id: "create".into(),
                title: format!("Create {name} from Lima's {template} template"),
                detail: format!("limactl create --name={name} --tty=false {locator}"),
            },
            PlanStep {
                id: "start".into(),
                title: format!("Start {name}"),
                detail: "Lima downloads the image its template pins, checks its digest and boots it. Your home folder is shared with it.".into(),
            },
        ],
    })
}

pub async fn create(look: &Look, plan: &CreatePlan, token: &CancellationToken, send: super::Reporter<'_>) -> EngineResult<Report> {
    let limactl = limactl(look)?;
    let titles: Vec<(String, String)> = plan.steps.iter().map(|s| (s.id.clone(), s.title.clone())).collect();
    let steps: Vec<(&str, &str)> = titles.iter().map(|(id, title)| (id.as_str(), title.as_str())).collect();
    let mut t = Timeline::new("create", Provider::Lima, &plan.name, &steps, send);
    let result = async {
        t.run("create");
        let started = Instant::now();
        stream(&limactl, &strings(&["create", &format!("--name={}", plan.name), "--tty=false", &plan.source]), "create", &mut t, token).await?;
        t.pass("create", format!("Created in {}", snapshots::seconds(started.elapsed())));
        t.run("start");
        let started = Instant::now();
        stream(&limactl, &strings(&["start", &plan.name, "--tty=false"]), "start", &mut t, token).await?;
        t.pass("start", format!("Running after {}", snapshots::seconds(started.elapsed())));
        Store::update(&look.data_dir, |store| {
            store.made.insert(machine_id(Provider::Lima, &plan.name), Made { image: Some(plan.image.clone()), user: None, created_ms: now_ms(), from: None });
        })?;
        Ok::<(), EngineError>(())
    }
    .await;
    match result {
        Ok(()) => Ok(t.verdict(StepStatus::Pass, format!("{} is ready: {}.", plan.name, plan.title))),
        Err(e) => {
            // A half-made instance would only be in the way of trying again.
            let _ = run(&limactl, &["delete", "--force", &plan.name], STOP).await;
            t.failed(&e);
            Err(e)
        }
    }
}

pub async fn act(look: &Look, machine: &Machine, action: Action) -> EngineResult<()> {
    let limactl = limactl(look)?;
    match action {
        Action::Start => run(&limactl, &["start", &machine.name, "--tty=false"], STOP).await.map(drop),
        Action::Stop => run(&limactl, &["stop", &machine.name], STOP).await.map(drop),
        Action::SetDefault => Err(EngineError::Unsupported(machine.can.set_default.reason.clone().unwrap_or_default())),
    }
}

pub fn shell(look: &Look, name: &str) -> EngineResult<(PathBuf, Vec<String>)> {
    Ok((limactl(look)?, strings(&["shell", name])))
}

pub async fn delete(look: &Look, machine: &Machine) -> EngineResult<()> {
    let limactl = limactl(look)?;
    run(&limactl, &["delete", "--force", &machine.name], STOP).await.map(drop)
}

pub async fn duplicate(look: &Look, machine: &Machine, to: &str, token: &CancellationToken, send: super::Reporter<'_>) -> EngineResult<Report> {
    let limactl = limactl(look)?;
    if instances(&limactl).await?.iter().any(|i| i.name.eq_ignore_ascii_case(to)) {
        return Err(EngineError::InvalidInput(format!("Lima already has an instance called {to}.")));
    }
    let title = format!("Copy {} into {to}", machine.name);
    let mut t = Timeline::new("duplicate", Provider::Lima, to, &[("copy", &title)], send);
    t.run("copy");
    let started = Instant::now();
    match stream(&limactl, &strings(&["clone", &machine.name, to, "--tty=false"]), "copy", &mut t, token).await {
        Ok(()) => {
            t.pass("copy", format!("Copied in {}", snapshots::seconds(started.elapsed())));
            let from = Store::load(&look.data_dir).made.get(&machine.id).cloned();
            Store::update(&look.data_dir, |store| {
                store.made.insert(
                    machine_id(Provider::Lima, to),
                    Made { image: from.and_then(|m| m.image), user: None, created_ms: now_ms(), from: Some(machine.id.clone()) },
                );
            })?;
            Ok(t.verdict(StepStatus::Pass, format!("{to} is a copy of {}.", machine.name)))
        }
        Err(e) => {
            let _ = run(&limactl, &["delete", "--force", to], STOP).await;
            t.failed(&e);
            Err(e)
        }
    }
}

// ───────────── Snapshots ─────────────

/// Reads `limactl snapshot list --json` (one object a line), or the table older Lima prints.
pub fn parse_snapshots(out: &str) -> Vec<(String, Option<u64>)> {
    let records = json_records(out);
    if !records.is_empty() {
        return records
            .iter()
            .filter_map(|r| {
                let tag = r.get("tag").and_then(Value::as_str)?.to_string();
                let at = r.get("createdAt").and_then(Value::as_str).and_then(parse_time).map(|s| s as u64 * 1000);
                Some((tag, at))
            })
            .collect();
    }
    // `ID  TAG  CREATED` (Lima 2), or qemu-img's `ID  TAG  VM SIZE  DATE  VM CLOCK` (Lima 1).
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("ID") && !l.starts_with("Snapshot list"))
        .filter_map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            let tag = words.get(1)?.to_string();
            let at = words.get(2).and_then(|w| parse_time(w)).or_else(|| words.windows(2).find_map(|w| parse_time(&format!("{} {}", w[0], w[1]))));
            Some((tag, at.map(|s| s as u64 * 1000)))
        })
        .collect()
}

pub async fn snapshots(look: &Look, machine: &Machine) -> EngineResult<Vec<Snapshot>> {
    let limactl = limactl(look)?;
    let out = match run(&limactl, &["snapshot", "list", &machine.name, "--json"], QUICK).await {
        Ok(out) => out,
        // Lima before 2.0 has no --json.
        Err(_) => run(&limactl, &["snapshot", "list", &machine.name], QUICK).await?,
    };
    let mut list: Vec<Snapshot> = parse_snapshots(&out)
        .into_iter()
        .map(|(tag, at)| Snapshot {
            reason: if agents(&tag) { Reason::Agent } else { Reason::You },
            id: tag,
            machine: machine.id.clone(),
            provider: Provider::Lima,
            name: machine.name.clone(),
            taken_ms: at.unwrap_or(0),
            file: None,
            bytes: 0,
            tar_bytes: None,
            took_ms: None,
            note: None,
            version: None,
            default_uid: None,
            os: machine.os.clone(),
            docker: false,
            sha256: None,
        })
        .collect();
    list.sort_by(|a, b| b.taken_ms.cmp(&a.taken_ms).then_with(|| b.id.cmp(&a.id)));
    Ok(list)
}

/// A tag Quayside made: the time it was taken, as `snapshots::new_id` writes it.
pub fn ours(tag: &str) -> bool {
    let base = tag.split('-').take(2).collect::<Vec<_>>();
    base.len() == 2 && base[0].len() == 8 && base[1].len() == 6 && base.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

/// What marks a snapshot an agent took: Lima keeps no note beside a snapshot, so its tag says so.
const AGENT_TAG: &str = "-agent";

/// A tag Quayside made for an agent's snapshot.
pub fn agents(tag: &str) -> bool {
    ours(tag) && tag.ends_with(AGENT_TAG)
}

/// A new snapshot's tag: the time it's taken, and `-agent` after it when an agent asked.
pub fn new_tag(now_ms: u64, existing: &[String], reason: Reason) -> String {
    if reason != Reason::Agent {
        return snapshots::new_id(now_ms, existing);
    }
    let bare: Vec<String> = existing.iter().map(|t| t.strip_suffix(AGENT_TAG).unwrap_or(t).to_string()).collect();
    format!("{}{AGENT_TAG}", snapshots::new_id(now_ms, &bare))
}

/// Deletes Quayside's own snapshots past the newest `keep`; ones made with `limactl` stay.
pub async fn prune(look: &Look, machine: &Machine, keep: u32) -> EngineResult<()> {
    if keep == 0 {
        return Ok(());
    }
    let limactl = limactl(look)?;
    let list = snapshots(look, machine).await?;
    for old in list.iter().filter(|s| ours(&s.id)).skip(keep as usize) {
        run(&limactl, &["snapshot", "delete", &machine.name, "--tag", &old.id], QUICK).await?;
    }
    Ok(())
}

/// After an agent's snapshot `taken`, deletes only snapshots agents took past the newest `keep`.
async fn prune_for_agent(look: &Look, machine: &Machine, keep: u32, taken: &str) -> EngineResult<snapshots::Added> {
    let limactl = limactl(look)?;
    let others: Vec<Snapshot> = snapshots(look, machine).await?.into_iter().filter(|s| ours(&s.id) && s.id != taken).collect();
    let (out, over) = snapshots::agent_pushes_out(&others, keep);
    for old in &out {
        run(&limactl, &["snapshot", "delete", &machine.name, "--tag", &old.id], QUICK).await?;
    }
    Ok(snapshots::Added { keep, dropped: out, over })
}

pub async fn snapshot_take(
    look: &Look,
    machine: &Machine,
    _note: Option<String>,
    reason: Reason,
    token: &CancellationToken,
    send: super::Reporter<'_>,
) -> EngineResult<Report> {
    let limactl = limactl(look)?;
    let existing: Vec<String> = snapshots(look, machine).await?.into_iter().map(|s| s.id).collect();
    let tag = new_tag(now_ms(), &existing, reason);
    let title = format!("Take a snapshot of {}", machine.name);
    let mut t = Timeline::new("snapshot", Provider::Lima, &machine.name, &[("snapshot", &title)], send);
    t.run("snapshot");
    let started = Instant::now();
    let result = stream(&limactl, &strings(&["snapshot", "create", &machine.name, "--tag", &tag]), "snapshot", &mut t, token).await;
    match result {
        Ok(()) => {
            t.pass("snapshot", format!("Tagged {tag} in {}", snapshots::seconds(started.elapsed())));
            let keep = Store::load(&look.data_dir).keep_of(&machine.id);
            let added = if reason == Reason::Agent {
                prune_for_agent(look, machine, keep, &tag).await?
            } else {
                prune(look, machine, keep).await?;
                snapshots::Added { keep, ..Default::default() }
            };
            Ok(t.verdict(StepStatus::Pass, format!("Took a snapshot of {}: {tag}.{}", machine.name, snapshots::added_text(&machine.name, reason, &added))))
        }
        Err(e) => {
            t.failed(&e);
            Err(e)
        }
    }
}

pub async fn snapshot_apply(look: &Look, machine: &Machine, tag: &str, token: &CancellationToken, send: super::Reporter<'_>) -> EngineResult<Report> {
    let limactl = limactl(look)?;
    if !snapshots(look, machine).await?.iter().any(|s| s.id == tag) {
        return Err(EngineError::InvalidInput(format!("{} has no snapshot {tag}.", shown(&machine.name))));
    }
    let title = format!("Put back snapshot {tag}");
    let mut t = Timeline::new("restore", Provider::Lima, &machine.name, &[("apply", &title)], send);
    t.run("apply");
    match stream(&limactl, &strings(&["snapshot", "apply", &machine.name, "--tag", tag]), "apply", &mut t, token).await {
        Ok(()) => {
            t.pass("apply", "Done");
            Ok(t.verdict(StepStatus::Pass, format!("{} is back as it was in snapshot {tag}.", machine.name)))
        }
        Err(e) => {
            t.failed(&e);
            Err(e)
        }
    }
}

pub async fn snapshot_delete(look: &Look, machine: &Machine, tag: &str) -> EngineResult<()> {
    let limactl = limactl(look)?;
    run(&limactl, &["snapshot", "delete", &machine.name, "--tag", tag], QUICK).await.map(drop)
}
