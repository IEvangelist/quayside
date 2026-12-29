//! Parallel stacks (Labs flag `parallel-stacks`, docs/specs/w3-parallel-stacks.md): a compose file
//! in a linked git worktree runs as a stack of its own, so each branch an agent works on gets its
//! own copy of the app beside the main checkout's. The stack is named `<project>-<branch>`, gets its
//! own host ports (`ports.rs`), networks, volumes and container names, and its services get
//! `QUAYSIDE_PORT_<SERVICE>` variables saying where the others listen.
//!
//! `compose::load` asks [`adopt`] about every file it reads, so the Apps page, Watch, preflight,
//! agents and the command line all see the same stack. What a stack was given is kept with the app
//! in `apps.json`. Turning the flag off stops new stacks; a worktree that already has one keeps it,
//! names and ports included, until it's removed, so nothing it made is left behind under a name
//! Quayside no longer uses.

pub mod apply;
pub mod commands;
pub mod git;
#[cfg(test)]
mod live;
pub mod ports;
#[cfg(test)]
mod tests;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{
        Backend,
        compose::{self, Project},
        error::EngineResult,
        model::{ContainerState, EngineKind},
    },
    features::{self, FeatureId},
};
use git::Checkout;
use ports::PortMap;

/// The data folder, once Quayside has started; until then nothing becomes a stack.
static DATA: OnceLock<PathBuf> = OnceLock::new();

/// Where stack records live. Called once Quayside's data folder is known.
pub fn init(data_dir: &Path) {
    let _ = DATA.set(data_dir.to_path_buf());
}

/// Where stacks keep their records, and the Labs flags that shape them.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub data_dir: PathBuf,
    /// Parallel stacks is on: compose files in worktrees become stacks.
    pub on: bool,
    /// Local domains is on: services get names under `.localhost`.
    pub domains: bool,
}

impl Place {
    /// Quayside's own, with the flags as they are now. None before Quayside has started, which keeps
    /// tests and fixtures as they're written.
    pub fn current() -> Option<Place> {
        DATA.get().map(|dir| Place::at(dir, features::enabled(FeatureId::ParallelStacks)))
    }

    pub fn at(data_dir: &Path, on: bool) -> Place {
        Place { data_dir: data_dir.to_path_buf(), on, domains: features::enabled(FeatureId::LocalDomains) }
    }
}

/// A service's name under `.localhost` while local domains is on.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Domain {
    pub service: String,
    pub name: String,
}

/// A stack, as a project carries it and as the Apps page shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stack {
    /// The project name the compose file gives, before the stack's.
    pub base: String,
    /// The repository's main folder.
    pub repo: String,
    pub repo_name: String,
    /// The worktree's folder.
    pub worktree: String,
    /// The branch checked out, or the worktree's name while HEAD is detached.
    pub branch: String,
    pub ports: Vec<PortMap>,
    pub domains: Vec<Domain>,
    /// The worktree's folder is gone.
    pub missing: bool,
    /// The branch the stack's names were made from, which its record keeps when the branch changes.
    #[serde(skip)]
    pub named_for: String,
}

/// What `apps.json` keeps about a stack, with the app it belongs to.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackRecord {
    pub repo: String,
    pub worktree: String,
    /// The branch when the stack was made: its name and container names keep it.
    pub branch: String,
    pub base: String,
    pub ports: Vec<PortMap>,
    /// The networks and volumes it makes, so removing it finds them after the worktree is gone.
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub volumes: Vec<String>,
}

impl Stack {
    /// What `apps.json` keeps about the stack `project` is.
    pub fn record(&self, project: &Project) -> StackRecord {
        StackRecord {
            repo: self.repo.clone(),
            worktree: self.worktree.clone(),
            branch: if self.named_for.is_empty() { self.branch.clone() } else { self.named_for.clone() },
            base: self.base.clone(),
            ports: self.ports.clone(),
            networks: project.networks.iter().filter(|n| !n.external).map(|n| n.name.clone()).collect(),
            volumes: project.volumes.iter().filter(|v| !v.external).map(|v| v.name.clone()).collect(),
        }
    }

    /// A recorded stack whose compose file Quayside can't read now.
    pub fn recorded(record: &StackRecord) -> Stack {
        Stack {
            base: record.base.clone(),
            repo: record.repo.clone(),
            repo_name: repo_name(&record.repo),
            worktree: record.worktree.clone(),
            branch: record.branch.clone(),
            ports: record.ports.clone(),
            domains: Vec::new(),
            missing: !Path::new(&record.worktree).is_dir(),
            named_for: record.branch.clone(),
        }
    }
}

fn repo_name(repo: &str) -> String {
    let name = Path::new(repo).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.strip_suffix(".git").map(str::to_string).unwrap_or(name)
}

/// A stack `apps.json` keeps, with the app's engine, name and compose file.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub engine: EngineKind,
    pub name: String,
    pub file: String,
    pub record: StackRecord,
}

/// Every stack `apps.json` keeps, on every engine.
pub fn recorded(data_dir: &Path) -> Vec<Recorded> {
    crate::appmodel::recorded_stacks(data_dir)
}

/// The space local domains names each of `engine`'s stacks under, by project: `shop-feature-cart`'s
/// is `feature-cart.shop.localhost`.
pub fn domain_spaces(data_dir: &Path, engine: EngineKind) -> std::collections::HashMap<String, String> {
    recorded(data_dir).into_iter().filter(|r| r.engine == engine).map(|r| (r.name, apply::domain_space(&slug(&r.record.branch), &r.record.base))).collect()
}

/// Where a checkout is, as the Apps page groups apps by it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutView {
    /// The repository's main folder.
    pub repo: String,
    /// The repository's folder as the file system compares it, to group apps by.
    pub repo_key: String,
    pub repo_name: String,
    /// A linked worktree's folder; none in the main checkout.
    pub worktree: Option<String>,
    pub branch: Option<String>,
}

impl CheckoutView {
    pub fn of(c: &Checkout) -> CheckoutView {
        let repo = c.repo.to_string_lossy().into_owned();
        CheckoutView {
            repo_key: path_key(&repo),
            repo,
            repo_name: c.repo_name.clone(),
            worktree: c.linked().then(|| c.root.to_string_lossy().into_owned()),
            branch: c.branch.clone().or_else(|| c.head.clone()),
        }
    }

    /// The checkout a stack is in, from what the stack knows, so listing it needs no second look
    /// for git, and one whose worktree is gone still has its place.
    pub fn of_stack(stack: &Stack) -> CheckoutView {
        CheckoutView {
            repo_key: path_key(&stack.repo),
            repo: stack.repo.clone(),
            repo_name: stack.repo_name.clone(),
            worktree: Some(stack.worktree.clone()),
            branch: Some(stack.branch.clone()),
        }
    }
}

/// The checkout a compose file's folder is in, for the Apps page.
pub fn checkout(dir: &str) -> Option<CheckoutView> {
    crate::mounts::may_touch(dir).then(|| git::find(Path::new(dir))).flatten().map(|c| CheckoutView::of(&c))
}

/// A path as the file system compares it: case doesn't count on Windows and macOS.
pub fn path_key(path: &str) -> String {
    let path = git::lexical(Path::new(path.trim())).to_string_lossy().replace('\\', "/");
    let path = path.trim_end_matches('/').to_string();
    if cfg!(any(windows, target_os = "macos")) { path.to_lowercase() } else { path }
}

pub fn same_path(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b)
}

// ───────────── Making a stack ─────────────

/// The branch as part of a name: lowercase letters, digits and dashes, `feature/cart` as `feature-cart`.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(40).collect();
    let out = out.trim_end_matches('-');
    if out.is_empty() { "worktree".into() } else { out.to_string() }
}

/// What a worktree is called in a stack's name: its branch, or git's name for the worktree while
/// HEAD is detached.
fn branch_label(c: &Checkout) -> String {
    c.branch.clone().or_else(|| c.worktree.clone()).unwrap_or_else(|| "worktree".into())
}

/// The project name before the stack's: the one the file gives, except that a file at the top of a
/// worktree that doesn't set `name:` is named after its folder, which differs per worktree, so it
/// takes the repository's name instead.
fn base_name(project: &Project, c: &Checkout) -> String {
    let at_root = same_path(&project.dir, &c.root.to_string_lossy());
    let folder = c.root.file_name().map(|n| compose::project_name(&n.to_string_lossy()));
    if at_root && folder.as_deref() == Some(project.name.as_str()) { compose::project_name(&c.repo_name) } else { project.name.clone() }
}

/// `<base>-<branch>`, unless another stack has it already; then the worktree's name joins it, and
/// then a number.
fn unique_name(base: &str, slug_text: &str, c: &Checkout, records: &[Recorded], file: &str) -> String {
    let taken = |name: &str| name == base || records.iter().any(|r| r.name == name && !same_path(&r.file, file));
    let first = compose::project_name(&format!("{base}-{slug_text}"));
    if !taken(&first) {
        return first;
    }
    let with_tree = compose::project_name(&format!("{first}-{}", slug(c.worktree.as_deref().unwrap_or("worktree"))));
    if !taken(&with_tree) {
        return with_tree;
    }
    (2..).map(|n| format!("{with_tree}-{n}")).find(|n| !taken(n)).unwrap_or(with_tree)
}

/// The stack `project`, from a linked worktree, would be: none while Parallel stacks is off and the
/// worktree has no stack yet.
pub fn plan(place: &Place, project: &Project, c: &Checkout, records: &[Recorded]) -> Option<apply::Plan> {
    let mine = records.iter().find(|r| same_path(&r.file, &project.file));
    if mine.is_none() && !place.on {
        return None;
    }
    let label = branch_label(c);
    let named_for = mine.map(|r| r.record.branch.clone()).unwrap_or_else(|| label.clone());
    let base = mine.map(|r| r.record.base.clone()).unwrap_or_else(|| base_name(project, c));
    let slug_text = slug(&named_for);
    let name = mine.map(|r| r.name.clone()).unwrap_or_else(|| unique_name(&base, &slug_text, c, records, &project.file));
    let others: BTreeSet<u16> = records.iter().filter(|r| !same_path(&r.file, &project.file)).flat_map(|r| r.record.ports.iter().map(|p| p.host)).collect();
    let repo = c.repo.to_string_lossy().into_owned();
    let home = ports::home_block(&path_key(&repo), c.worktree.as_deref().unwrap_or_default());
    let kept = mine.map(|r| r.record.ports.as_slice()).unwrap_or_default();
    Some(apply::Plan {
        name,
        base,
        slug: slug_text,
        repo,
        repo_name: c.repo_name.clone(),
        worktree: c.root.to_string_lossy().into_owned(),
        branch: label,
        named_for,
        ports: ports::allocate(home, kept, &apply::wants(project), &others),
        domains: place.domains,
    })
}

/// What `compose::load` does with every project it reads: one from a linked git worktree comes back
/// as its stack, when it has one or Parallel stacks makes one. `reparse` reads the file again with
/// extra variables, for a file that uses `${QUAYSIDE_PORT_…}`.
pub fn adopt(place: Option<&Place>, project: Project, reparse: impl FnOnce(&[(String, String)]) -> EngineResult<Project>) -> Project {
    let Some(place) = place else { return project };
    if project.stack.is_some() || !crate::mounts::may_touch(&project.dir) {
        return project;
    }
    let Some(c) = git::find(Path::new(&project.dir)).filter(Checkout::linked) else { return project };
    let records = recorded(&place.data_dir);
    let Some(plan) = plan(place, &project, &c, &records) else { return project };
    let project = if project.source.contains(apply::PORT_VAR) { reparse(&apply::port_vars(&plan.ports)).unwrap_or(project) } else { project };
    apply::apply(project, &plan)
}

// ───────────── Starting and removing ─────────────

type Log<'a> = &'a mut (dyn FnMut(String) + Send);

/// Before a stack starts: each of its ports another program holds, or Windows reserved, moves to a
/// free one, and only those. Ports its own running containers hold are its own. Returns the project
/// read again with the moved ports, when any moved.
pub async fn settle(backend: &Backend, project: &Project, log: Log<'_>) -> EngineResult<Option<Project>> {
    match Place::current() {
        Some(place) if project.stack.is_some() => settle_at(&place, backend, project, log).await,
        _ => Ok(None),
    }
}

pub async fn settle_at(place: &Place, backend: &Backend, project: &Project, log: Log<'_>) -> EngineResult<Option<Project>> {
    let Some(stack) = &project.stack else { return Ok(None) };
    if stack.ports.is_empty() {
        return Ok(None);
    }
    let containers = backend.containers().await?;
    let own: BTreeSet<u16> = containers
        .iter()
        .filter(|c| c.compose_project.as_deref() == Some(project.name.as_str()) && c.state == ContainerState::Running)
        .flat_map(|c| c.ports.iter().filter_map(|p| p.host_port))
        .collect();
    if stack.ports.iter().all(|p| own.contains(&p.host)) {
        return Ok(None);
    }
    // The stack's ports, and the rest of its block, where a moved port goes.
    let mut asked: Vec<u16> = stack.ports.iter().map(|p| p.host).collect();
    if let Some(block) = stack.ports.iter().find_map(|p| ports::block_of(p.host)) {
        asked.extend((0..ports::BLOCK).map(|i| ports::block_start(block) + i));
    }
    asked.sort_unstable();
    asked.dedup();
    let owners = match crate::endpoints::owners::owners(&asked).await {
        Ok(found) => found,
        Err(e) => {
            log(format!("Note | {e} The stack starts on its ports as they are."));
            Vec::new()
        }
    };
    let reserved = crate::endpoints::reserved::excluded(false).await;
    let holder = |port: u16, protocol: &str| -> Option<String> {
        if own.contains(&port) {
            return None;
        }
        if let Some(o) = owners.iter().find(|o| o.port == port && o.protocol.as_str().eq_ignore_ascii_case(protocol)) {
            return Some(match (&o.process, o.pid) {
                (Some(process), Some(pid)) => format!("held by {process} (PID {pid})"),
                (Some(process), None) => format!("held by {process}"),
                _ => "held by another program".into(),
            });
        }
        crate::endpoints::reserved::blocking(&reserved.ranges, port).map(|_| "reserved by Windows".to_string())
    };
    let others: BTreeSet<u16> =
        recorded(&place.data_dir).iter().filter(|r| !same_path(&r.file, &project.file)).flat_map(|r| r.record.ports.iter().map(|p| p.host)).collect();
    let mut settled = stack.ports.clone();
    let moved = ports::settle(&mut settled, &others, &|port, protocol| holder(port, protocol).is_some());
    if moved.is_empty() {
        return Ok(None);
    }
    for m in &moved {
        let protocol = stack.ports.iter().find(|p| p.host == m.from).map(|p| p.protocol.as_str()).unwrap_or("tcp");
        let why = holder(m.from, protocol).unwrap_or_else(|| "taken".into());
        log(format!("Note | {}: port {} is {why}, so it moved to {}.", m.service, m.from, m.to));
    }
    let mut next = project.clone();
    if let Some(s) = next.stack.as_mut() {
        s.ports = settled;
    }
    crate::apps::remember(&place.data_dir, backend.kind, &next);
    // Read again, so everything made from the ports (variables, interpolated values) follows them.
    compose::load_at(Path::new(&project.file), Some(place)).map(Some)
}

/// The networks and volumes a stack Quayside recorded on `engine` makes, for removing it after its
/// worktree is gone: `(networks, volumes)`.
pub fn leftovers(engine: EngineKind, name: &str) -> Option<(Vec<String>, Vec<String>)> {
    let place = Place::current()?;
    recorded(&place.data_dir).into_iter().find(|r| r.engine == engine && r.name == name).map(|r| {
        let networks = if r.record.networks.is_empty() { vec![format!("{name}_default")] } else { r.record.networks };
        (networks, r.record.volumes)
    })
}

/// Where a stack's Compose override is written for `docker compose`.
pub fn override_path(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join("stacks").join(format!("{}.yaml", compose::project_name(name)))
}
