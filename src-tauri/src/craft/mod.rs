//! Image craft: checks and fixes for Dockerfiles (`dockerfile`, `context`, `rules`), base image
//! advice (`bases`), publish readiness for built images (`readiness`) and Containerize a Folder
//! (`scaffold`). The Builds page's Dockerfile workbench, the Readiness tab on image detail and the
//! Containerize page use these commands; agents use the same checks through the MCP server.

pub mod bases;
pub mod complete;
pub mod context;
pub mod dockerfile;
pub mod editor;
pub mod eol;
pub mod readiness;
pub mod rules;
pub mod scaffold;
pub mod new_dockerfile;
pub mod validate;

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

use regex::Regex;
use serde::Serialize;
use tauri::{AppHandle, State};
use tokio_util::sync::CancellationToken;

use crate::{
    ai::fix::{DiffLine, diff, fingerprint},
    builds::{BuildArgHint, DockerfileInfo},
    engine::{
        Backend, ObjectType,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    state::AppState,
};
use context::ContextFacts;
use dockerfile::{Parsed, arg_decls, parse};
use rules::{Edit, Finding, Target};

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InstructionView {
    pub keyword: String,
    pub line: usize,
    pub end_line: usize,
    pub stage: Option<usize>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StageView {
    pub index: usize,
    pub name: Option<String>,
    pub base: String,
    pub line: usize,
    /// The earlier stage it starts from, when its base is one.
    pub from_stage: Option<usize>,
    /// Earlier stages it copies files from.
    pub copies_from: Vec<usize>,
    /// The image it starts from, when that's a registry image (not a stage, `scratch` or a variable).
    pub image: Option<String>,
    pub is_final: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub path: String,
    pub context: String,
    pub text: String,
    pub fingerprint: String,
    /// The ignore file that applies, or where a new one would go.
    pub ignore_file: String,
    pub ignore_exists: bool,
    pub findings: Vec<Finding>,
    pub instructions: Vec<InstructionView>,
    pub stages: Vec<StageView>,
    pub info: DockerfileInfo,
    pub context_truncated: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub created: bool,
    pub diff: Vec<DiffLine>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FixPreview {
    pub files: Vec<FileChange>,
    pub applied: Vec<String>,
    /// Fixes that no longer apply, with why.
    pub skipped: Vec<String>,
}

const DOCKERFILE_NAMES: [&str; 2] = ["dockerfile", "containerfile"];

/// Whether a file name is one people give Dockerfiles: `Dockerfile`, `Containerfile`,
/// `Dockerfile.dev`, `api.Dockerfile`.
fn dockerfile_name(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    DOCKERFILE_NAMES.iter().any(|d| name == *d || name.starts_with(&format!("{d}.")) || name.ends_with(&format!(".{d}")))
}

/// What can be built: named stages and build arguments, for the build dialog.
pub fn build_info(p: &Parsed) -> DockerfileInfo {
    let mut info = DockerfileInfo { from_count: p.stages.len(), ..DockerfileInfo::default() };
    for s in &p.stages {
        if let Some(name) = &s.name
            && !info.stages.contains(name)
        {
            info.stages.push(name.clone());
        }
    }
    for ins in p.instructions.iter().filter(|i| i.keyword == "ARG") {
        for (key, value) in arg_decls(&ins.args) {
            if !info.args.iter().any(|a| a.key == key) {
                info.args.push(BuildArgHint { key, value });
            }
        }
    }
    info
}

fn stage_index(p: &Parsed, name: &str, before: usize) -> Option<usize> {
    if let Ok(n) = name.parse::<usize>() {
        return (n < before).then_some(n);
    }
    p.stages[..before].iter().rposition(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

fn stage_views(p: &Parsed) -> Vec<StageView> {
    p.stages
        .iter()
        .map(|s| {
            let from_stage = stage_index(p, &s.base, s.index);
            let mut copies_from: Vec<usize> = p.stage_instructions(s).filter_map(|i| i.flag_value("from")).filter_map(|f| stage_index(p, f, s.index)).collect();
            copies_from.dedup();
            let image = (from_stage.is_none() && s.base != "scratch" && !s.base.contains('$') && !s.base.is_empty()).then(|| s.base.clone());
            StageView {
                index: s.index,
                name: s.name.clone(),
                base: s.base.clone(),
                line: s.line,
                from_stage,
                copies_from,
                image,
                is_final: s.index + 1 == p.stages.len(),
            }
        })
        .collect()
}

/// The image the final stage starts from, following references to earlier stages.
pub fn final_base(p: &Parsed) -> Option<String> {
    let views = stage_views(p);
    let mut at = views.last()?;
    while let Some(earlier) = at.from_stage {
        at = &views[earlier];
    }
    at.image.clone()
}

fn read(path: &Path) -> EngineResult<String> {
    crate::builds::read_dockerfile(path)?.ok_or_else(|| EngineError::InvalidInput("This file is too large to be a Dockerfile.".into()))
}

/// Reads a file the window names, only when it's a Dockerfile: by its name, or because it parses
/// as one (its first instruction is FROM or ARG, and every instruction is a real one).
fn read_dockerfile(path: &Path) -> EngineResult<(String, Parsed)> {
    if !path.is_absolute() || !path.is_file() {
        return Err(EngineError::InvalidInput(format!("There's no file at {}.", path.display())));
    }
    let text = read(path)?;
    let parsed = parse(&text);
    let looks_like = !parsed.stages.is_empty()
        && parsed.instructions.first().is_some_and(|i| i.keyword == "FROM" || i.keyword == "ARG")
        && !parsed.errors.iter().any(|e| e.message.contains("isn't a Dockerfile instruction"));
    if !dockerfile_name(path) && !looks_like {
        return Err(EngineError::InvalidInput(format!(
            "{} doesn't look like a Dockerfile.",
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        )));
    }
    Ok((text, parsed))
}

fn context_of(dockerfile: &Path, context: Option<&str>) -> EngineResult<PathBuf> {
    match context.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => {
            let dir = PathBuf::from(c);
            if dir.is_absolute() && dir.is_dir() { Ok(dir) } else { Err(EngineError::InvalidInput(format!("There's no folder at {c}."))) }
        }
        None => dockerfile.parent().map(Path::to_path_buf).ok_or_else(|| EngineError::InvalidInput("The Dockerfile has no folder.".into())),
    }
}

fn ignore_path(ctx: &ContextFacts, context: &Path) -> PathBuf {
    ctx.ignore_file.clone().unwrap_or_else(|| context.join(".dockerignore"))
}

fn checked(path: &Path, context: &Path, text: String, parsed: &Parsed, ctx: &ContextFacts) -> Check {
    Check {
        path: path.to_string_lossy().into_owned(),
        context: context.to_string_lossy().into_owned(),
        fingerprint: fingerprint(&text),
        ignore_file: ignore_path(ctx, context).to_string_lossy().into_owned(),
        ignore_exists: ctx.ignore_file.is_some(),
        findings: rules::check(parsed, ctx),
        instructions: parsed
            .instructions
            .iter()
            .map(|i| InstructionView { keyword: i.keyword.clone(), line: i.line, end_line: i.end_line, stage: i.stage })
            .collect(),
        stages: stage_views(parsed),
        info: build_info(parsed),
        context_truncated: ctx.truncated,
        text,
    }
}

/// Checks the Dockerfile at `path`, built with `context` (its own folder when `None`). The folder's
/// facts are read fresh and kept, so the editor's checks as you type don't read the folder again.
pub fn check_file(path: &Path, context: Option<&str>) -> EngineResult<Check> {
    let (text, parsed) = read_dockerfile(path)?;
    let context = context_of(path, context)?;
    let ctx = editor::FACTS.walk(&context, path);
    Ok(checked(path, &context, text, &parsed, &ctx))
}

// ───────────── Fixes ─────────────

/// Lines plus how the file ended them, so a fix keeps CRLF and the final newline as they were.
struct Lines {
    lines: Vec<String>,
    crlf: bool,
    trailing: bool,
}

impl Lines {
    fn of(text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let trailing = body.ends_with('\n');
        let body = body.strip_suffix('\n').unwrap_or(body);
        let lines = if body.is_empty() && !trailing { Vec::new() } else { body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect() };
        Self { lines, crlf, trailing }
    }

    fn text(&self) -> String {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut out = self.lines.join(nl);
        if self.trailing && !self.lines.is_empty() {
            out.push_str(nl);
        }
        out
    }

    fn apply(&mut self, e: &Edit) {
        if e.start == usize::MAX {
            while self.lines.last().is_some_and(|l| l.trim().is_empty()) {
                self.lines.pop();
            }
            self.lines.extend(e.text.iter().cloned());
            self.trailing = true;
            return;
        }
        let start = (e.start - 1).min(self.lines.len());
        let end = if e.end + 1 == e.start { start } else { e.end.min(self.lines.len()) };
        self.lines.splice(start..end, e.text.iter().cloned());
    }
}

static IMAGE_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._\-/:@]{0,254}$").expect("image reference pattern"));

struct Planned {
    before: String,
    after: Lines,
    ignore_path: PathBuf,
    ignore_before: Option<String>,
    ignore_after: Option<Lines>,
    applied: Vec<String>,
    skipped: Vec<String>,
}

/// Whether the Dockerfile is inside its build folder. A Dockerfile the editor has open but that
/// isn't on disk (yet, or any more) counts by its folder.
fn inside(context: &Path, dockerfile: &Path) -> bool {
    let file = dockerfile.canonicalize().ok().or_else(|| Some(dockerfile.parent()?.canonicalize().ok()?.join(dockerfile.file_name()?)));
    match (context.canonicalize(), file) {
        (Ok(c), Some(d)) => d.starts_with(c),
        _ => false,
    }
}

/// What fixes start from: a Dockerfile's text, where it is, and its build folder's facts. Fixes to
/// a file and fixes to the editor's text share `plan` through it.
struct FixSource<'a> {
    path: &'a Path,
    context: PathBuf,
    text: String,
    parsed: Parsed,
    ctx: ContextFacts,
}

/// The Dockerfile at `path` as fixes start from it, if it's still the one that was checked.
fn file_source<'a>(path: &'a Path, context: Option<&str>, expected: &str) -> EngineResult<FixSource<'a>> {
    let (text, parsed) = read_dockerfile(path)?;
    if fingerprint(&text) != expected {
        return Err(EngineError::InvalidInput("The Dockerfile changed since Quayside checked it. Check it again.".into()));
    }
    let context = context_of(path, context)?;
    let ctx = context::gather(&context, path);
    Ok(FixSource { path, context, text, parsed, ctx })
}

struct Pending {
    id: String,
    rule: String,
    /// The finding's line, kept current as earlier edits move it.
    line: usize,
    /// Where its first edit to the Dockerfile lands, for ordering.
    at: usize,
    insert: bool,
}

/// Works out what the requested fixes change, without writing anything. Fixes apply from the
/// bottom of the file up, and every edit moves the lines of the fixes still waiting below it.
fn plan(source: FixSource<'_>, fixes: &[String]) -> EngineResult<Planned> {
    if fixes.is_empty() || fixes.len() > 200 {
        return Err(EngineError::InvalidInput("Choose which fixes to make.".into()));
    }
    let FixSource { path, context, text: before, parsed, mut ctx } = source;
    let ignore_at = ignore_path(&ctx, &context);
    let ignore_before = ctx.ignore_file.as_ref().map(|f| std::fs::read_to_string(f).unwrap_or_default());
    let may_write_ignore = inside(&context, path);

    let original = rules::check(&parsed, &ctx);
    let (mut applied, mut skipped) = (Vec::new(), Vec::new());
    let mut pending: Vec<Pending> = Vec::new();
    for id in fixes {
        if pending.iter().any(|p| &p.id == id) {
            continue;
        }
        if let Some(rest) = id.strip_prefix("base:") {
            let line = rest.split(':').next().and_then(|l| l.parse().ok()).unwrap_or(0);
            pending.push(Pending { id: id.clone(), rule: "base".into(), line, at: line, insert: false });
            continue;
        }
        match original.iter().find(|f| &f.id == id && f.fixable) {
            Some(f) => {
                let first = f.edits.iter().filter(|e| e.target == Target::Dockerfile).map(|e| e.start).min().unwrap_or(f.line);
                let insert = f.edits.iter().any(|e| e.end + 1 == e.start);
                pending.push(Pending { id: id.clone(), rule: f.rule.to_string(), line: f.line, at: first, insert });
            }
            None => skipped.push(format!("{id}: no longer applies")),
        }
    }
    pending.sort_by(|a, b| b.at.cmp(&a.at).then(a.insert.cmp(&b.insert)));

    let mut after = Lines::of(&before);
    let mut ignore = ignore_before.as_deref().map(Lines::of);
    for i in 0..pending.len() {
        let (id, rule, line) = (pending[i].id.clone(), pending[i].rule.clone(), pending[i].line);
        if rule == "base" {
            let image = id.splitn(3, ':').nth(2).unwrap_or("");
            let current = parse(&after.text());
            match current.stages.iter().find(|s| s.line == line) {
                Some(s) if IMAGE_REF.is_match(image) && !s.base.contains('$') => match after.lines[line - 1].find(&s.base) {
                    Some(at) => {
                        let text = &after.lines[line - 1];
                        after.lines[line - 1] = format!("{}{}{}", &text[..at], image, &text[at + s.base.len()..]);
                        applied.push(id);
                    }
                    None => skipped.push(format!("{id}: the image isn't on the FROM line itself")),
                },
                _ => skipped.push(format!("{id}: line {line} isn't a FROM line Quayside can change")),
            }
            continue;
        }
        let current = parse(&after.text());
        let Some(f) = rules::check(&current, &ctx).into_iter().find(|f| f.rule == rule && f.line == line && f.fixable) else {
            skipped.push(format!("{id}: no longer applies"));
            continue;
        };
        if f.edits.iter().any(|e| e.target == Target::Ignore) && !may_write_ignore {
            skipped.push(format!("{id}: the Dockerfile isn't inside its build folder, so Quayside won't write a .dockerignore there"));
            continue;
        }
        for e in &f.edits {
            match e.target {
                Target::Dockerfile => {
                    after.apply(e);
                    let inserted = e.end + 1 == e.start;
                    let removed = if inserted { 0 } else { e.end + 1 - e.start };
                    let delta = e.text.len() as isize - removed as isize;
                    for later in &mut pending[i + 1..] {
                        let moves = if inserted { later.line >= e.start } else { later.line > e.end };
                        if moves {
                            later.line = (later.line as isize + delta).max(1) as usize;
                        }
                    }
                }
                Target::Ignore => {
                    let lines = ignore.get_or_insert_with(|| Lines { lines: Vec::new(), crlf: false, trailing: true });
                    lines.apply(e);
                    ctx = ctx.with_ignore(&lines.text(), &ignore_at);
                }
            }
        }
        applied.push(id);
    }
    let ignore_after = ignore.filter(|l| Some(l.text()) != ignore_before);
    Ok(Planned { before, after, ignore_path: ignore_at, ignore_before, ignore_after, applied, skipped })
}

/// What a plan changes, as diffs: the Dockerfile, then its .dockerignore when a fix changes that.
fn changes(path: &Path, p: &Planned) -> Vec<FileChange> {
    let mut files = Vec::new();
    let after = p.after.text();
    if after != p.before {
        files.push(FileChange { path: path.to_string_lossy().into_owned(), created: false, diff: diff(&p.before, &after, 3) });
    }
    if let Some(ignore) = &p.ignore_after {
        files.push(FileChange {
            path: p.ignore_path.to_string_lossy().into_owned(),
            created: p.ignore_before.is_none(),
            diff: diff(p.ignore_before.as_deref().unwrap_or(""), &ignore.text(), 3),
        });
    }
    files
}

pub fn preview(path: &Path, context: Option<&str>, expected: &str, fixes: &[String]) -> EngineResult<FixPreview> {
    let p = plan(file_source(path, context, expected)?, fixes)?;
    Ok(FixPreview { files: changes(path, &p), applied: p.applied, skipped: p.skipped })
}

pub fn apply(path: &Path, context: Option<&str>, expected: &str, fixes: &[String]) -> EngineResult<Check> {
    let p = plan(file_source(path, context, expected)?, fixes)?;
    let after = p.after.text();
    if after != p.before {
        crate::persist::write_atomic(path, after.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save the Dockerfile: {e}")))?;
    }
    if let Some(ignore) = &p.ignore_after {
        crate::persist::write_atomic(&p.ignore_path, ignore.text().as_bytes())
            .map_err(|e| EngineError::Io(format!("Quayside couldn't save {}: {e}", p.ignore_path.display())))?;
    }
    check_file(path, context)
}

// ───────────── Readiness ─────────────

/// Publish readiness for a local image. `read` reads its layers first when Quayside hasn't.
pub async fn image_readiness(
    backend: &Backend,
    data_dir: &Path,
    layer_root: Option<PathBuf>,
    reference: &str,
    read: bool,
    token: &CancellationToken,
) -> EngineResult<readiness::Readiness> {
    let inspect = backend.inspect(ObjectType::Image, reference).await?;
    let image_id = inspect.get("Id").and_then(|v| v.as_str()).unwrap_or(reference).to_string();
    let history = match crate::engine::images::history_support(backend.kind) {
        crate::engine::model::Support::Available => backend.image_history(reference).await.ok().map(|h| h.into_iter().map(|e| e.created_by).collect()),
        _ => None,
    };
    let contents = match layer_root {
        Some(root) => crate::layers::local_contents(backend, root, &image_id, reference, read, token).await?,
        None => None,
    };
    let history = history.or_else(|| contents.as_ref().map(|c| c.summary.steps.iter().map(|s| s.instruction.clone()).collect()));
    let scan = crate::security::report(data_dir, backend.kind, reference).or_else(|| crate::security::report(data_dir, backend.kind, &image_id));
    let sbom = crate::sbom::report(data_dir, backend.kind, &image_id).is_some();
    let built_from = crate::builds::list(data_dir, Some(backend.kind), |_| false)
        .into_iter()
        .find(|b| b.image_id.as_deref() == Some(image_id.as_str()))
        .and_then(|b| crate::builds::dockerfile(&b).ok())
        .and_then(|d| final_base(&parse(&d.text)));
    let facts = readiness::Facts {
        reference,
        image_id: &image_id,
        inspect: &inspect,
        history,
        contents: contents.as_ref(),
        scan: scan.as_ref().map(|s| &s.summary),
        sbom,
        built_from,
    };
    Ok(readiness::assess(&facts))
}

// ───────────── Commands ─────────────

fn joined<T>(r: Result<EngineResult<T>, tauri::Error>) -> EngineResult<T> {
    r.map_err(|e| EngineError::Io(e.to_string()))?
}

/// Checks a Dockerfile and its build folder.
#[crate::telemetry::command]
pub async fn craft_dockerfile_check(path: String, context: Option<String>) -> EngineResult<Check> {
    joined(tauri::async_runtime::spawn_blocking(move || check_file(Path::new(&path), context.as_deref())).await)
}

/// What the chosen fixes would change, as diffs, without writing anything.
#[crate::telemetry::command]
pub async fn craft_dockerfile_fix_preview(path: String, context: Option<String>, fingerprint: String, fixes: Vec<String>) -> EngineResult<FixPreview> {
    joined(tauri::async_runtime::spawn_blocking(move || preview(Path::new(&path), context.as_deref(), &fingerprint, &fixes)).await)
}

/// Makes the chosen fixes, if the Dockerfile is still the one that was checked, and checks it again.
#[crate::telemetry::command]
pub async fn craft_dockerfile_fix_apply(path: String, context: Option<String>, fingerprint: String, fixes: Vec<String>) -> EngineResult<Check> {
    joined(tauri::async_runtime::spawn_blocking(move || apply(Path::new(&path), context.as_deref(), &fingerprint, &fixes)).await)
}

/// Smaller images of the same version, confirmed and sized from their registries.
#[crate::telemetry::command]
pub async fn craft_base_advice(image: String) -> EngineResult<bases::BaseAdvice> {
    bases::advise(&image).await
}

/// Whether a local image is ready to publish. With `read_layers`, reads its layers first (as a
/// cancellable job when `job_id` is given).
#[crate::telemetry::command]
pub async fn craft_image_readiness(
    app: AppHandle,
    state: State<'_, AppState>,
    engine: EngineKind,
    image: String,
    read_layers: bool,
    job_id: Option<String>,
) -> EngineResult<readiness::Readiness> {
    let backend = state.backend_for(engine)?;
    let root = crate::layers::cache_root(&app).ok();
    let token = match &job_id {
        Some(id) => state.start_job(id)?,
        None => CancellationToken::new(),
    };
    let result = image_readiness(&backend, &state.data_dir(), root, &image, read_layers, &token).await;
    if let Some(id) = &job_id {
        state.finish_job(id);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-craft-fix-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_reads_dockerfiles() {
        let dir = temp("read");
        std::fs::write(dir.join("notes.txt"), "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n").unwrap();
        std::fs::write(dir.join("build.df"), "ARG V=1\nFROM alpine:${V}\n").unwrap();
        std::fs::write(dir.join("Dockerfile.dev"), "oops\n").unwrap();
        assert!(check_file(&dir.join("notes.txt"), None).is_err());
        assert!(check_file(&dir.join("build.df"), None).is_ok(), "a file that parses as a Dockerfile is one, whatever its name");
        assert!(check_file(&dir.join("Dockerfile.dev"), None).is_ok(), "a Dockerfile's name is enough, even when it doesn't parse");
        assert!(check_file(Path::new("relative/Dockerfile"), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fixes_apply_bottom_up_and_keep_crlf() {
        let dir = temp("apply");
        let file = dir.join("Dockerfile");
        let text = "FROM node:22\r\nWORKDIR app\r\nCOPY . .\r\nCMD node server.js\r\n";
        std::fs::write(&file, text).unwrap();
        let check = check_file(&file, None).unwrap();
        let ids: Vec<String> = check.findings.iter().filter(|f| f.fixable && f.rule != "no-dockerignore").map(|f| f.id.clone()).collect();
        assert!(ids.iter().any(|i| i.starts_with("runs-as-root")) && ids.iter().any(|i| i.starts_with("shell-form-cmd")), "{ids:?}");
        let preview = preview(&file, None, &check.fingerprint, &ids).unwrap();
        assert!(preview.skipped.is_empty(), "{:?}", preview.skipped);
        let after = apply(&file, None, &check.fingerprint, &ids).unwrap();
        assert_eq!(after.text, "FROM node:22\r\nWORKDIR /app\r\nCOPY . .\r\nUSER node\r\nCMD [\"node\",\"server.js\"]\r\n");
        for id in &ids {
            let rule = id.split(':').next().unwrap();
            assert!(!after.findings.iter().any(|f| f.rule == rule), "{rule} is fixed");
        }
        assert!(apply(&file, None, &check.fingerprint, &ids).is_err(), "a stale fingerprint is refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn creates_and_extends_the_dockerignore() {
        let dir = temp("ignore");
        let file = dir.join("Dockerfile");
        std::fs::write(&file, "FROM node:22\nCOPY . .\n").unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        let check = check_file(&file, None).unwrap();
        let id = check.findings.iter().find(|f| f.rule == "no-dockerignore").unwrap().id.clone();
        let preview = preview(&file, None, &check.fingerprint, std::slice::from_ref(&id)).unwrap();
        assert!(preview.files[0].created);
        apply(&file, None, &check.fingerprint, &[id]).unwrap();
        let written = std::fs::read_to_string(dir.join(".dockerignore")).unwrap();
        assert!(written.lines().any(|l| l == "node_modules"), "{written}");
        std::fs::create_dir_all(dir.join(".venv")).unwrap();
        let again = check_file(&file, None).unwrap();
        let gaps = again.findings.iter().find(|f| f.rule == "dockerignore-gaps").unwrap().id.clone();
        apply(&file, None, &again.fingerprint, &[gaps]).unwrap();
        assert!(std::fs::read_to_string(dir.join(".dockerignore")).unwrap().ends_with(".venv\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn swaps_a_base_image_on_its_from_line() {
        let dir = temp("base");
        let file = dir.join("Dockerfile");
        std::fs::write(&file, "FROM node:22 AS build\nFROM node:22\nCOPY --from=build /a /a\n").unwrap();
        let check = check_file(&file, None).unwrap();
        assert_eq!(final_base(&parse(&check.text)).as_deref(), Some("node:22"));
        let after = apply(&file, None, &check.fingerprint, &["base:2:node:22-slim".into()]).unwrap();
        assert_eq!(after.text, "FROM node:22 AS build\nFROM node:22-slim\nCOPY --from=build /a /a\n");
        assert_eq!(after.stages[1].copies_from, vec![0]);
        let refused = preview(&file, None, &after.fingerprint, &["base:2:node:22 && rm -rf /".into()]).unwrap();
        assert_eq!(refused.applied.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    crate::live::on_every_engine!(live_readiness_reads_a_real_image);

    /// Alpine as it ships: root, no health check, a shell and apk, and nothing wasted.
    async fn live_readiness_reads_a_real_image(backend: Backend) {
        crate::live::ensure_image(&backend, crate::live::ALPINE).await;
        let data = crate::live::temp_dir("readiness");
        let cache = data.join("layers");
        let r = image_readiness(&backend, &data, Some(cache), crate::live::ALPINE, true, &CancellationToken::new()).await.unwrap();
        let status = |id: &str| r.groups.iter().flat_map(|g| &g.items).find(|i| i.id == id).map(|i| i.status);
        assert!(r.layers_read, "{r:#?}");
        assert_eq!(status("user"), Some(readiness::Status::Fail), "alpine runs as root");
        assert_eq!(status("healthcheck"), Some(readiness::Status::Warn));
        assert_eq!(status("efficiency"), Some(readiness::Status::Pass));
        assert_eq!(status("files"), Some(readiness::Status::Pass));
        let tools = r.groups.iter().flat_map(|g| &g.items).find(|i| i.id == "tools").expect("alpine has a shell and apk");
        assert!(tools.title.contains("apk"), "{}", tools.title);
        assert!(!r.ready);
        let _ = std::fs::remove_dir_all(&data);
    }
}
