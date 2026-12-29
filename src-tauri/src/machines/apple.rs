//! Apple's container machines (`container machine`, in Apple's container CLI on a Mac with Apple
//! silicon): persistent Linux machines booted from an OCI image's own init system, with your home
//! folder shared and your user set up inside. Quayside lists them from
//! `container machine list --format json`, starts one by running `true` in it (which boots it),
//! stops, deletes, makes one the default and makes new ones from a pinned image. Apple's machines
//! have no snapshots and can't be copied.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::{
    Abilities, Action, CreatePlan, CreateRequest, Look, Machine, MachineState, Owner, PlanStep, Provider, ProviderView, Report, StepStatus, Timeline, catalog,
    machine_id, now_ms, shown,
    snapshots::{self, Made, Store},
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

const ELSEWHERE: &str = "Apple's container machines run on a Mac with Apple silicon.";
const MISSING: &str = "Apple's container CLI isn't installed.";
const NO_SNAPSHOTS: &str = "Apple's container machines have no snapshots.";
/// The first start pulls the image and boots it.
const START: Duration = Duration::from_secs(5 * 60);

/// A machine as `container machine list --format json` gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listed {
    pub id: String,
    /// running, stopped, stopping, unknown.
    pub status: String,
    pub default: bool,
    pub cpus: Option<u32>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub created_ms: Option<u64>,
}

pub fn parse_list(out: &str) -> Vec<Listed> {
    json_records(out)
        .iter()
        .filter_map(|r| {
            Some(Listed {
                id: r.get("id").and_then(Value::as_str)?.to_string(),
                status: r.get("status").and_then(Value::as_str).unwrap_or_default().to_string(),
                default: r.get("default").and_then(Value::as_bool).unwrap_or(false),
                cpus: r.get("cpus").and_then(Value::as_u64).map(|c| c as u32),
                memory_bytes: r.get("memory").and_then(Value::as_u64),
                disk_bytes: r.get("diskSize").and_then(Value::as_u64),
                created_ms: r.get("createdDate").and_then(Value::as_str).and_then(parse_time).map(|s| s as u64 * 1000),
            })
        })
        .collect()
}

pub fn state(status: &str) -> MachineState {
    match status.to_ascii_lowercase().as_str() {
        "running" => MachineState::Running,
        "stopped" => MachineState::Stopped,
        "stopping" => MachineState::Stopping,
        _ => MachineState::Unknown,
    }
}

pub fn abilities(state: MachineState, default: bool) -> Abilities {
    let running = state == MachineState::Running;
    Abilities {
        start: if running { Ability::no("It's running.") } else { Ability::yes() },
        stop: if running { Ability::yes() } else { Ability::no("It isn't running.") },
        terminal: Ability::yes(),
        files: Ability::no("Your home folder is the machine's home folder too; open a terminal to reach the rest of its files."),
        set_default: if default { Ability::no("It's the default machine.") } else { Ability::yes() },
        duplicate: Ability::no("Apple's container machines can't be copied."),
        delete: Ability::yes(),
        snapshot: Ability::no(NO_SNAPSHOTS),
        restore: Ability::no(NO_SNAPSHOTS),
    }
}

pub fn machine(store: &Store, listed: &Listed) -> Machine {
    let id = machine_id(Provider::Apple, &listed.id);
    let state = state(&listed.status);
    let made = store.made.get(&id);
    Machine {
        id: id.clone(),
        provider: Provider::Apple,
        name: listed.id.clone(),
        state,
        default: listed.default,
        version: None,
        os: made.and_then(|m| m.image.as_deref()).and_then(catalog::distro).map(|d| d.title.to_string()),
        arch: Some("aarch64".into()),
        cpus: listed.cpus,
        memory_bytes: listed.memory_bytes,
        disk_bytes: listed.disk_bytes,
        disk_limit_bytes: None,
        path: None,
        owner: Owner::You,
        engine: None,
        docker: false,
        user: None,
        created_ms: listed.created_ms.or(made.map(|m| m.created_ms)),
        image: made.and_then(|m| m.image.clone()),
        snapshots: store.summary(&id),
        note: None,
        can: abilities(state, listed.default),
    }
}

fn container(look: &Look) -> EngineResult<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Err(EngineError::Unsupported(ELSEWHERE.into()));
    }
    look.container.clone().ok_or_else(|| EngineError::Unsupported(MISSING.into()))
}

async fn listed(container: &Path) -> EngineResult<Vec<Listed>> {
    let out = cli::capture(container, &strings(&["machine", "list", "--format", "json"]), Duration::from_secs(30)).await?;
    if !out.success {
        return Err(cli::command_error(&out.stderr, &out.stdout));
    }
    Ok(parse_list(&out.stdout))
}

pub async fn list(look: &Look, store: &Store) -> (ProviderView, Vec<Machine>) {
    let base = |reason: Option<String>| ProviderView {
        provider: Provider::Apple,
        label: Provider::Apple.label(),
        available: reason.is_none(),
        create: reason.clone().map_or_else(Ability::yes, Ability::no),
        snapshots: Ability::no(NO_SNAPSHOTS),
        reason,
        version: None,
    };
    let exe = match container(look) {
        Ok(exe) => exe,
        Err(e) => return (base(Some(e.to_string())), Vec::new()),
    };
    match listed(&exe).await {
        Ok(list) => (base(None), list.iter().map(|l| machine(store, l)).collect()),
        // Versions before `container machine` say the command is unknown.
        Err(e) => (base(Some(format!("This version of Apple's container CLI has no machines: {e} Update it to use them."))), Vec::new()),
    }
}

async fn run(container: &Path, args: &[&str], timeout: Duration) -> EngineResult<String> {
    let out = cli::capture(container, &strings(args), timeout).await?;
    if out.success { Ok(out.stdout) } else { Err(crate::streams::exit_error(container, None, &out.stderr, &out.stdout)) }
}

pub async fn create_plan(look: &Look, request: &CreateRequest) -> EngineResult<CreatePlan> {
    let exe = container(look)?;
    let distro =
        catalog::distro(&request.image).ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no image called {}.", shown(&request.image))))?;
    let image = distro
        .apple
        .ok_or_else(|| EngineError::Unsupported(format!("Apple's machines boot an image's own init system, which the {} image doesn't have.", distro.title)))?;
    let name = super::check_name(&request.name)?;
    if listed(&exe).await?.iter().any(|l| l.id.eq_ignore_ascii_case(&name)) {
        return Err(EngineError::InvalidInput(format!("There's already a machine called {name}.")));
    }
    Ok(CreatePlan {
        provider: Provider::Apple,
        name: name.clone(),
        image: distro.id.into(),
        title: distro.title.into(),
        location: None,
        user: None,
        download_bytes: None,
        source: image.into(),
        sha256: image.split_once("@sha256:").map(|(_, d)| d.to_string()),
        steps: vec![PlanStep {
            id: "create".into(),
            title: format!("Create {name} from {}", image.split('@').next().unwrap_or(image)),
            detail: format!(
                "container machine create {image} --name {name}. Apple's machines share your home folder read and write and give your user sudo without a password."
            ),
        }],
    })
}

async fn stream(exe: &Path, args: &[String], id: &str, t: &mut Timeline<'_>, token: &CancellationToken) -> EngineResult<()> {
    crate::streams::stream_lines(exe, args, token.clone(), |signal| {
        if let Signal::Line { text, .. } = signal {
            t.say(id, &text);
        }
    })
    .await
}

pub async fn create(look: &Look, plan: &CreatePlan, token: &CancellationToken, send: super::Reporter<'_>) -> EngineResult<Report> {
    let exe = container(look)?;
    let titles: Vec<(String, String)> = plan.steps.iter().map(|s| (s.id.clone(), s.title.clone())).collect();
    let steps: Vec<(&str, &str)> = titles.iter().map(|(id, title)| (id.as_str(), title.as_str())).collect();
    let mut t = Timeline::new("create", Provider::Apple, &plan.name, &steps, send);
    t.run("create");
    let started = Instant::now();
    match stream(&exe, &strings(&["machine", "create", &plan.source, "--name", &plan.name]), "create", &mut t, token).await {
        Ok(()) => {
            t.pass("create", format!("Created in {}", snapshots::seconds(started.elapsed())));
            Store::update(&look.data_dir, |store| {
                store
                    .made
                    .insert(machine_id(Provider::Apple, &plan.name), Made { image: Some(plan.image.clone()), user: None, created_ms: now_ms(), from: None });
            })?;
            Ok(t.verdict(StepStatus::Pass, format!("{} is ready: {}.", plan.name, plan.title)))
        }
        Err(e) => {
            let _ = run(&exe, &["machine", "delete", &plan.name], START).await;
            t.failed(&e);
            Err(e)
        }
    }
}

pub async fn act(look: &Look, machine: &Machine, action: Action) -> EngineResult<()> {
    let exe = container(look)?;
    match action {
        Action::Start => run(&exe, &["machine", "run", "-n", &machine.name, "--", "true"], START).await.map(drop),
        Action::Stop => run(&exe, &["machine", "stop", &machine.name], START).await.map(drop),
        Action::SetDefault => run(&exe, &["machine", "set-default", &machine.name], Duration::from_secs(30)).await.map(drop),
    }
}

pub fn shell(look: &Look, name: &str) -> EngineResult<(PathBuf, Vec<String>)> {
    Ok((container(look)?, strings(&["machine", "run", "-n", name])))
}

pub async fn delete(look: &Look, machine: &Machine) -> EngineResult<()> {
    let exe = container(look)?;
    run(&exe, &["machine", "delete", &machine.name], START).await.map(drop)
}
