//! The craft tools: Containerize a Folder for agents. `propose_container_files` drafts a
//! Dockerfile, .dockerignore and compose.yaml for a project folder and writes nothing;
//! `write_container_files` writes the draft after the user sees each file's diff. Replacing a file
//! that's already there needs `overwrite` and always asks, as deleting does.

use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Effect, Spec, Stop, ask_files, bounded, confirm, render};
use crate::{
    craft::scaffold::{self, Choices, FileState, Proposal},
    mcp::undo,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProposeArgs {
    folder: String,
    base: Option<String>,
    port: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteArgs {
    folder: String,
    base: Option<String>,
    port: Option<u16>,
    #[serde(default)]
    overwrite: bool,
}

/// The folder an agent named, checked: a full path to a folder on this PC.
fn folder(raw: &str) -> Result<std::path::PathBuf, Stop> {
    let raw = raw.trim();
    if raw.chars().any(|c| c.is_control()) {
        return Err(Stop::Invalid("That folder path has control characters.".into()));
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(Stop::Invalid("Give the project folder's full path, like C:\\src\\shop or /home/me/shop.".into()));
    }
    if !path.is_dir() {
        return Err(Stop::Invalid(format!("There's no folder at {raw}.")));
    }
    Ok(path.to_path_buf())
}

fn draft(dir: &Path, base: Option<String>, port: Option<u16>) -> Result<Proposal, Stop> {
    let proposal = scaffold::propose(dir, &Choices { base, port, project: None })?;
    if proposal.report.is_none() {
        let below: Vec<String> = proposal.subprojects.iter().map(|s| format!("{} ({})", s.folder, s.stack.label())).collect();
        return Err(Stop::Invalid(if below.is_empty() {
            format!(
                "Quayside found no project it knows in {}: no package.json, requirements.txt, pyproject.toml, go.mod, .csproj, a file-based C# app, pom.xml, build.gradle, Cargo.toml, composer.json or Gemfile.",
                dir.display()
            )
        } else {
            format!("{} isn't a project itself, but these folders in it are: {}. Pass one of them.", dir.display(), below.join(", "))
        }));
    }
    Ok(proposal)
}

fn state_word(state: FileState) -> &'static str {
    match state {
        FileState::New => "new",
        FileState::Same => "already there",
        FileState::Changed => "differs from the file there",
    }
}

pub(super) fn propose(a: ProposeArgs) -> Result<String, Stop> {
    let dir = folder(&a.folder)?;
    let p = draft(&dir, a.base, a.port)?;
    let review = p.review.as_ref();
    let findings: Vec<Value> = review
        .map(|r| r.findings.iter().map(|f| json!({ "rule": f.rule, "severity": f.severity, "line": f.line, "title": f.title })).collect())
        .unwrap_or_default();
    let files: Vec<Value> = p.files.iter().map(|f| json!({ "name": f.name, "state": state_word(f.state), "text": f.text })).collect();
    Ok(render(json!({
        "folder": p.folder,
        "found": p.report,
        "bases": p.bases.iter().map(|b| json!({ "id": b.id, "image": b.image, "detail": b.detail })).collect::<Vec<_>>(),
        "base": p.base,
        "port": p.port,
        "files": files,
        "dockerfileFindings": findings,
        "next": "write_container_files writes these. Then open_app opens the compose file, and start_app builds and starts it.",
    })))
}

pub(super) async fn write(ctx: &Ctx, spec: &Spec, a: WriteArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let dir = folder(&a.folder)?;
    let engine = ctx.host.backend()?.kind;
    let p = {
        let (dir, base, port) = (dir.clone(), a.base, a.port);
        tokio::task::spawn_blocking(move || draft(&dir, base, port)).await.map_err(|e| Stop::Invalid(e.to_string()))??
    };
    let chosen: Vec<&scaffold::ProposedFile> = p.files.iter().filter(|f| f.state == FileState::New || (a.overwrite && f.state == FileState::Changed)).collect();
    let held: Vec<String> = p.files.iter().filter(|f| f.state == FileState::Changed && !a.overwrite).map(|f| f.name.clone()).collect();
    if chosen.is_empty() {
        let differ = if held.len() == 1 { "differs" } else { "differ" };
        return Ok(if held.is_empty() {
            format!("{} already has these files as Quayside would write them. Nothing was written.", p.folder)
        } else {
            format!(
                "{} already has {}, which {differ} from the draft. Nothing was written; set overwrite to replace them after the user agrees.",
                p.folder,
                held.join(" and ")
            )
        });
    }
    let replaces = chosen.iter().any(|f| f.state == FileState::Changed);
    let lines: Vec<String> = chosen.iter().map(|f| format!("{} {}", if f.state == FileState::New { "Creates" } else { "Replaces" }, f.name)).collect();
    let mut detail = format!("{} in {}. Nothing is built or started until you allow that separately.", lines.join(", "), p.folder);
    if !held.is_empty() {
        detail.push_str(&format!(" {} stays as it is.", held.join(" and ")));
    }
    let files: Vec<confirm::PromptFile> = chosen
        .iter()
        .map(|f| confirm::PromptFile {
            path: f.path.clone(),
            created: f.state == FileState::New,
            diff: if f.state == FileState::New { crate::ai::fix::diff("", &f.text, 3) } else { f.diff.clone() },
        })
        .collect();
    // Replacing a file the user wrote asks every time, like deleting.
    let replacing = Spec { name: spec.name, title: spec.title, description: spec.description, effect: Effect::Destroy, open_world: spec.open_world };
    let asked = if replaces { &replacing } else { spec };
    let title = format!("Write container files in {}?", p.name);
    ask_files(ctx, asked, engine, &confirm::engine_scope(engine), title, detail, None, files, Vec::new(), consent).await?;
    let names: Vec<String> = chosen.iter().map(|f| f.name.clone()).collect();
    // Each file goes in Recent file changes first, so Undo Change can put back what was there.
    let data = ctx.host.data_dir();
    let mut kept = Vec::new();
    for f in &chosen {
        let before = if f.state == FileState::New { None } else { std::fs::read_to_string(&f.path).ok() };
        let new = undo::NewEdit { client: &ctx.client, engine, owner: &p.name, build: None, path: Path::new(&f.path), shown: &f.name };
        match undo::keep(&data, new, before.as_deref(), &f.text) {
            Ok(id) => kept.push(id),
            Err(e) => {
                kept.iter().for_each(|id| undo::discard(&data, id));
                return Err(Stop::Invalid(e));
            }
        }
    }
    let overwrite = a.overwrite;
    let written = match tokio::task::spawn_blocking(move || scaffold::write_proposal(&p, overwrite)).await {
        Ok(Ok(written)) => written,
        failed => {
            kept.iter().for_each(|id| undo::discard(&data, id));
            return Err(match failed {
                Ok(Err(e)) => e.into(),
                _ => Stop::Invalid("Quayside couldn't write the files.".into()),
            });
        }
    };
    Ok(bounded(format!(
        "Wrote {} in {}.{} open_app opens {} as an app; start_app then builds the image and starts it.",
        names.join(", "),
        written.folder,
        if held.is_empty() { String::new() } else { format!(" {} stayed as it was.", held.join(" and ")) },
        written.compose.as_deref().unwrap_or("the compose file"),
    )))
}
