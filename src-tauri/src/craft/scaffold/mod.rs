//! Containerize a Folder. Quayside reads a project (`walk`, `detect`) and drafts what it needs to
//! run in a container (`generate`): a multi-stage Dockerfile, a `.dockerignore` and a
//! `compose.yaml` with watch rules. A proposal is only text until it's written, and writing checks
//! that each file is still the one the proposal was made from, so nothing gets overwritten that
//! the user hasn't seen as a diff. `propose` and `write` take plain paths and return plain data, so
//! a command line (`quayside init`) can call them as the window and agents do.

pub mod detect;
pub mod generate;
pub mod refine;
pub mod walk;

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};

use super::{InstructionView, StageView, context, dockerfile, rules};
use crate::{
    ai::fix::{DiffLine, diff, fingerprint},
    engine::{
        compose,
        error::{EngineError, EngineResult},
    },
    watch::propose::{self as watch, ProposedRule},
};
use detect::{AppOption, Evidence, Fact, Stack, Subproject};
use generate::Base;

/// The most text Quayside writes into one file.
const MAX_FILE_BYTES: usize = 256 << 10;
const DOCKERFILES: [&str; 2] = ["Dockerfile", "Containerfile"];
const COMPOSE_FILES: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"];

/// What the user chose; anything left out takes what Quayside detected.
#[derive(Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Choices {
    /// A base's id from the proposal's `bases`; the first one when it isn't set.
    pub base: Option<String>,
    pub port: Option<u16>,
    /// The app to containerize, by its path from the report's `apps`, when the folder holds several.
    pub project: Option<String>,
}

/// What Quayside found in the folder, as the detection report shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub stack: Stack,
    pub label: &'static str,
    pub framework: Option<&'static str>,
    pub version: Fact,
    pub tool: Fact,
    pub entry: Option<Fact>,
    pub port: Option<Fact>,
    pub evidence: Vec<Evidence>,
    pub notes: Vec<String>,
    /// The apps in the folder to choose from, when there's more than one.
    pub apps: Vec<AppOption>,
}

impl Report {
    /// What the detection report shows of a project.
    pub(crate) fn of(project: &detect::Project) -> Self {
        Self {
            stack: project.stack,
            label: project.stack.label(),
            framework: project.framework,
            version: project.version.clone(),
            tool: project.tool.clone(),
            entry: project.entry.clone(),
            port: project.port.clone(),
            evidence: project.evidence.clone(),
            notes: project.notes.clone(),
            apps: project.apps.clone(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    /// Not in the folder yet.
    New,
    /// In the folder already, exactly as drafted.
    Same,
    /// In the folder, and the draft differs.
    Changed,
}

/// One file of a proposal.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedFile {
    pub name: String,
    pub path: String,
    pub text: String,
    pub state: FileState,
    /// The fingerprint of the file in the folder now, when there is one; writing checks it's unchanged.
    pub current: Option<String>,
    /// How the draft changes the file in the folder, for one that's there.
    pub diff: Vec<DiffLine>,
}

/// The Dockerfile workbench's view of the drafted Dockerfile, checked against the folder as it
/// would be with the drafted `.dockerignore`.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub findings: Vec<rules::Finding>,
    pub instructions: Vec<InstructionView>,
    pub stages: Vec<StageView>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub folder: String,
    /// The folder's name, which becomes the app's name.
    pub name: String,
    /// `None` when Quayside found no project it knows how to containerize.
    pub report: Option<Report>,
    /// Projects in subfolders, when the folder itself isn't one.
    pub subprojects: Vec<Subproject>,
    pub bases: Vec<Base>,
    /// The base used, by id.
    pub base: Option<String>,
    /// The app the files are for, by its path, when the folder holds several.
    pub project: Option<String>,
    pub port: Option<u16>,
    pub service: Option<String>,
    pub files: Vec<ProposedFile>,
    pub review: Option<Review>,
    pub watch: Vec<ProposedRule>,
    /// Entries the walk read, and whether it stopped early in a very large folder.
    pub scanned: usize,
    pub truncated: bool,
    /// How long reading and detecting took.
    pub took_ms: u64,
}

impl Proposal {
    /// The compose file the proposal writes, or finds already written.
    pub fn compose_path(&self) -> Option<&str> {
        self.files.iter().find(|f| COMPOSE_FILES.contains(&f.name.as_str())).map(|f| f.path.as_str())
    }
}

/// A file to write, with the fingerprint of the file the user saw (`None` when there wasn't one).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WriteFile {
    pub name: String,
    pub text: String,
    pub current: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    pub folder: String,
    /// Paths written, in order.
    pub files: Vec<String>,
    /// The compose file the folder has now, to open as an app.
    pub compose: Option<String>,
}

pub(crate) fn checked_folder(folder: &Path) -> EngineResult<PathBuf> {
    if !folder.is_absolute() {
        return Err(EngineError::InvalidInput("Choose a folder by its full path.".into()));
    }
    if !folder.is_dir() {
        return Err(EngineError::InvalidInput(format!("There's no folder at {}.", folder.display())));
    }
    Ok(folder.to_path_buf())
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > MAX_FILE_BYTES {
        return Some(String::new());
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The first of `names` the folder has, or the first name.
fn existing_name<'a>(folder: &Path, names: &[&'a str]) -> &'a str {
    names.iter().copied().find(|n| folder.join(n).is_file()).unwrap_or(names[0])
}

fn proposed(folder: &Path, name: &str, text: String) -> ProposedFile {
    let path = folder.join(name);
    let current = read_text(&path);
    let (state, diff_lines) = match &current {
        None => (FileState::New, Vec::new()),
        Some(now) if now.replace("\r\n", "\n") == text => (FileState::Same, Vec::new()),
        Some(now) => (FileState::Changed, diff(&now.replace("\r\n", "\n"), &text, 3)),
    };
    ProposedFile {
        name: name.to_string(),
        path: path.to_string_lossy().into_owned(),
        state,
        current: current.as_deref().map(fingerprint),
        diff: diff_lines,
        text,
    }
}

/// The `.dockerignore` lines Quayside's check would still ask for with `ignore` in place, as the
/// check writes them.
pub(crate) fn gaps(ctx: &context::ContextFacts, ignore: &str, at: &Path) -> Vec<String> {
    let probe = ctx.clone().with_ignore(ignore, at);
    let mut out = Vec::new();
    for f in probe.found.iter().filter(|f| !f.ignored) {
        let lines: Vec<String> = if f.name == ".env" {
            vec![".env*".into(), "!.env.example".into()]
        } else if f.path.contains('/') {
            vec![format!("**/{}", f.name)]
        } else {
            vec![f.name.to_string()]
        };
        for l in lines {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}

/// The workbench's view of a Dockerfile's text: Quayside's checks against the build folder as
/// `ctx` describes it, with its instructions and stages.
pub(crate) fn review(text: &str, ctx: &context::ContextFacts) -> Review {
    let parsed = dockerfile::parse(text);
    Review {
        findings: rules::check(&parsed, ctx),
        instructions: parsed
            .instructions
            .iter()
            .map(|i| InstructionView { keyword: i.keyword.clone(), line: i.line, end_line: i.end_line, stage: i.stage })
            .collect(),
        stages: super::stage_views(&parsed),
    }
}

/// Reads `folder` and drafts its container files with `choices`. Nothing is written.
pub fn propose(folder: &Path, choices: &Choices) -> EngineResult<Proposal> {
    let folder = checked_folder(folder)?;
    let started = Instant::now();
    let tree = walk::walk(&folder);
    let project = detect::detect(&folder, &tree, choices.project.as_deref());
    let took_ms = started.elapsed().as_millis() as u64;
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.to_string_lossy().into_owned());
    let mut proposal = Proposal {
        folder: folder.to_string_lossy().into_owned(),
        name,
        report: None,
        subprojects: Vec::new(),
        bases: Vec::new(),
        base: None,
        project: None,
        port: None,
        service: None,
        files: Vec::new(),
        review: None,
        watch: Vec::new(),
        scanned: tree.scanned,
        truncated: tree.truncated,
        took_ms,
    };
    let Some(project) = project else {
        proposal.subprojects = detect::subprojects(&folder, &tree);
        return Ok(proposal);
    };
    if let Some(want) = &choices.project
        && !project.apps.iter().any(|a| &a.path == want)
    {
        return Err(EngineError::InvalidInput(if project.apps.is_empty() {
            format!("{want} isn't an app Quayside found in this folder.")
        } else {
            format!("{want} isn't one of the apps Quayside found. Choose {}.", project.apps.iter().map(|a| a.path.as_str()).collect::<Vec<_>>().join(", "))
        }));
    }
    let bases = generate::bases(&project);
    let base = match &choices.base {
        Some(id) => bases.iter().find(|b| b.id == id).ok_or_else(|| {
            EngineError::InvalidInput(format!(
                "{} images can start from {}.",
                project.stack.label(),
                bases.iter().map(|b| b.label).collect::<Vec<_>>().join(" or ")
            ))
        })?,
        None => &bases[0],
    }
    .clone();
    let port = match choices.port {
        Some(0) => return Err(EngineError::InvalidInput("Choose a port from 1 to 65535.".into())),
        Some(p) => Some(p),
        None => project.port(),
    };

    let dockerfile_name = existing_name(&folder, &DOCKERFILES);
    let compose_name = existing_name(&folder, &COMPOSE_FILES);
    let dockerfile_text = generate::dockerfile(&project, &base, port);
    let ignore_at = folder.join(".dockerignore");
    let existing_ignore = read_text(&ignore_at);
    let ctx = context::gather(&folder, &folder.join(dockerfile_name));
    let mut ignore = generate::dockerignore(&project, &[], existing_ignore.as_deref());
    let missing = gaps(&ctx, &ignore, &ignore_at);
    if !missing.is_empty() {
        ignore = generate::dockerignore(&project, &missing, existing_ignore.as_deref());
    }
    let checked_ctx = ctx.with_ignore(&ignore, &ignore_at);
    let review = review(&dockerfile_text, &checked_ctx);
    let rules = watch::rules_for_draft(&folder, &folder, dockerfile_name, &dockerfile_text, &ignore);
    let develop = watch::develop_block(&rules, "    ", "  ");
    let service = generate::service_name(port);
    let compose_text = generate::compose(&project, service, port, dockerfile_name, &develop);

    proposal.files =
        vec![proposed(&folder, dockerfile_name, dockerfile_text), proposed(&folder, ".dockerignore", ignore), proposed(&folder, compose_name, compose_text)];
    proposal.report = Some(Report::of(&project));
    proposal.bases = bases;
    proposal.base = Some(base.id.to_string());
    proposal.project = match &project.app {
        detect::App::Dotnet(app) if !project.apps.is_empty() => Some(app.project.clone()),
        _ => None,
    };
    proposal.port = port;
    proposal.service = Some(service.to_string());
    proposal.review = Some(review);
    proposal.watch = rules;
    Ok(proposal)
}

/// Writes files into `folder`. Each file must still be the one the user saw: `current` is the
/// fingerprint of the file that was there, or `None` when there wasn't one. All of them are checked
/// before any is written.
pub fn write(folder: &Path, files: &[WriteFile]) -> EngineResult<Written> {
    let folder = checked_folder(folder)?;
    if files.is_empty() || files.len() > 3 {
        return Err(EngineError::InvalidInput("Choose which files to write.".into()));
    }
    let mut seen: Vec<&str> = Vec::new();
    for f in files {
        let name = f.name.as_str();
        if !(DOCKERFILES.contains(&name) || COMPOSE_FILES.contains(&name) || name == ".dockerignore") {
            return Err(EngineError::InvalidInput(format!("Quayside only writes a Dockerfile, a .dockerignore and a compose file here, not {name}.")));
        }
        if seen.contains(&name) {
            return Err(EngineError::InvalidInput(format!("{name} is listed twice.")));
        }
        seen.push(name);
        if f.text.len() > MAX_FILE_BYTES || f.text.contains('\0') {
            return Err(EngineError::InvalidInput(format!("{name} is too large, or isn't text.")));
        }
        let path = folder.join(name);
        if path.is_dir() {
            return Err(EngineError::InvalidInput(format!("{name} is a folder in {}.", folder.display())));
        }
        match (read_text(&path), &f.current) {
            (None, None) => {}
            (None, Some(_)) => return Err(EngineError::InvalidInput(format!("{name} was removed since Quayside read the folder. Look at the files again."))),
            (Some(_), None) => {
                return Err(EngineError::InvalidInput(format!(
                    "{name} appeared since Quayside read the folder, so it wasn't overwritten. Look at the files again."
                )));
            }
            (Some(now), Some(expected)) if fingerprint(&now) != *expected => {
                return Err(EngineError::InvalidInput(format!(
                    "{name} changed since Quayside read the folder, so it wasn't overwritten. Look at the files again."
                )));
            }
            _ => {}
        }
        if DOCKERFILES.contains(&name) && dockerfile::parse(&f.text).stages.is_empty() {
            return Err(EngineError::InvalidInput(format!("{name} has no FROM line, so it isn't a Dockerfile.")));
        }
        if COMPOSE_FILES.contains(&name) {
            compose::parse_lenient(&f.text, &path, &folder, &compose::variables(&folder))
                .map_err(|e| EngineError::InvalidInput(format!("{name} doesn't read as a compose file: {e}")))?;
        }
    }
    let mut written = Vec::new();
    let order = |n: &str| {
        if DOCKERFILES.contains(&n) {
            0
        } else if n == ".dockerignore" {
            1
        } else {
            2
        }
    };
    let mut sorted: Vec<&WriteFile> = files.iter().collect();
    sorted.sort_by_key(|f| order(&f.name));
    for f in sorted {
        let path = folder.join(&f.name);
        crate::persist::write_atomic(&path, f.text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", f.name)))?;
        written.push(path.to_string_lossy().into_owned());
    }
    let compose = COMPOSE_FILES.iter().map(|n| folder.join(n)).find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned());
    Ok(Written { folder: folder.to_string_lossy().into_owned(), files: written, compose })
}

/// Writes a proposal's new files, and its changed ones too when `overwrite` is set. Files already
/// as drafted are left alone. For callers without a window, such as `quayside init`.
pub fn write_proposal(p: &Proposal, overwrite: bool) -> EngineResult<Written> {
    let files: Vec<WriteFile> = p
        .files
        .iter()
        .filter(|f| f.state == FileState::New || (overwrite && f.state == FileState::Changed))
        .map(|f| WriteFile { name: f.name.clone(), text: f.text.clone(), current: f.current.clone() })
        .collect();
    if files.is_empty() {
        return Ok(Written { folder: p.folder.clone(), files: Vec::new(), compose: p.compose_path().filter(|c| Path::new(c).is_file()).map(str::to_string) });
    }
    write(Path::new(&p.folder), &files)
}

// ───────────── Commands ─────────────

/// Reads a folder and drafts a Dockerfile, .dockerignore and compose.yaml for it, without writing.
#[crate::telemetry::command]
pub async fn craft_containerize_propose(folder: String, choices: Option<Choices>) -> EngineResult<Proposal> {
    super::joined(tauri::async_runtime::spawn_blocking(move || propose(Path::new(&folder), &choices.unwrap_or_default())).await)
}

/// Writes the chosen files into the folder, if each is still the one the user saw.
#[crate::telemetry::command]
pub async fn craft_containerize_write(folder: String, files: Vec<WriteFile>) -> EngineResult<Written> {
    super::joined(tauri::async_runtime::spawn_blocking(move || write(Path::new(&folder), &files)).await)
}

#[cfg(test)]
mod tests;
