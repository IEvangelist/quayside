//! `quayside init [path]`: drafts a Dockerfile, a `.dockerignore` and a `compose.yaml` for a
//! project folder, as Containerize a Folder does (`craft::scaffold`), and writes them after asking.
//! It runs in the command line's own process: reading a folder needs no engine, so Quayside
//! needn't be running. A file that's already there is replaced only with `--overwrite`, after its
//! diff.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    cli::{Arg, Command, Complete, Ctx, Failure, Parsed, Tone, exit},
    craft::scaffold::{self, Choices, FileState, Proposal},
};

pub const COMMAND: Command = Command {
    name: "init",
    summary: "Draft a Dockerfile, .dockerignore and compose.yaml for a project folder, and write them",
    order: 47,
    args: &[
        Arg::optional("path", "The project folder; the one you're in unless you name another").complete(Complete::Files),
        Arg::value("port", None, "<port>", "The port the app listens on, when Quayside found another one or none"),
        Arg::value("base", None, "<base>", "The base image to start from, by the id quayside init lists"),
        Arg::flag("dry-run", None, "Print the drafted files and write nothing"),
        Arg::flag("overwrite", None, "Replace files that are already there and differ, after showing how each changes"),
        Arg::flag("yes", Some('y'), "Write the files without asking"),
    ],
    run: Some(run),
    examples: &[
        ("quayside init", "Read this folder, say what Quayside found, and write the files once you agree"),
        ("quayside init ../api --port 8080", "The same for ../api, with the app on port 8080"),
        ("quayside init --dry-run", "Print the drafted files without writing them"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let folder = folder(parsed.positional("path").unwrap_or("."))?;
    let port = match parsed.value("port") {
        None => None,
        Some(text) => Some(text.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
            let shown: String = text.chars().filter(|c| !c.is_control()).take(20).collect();
            Failure::usage(format!("{shown} isn't a port. Give one from 1 to 65535."))
        })?),
    };
    let choices = Choices { base: parsed.value("base").map(str::to_string), port, project: None };
    let proposal = scaffold::propose(&folder, &choices)?;
    if proposal.report.is_none() {
        return Err(no_project(&proposal));
    }
    let (dry_run, overwrite) = (parsed.flag("dry-run"), parsed.flag("overwrite"));
    let shown = serde_json::to_value(&proposal).unwrap_or_default();
    let chosen: Vec<&scaffold::ProposedFile> =
        proposal.files.iter().filter(|f| f.state == FileState::New || (overwrite && f.state == FileState::Changed)).collect();
    if !ctx.json {
        report(ctx, &shown, overwrite);
    }
    if dry_run {
        if ctx.json {
            ctx.out.json(&json!({ "proposal": shown, "written": null }));
        } else {
            for f in &proposal.files {
                ctx.out.say(format!("# {} ({})\n{}", f.name, state_word(f.state, overwrite), f.text.trim_end()));
            }
        }
        return Ok(exit::OK);
    }
    if chosen.is_empty() {
        if ctx.json {
            ctx.out.json(&json!({ "proposal": shown, "written": null }));
        } else {
            let held = proposal.files.iter().any(|f| f.state == FileState::Changed);
            ctx.out.say(if held {
                "Nothing was written. Add --overwrite to replace the files that differ."
            } else {
                "Nothing to write: the folder has these files as drafted."
            });
        }
        return Ok(exit::OK);
    }
    if !ctx.json {
        for f in chosen.iter().filter(|f| f.state == FileState::Changed) {
            ctx.out.tell(format!("{} changes like this:", f.name));
            for line in &f.diff {
                ctx.out.tell(diff_line(line));
            }
        }
    }
    let names: Vec<&str> = chosen.iter().map(|f| f.name.as_str()).collect();
    if !parsed.flag("yes") && !ctx.confirm(&format!("Write {} in {}?", and(&names), folder.display()), "--yes")? {
        return Err(Failure::declined("Nothing was written."));
    }
    let written = scaffold::write_proposal(&proposal, overwrite)?;
    if ctx.json {
        ctx.out.json(&json!({ "proposal": shown, "written": written }));
        return Ok(exit::OK);
    }
    let line = ctx.out.lamp(Tone::Ok, &format!("Wrote {} in {}.", and(&names), written.folder));
    ctx.out.say(line);
    if let Some(compose) = written.compose.as_deref().and_then(|c| Path::new(c).file_name()).map(|n| n.to_string_lossy().into_owned()) {
        ctx.out.tell(format!("Run it with docker compose up --build --watch, or open {compose} on Quayside's Apps page."));
    }
    Ok(exit::OK)
}

/// `path` as a full path, which `propose` takes: relative to the folder the terminal is in.
fn folder(path: &str) -> Result<PathBuf, Failure> {
    let shown: String = path.chars().filter(|c| !c.is_control()).take(200).collect();
    let folder = std::path::absolute(path).map_err(|e| Failure::usage(format!("{shown} isn't a path Quayside can read: {e}")))?;
    if !folder.is_dir() {
        return Err(Failure::not_found(format!("There's no folder at {}.", folder.display())));
    }
    Ok(folder)
}

/// What to say when the folder isn't a project Quayside knows: its projects in subfolders, if any.
fn no_project(p: &Proposal) -> Failure {
    match p.subprojects.first() {
        None => Failure::not_found(format!("Quayside found no project it knows in {}.", p.folder)).with_hint(
            "It looks for package.json, requirements.txt, pyproject.toml, go.mod, a .csproj or a file-based C# app, pom.xml, build.gradle, Cargo.toml, composer.json or a Gemfile.",
        ),
        Some(first) => {
            let below: Vec<String> = p.subprojects.iter().map(|s| format!("{} ({})", s.folder, s.stack.label())).collect();
            Failure::not_found(format!("{} isn't a project itself, but these folders in it are: {}.", p.folder, below.join(", ")))
                .with_hint(format!("Name one, such as quayside init {}.", first.folder))
        }
    }
}

fn state_word(state: FileState, overwrite: bool) -> &'static str {
    match state {
        FileState::New => "new",
        FileState::Same => "already there as drafted",
        FileState::Changed if overwrite => "replaces the one there",
        FileState::Changed => "differs from the one there, which stays",
    }
}

/// What Quayside found and drafted, from the proposal as `--json` prints it.
fn report(ctx: &mut Ctx, p: &Value, overwrite: bool) {
    let r = &p["report"];
    let what = match r["framework"].as_str() {
        Some(framework) => format!("{} project using {framework}", r["label"].as_str().unwrap_or_default()),
        None => format!("{} project", r["label"].as_str().unwrap_or_default()),
    };
    ctx.out.tell(format!("Found a {what} in {}:", p["folder"].as_str().unwrap_or_default()));
    for e in r["evidence"].as_array().into_iter().flatten() {
        ctx.out.tell(format!("  {}: {}", e["file"].as_str().unwrap_or_default(), e["says"].as_str().unwrap_or_default()));
    }
    for note in r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ctx.out.tell(format!("  {note}"));
    }
    let bases = p["bases"].as_array().cloned().unwrap_or_default();
    if let Some(base) = bases.iter().find(|b| b["id"] == p["base"]) {
        let others: Vec<String> = bases
            .iter()
            .filter(|b| b["id"] != p["base"])
            .map(|b| format!("{} ({})", b["id"].as_str().unwrap_or_default(), b["label"].as_str().unwrap_or_default()))
            .collect();
        let choose = if others.is_empty() { String::new() } else { format!(" Others, with --base: {}.", others.join(", ")) };
        ctx.out.tell(format!("Starts from {}.{choose}", base["image"].as_str().unwrap_or_default()));
    }
    let findings = p["review"]["findings"].as_array().cloned().unwrap_or_default();
    if findings.is_empty() {
        ctx.out.tell("The Dockerfile passes Quayside's checks.");
    } else {
        ctx.out.tell("Quayside's checks find this in the Dockerfile:");
        for f in &findings {
            ctx.out.tell(format!("  Line {}: {} ({})", f["line"], f["title"].as_str().unwrap_or_default(), f["severity"].as_str().unwrap_or_default()));
        }
    }
    let files: Vec<(String, FileState)> = p["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| (f["name"].as_str().unwrap_or_default().to_string(), serde_json::from_value(f["state"].clone()).unwrap_or(FileState::New)))
        .collect();
    let width = files.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    for (name, state) in files {
        ctx.out.tell(format!("  {name:width$}  {}", state_word(state, overwrite)));
    }
}

/// A line of a diff as a terminal shows one: `+` added, `-` removed, `…` lines left out.
fn diff_line(line: &crate::ai::fix::DiffLine) -> String {
    use crate::ai::fix::DiffKind;
    match line.kind {
        DiffKind::Add => format!("  + {}", line.text),
        DiffKind::Remove => format!("  - {}", line.text),
        DiffKind::Context => format!("    {}", line.text),
        DiffKind::Gap => "  …".to_string(),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-init-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, text) in files {
            std::fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            std::fs::write(dir.join(name), text).unwrap();
        }
        dir
    }

    const PACKAGE: &str = r#"{ "name": "shop", "scripts": { "start": "node server.js" }, "dependencies": { "express": "^4.21.0" } }"#;

    #[test]
    fn writes_new_files_and_keeps_one_that_differs_without_overwrite() {
        let dir = project("write", &[("package.json", PACKAGE), ("server.js", "require('express')().listen(3000);\n"), ("compose.yaml", "services: {}\n")]);
        let proposal = scaffold::propose(&dir, &Choices::default()).unwrap();
        assert!(proposal.report.is_some());
        let written = scaffold::write_proposal(&proposal, false).unwrap();
        assert_eq!(written.files.len(), 2, "the Dockerfile and .dockerignore, not the compose file that's there");
        assert_eq!(std::fs::read_to_string(dir.join("compose.yaml")).unwrap(), "services: {}\n");
        assert_eq!(state_word(FileState::Changed, false), "differs from the one there, which stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_a_project_names_the_projects_inside_it() {
        let dir = project("parent", &[("api/package.json", PACKAGE), ("api/server.js", "require('express')().listen(3000);\n"), ("docs/readme.txt", "hi\n")]);
        let proposal = scaffold::propose(&dir, &Choices::default()).unwrap();
        let failure = no_project(&proposal);
        assert_eq!(failure.exit_code(), exit::NOT_FOUND);
        assert!(failure.message.contains("api (Node.js)"), "{}", failure.message);
        assert_eq!(failure.hint.as_deref(), Some("Name one, such as quayside init api."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_read_as_people_say_them() {
        assert_eq!(and(&["Dockerfile"]), "Dockerfile");
        assert_eq!(and(&["Dockerfile", ".dockerignore", "compose.yaml"]), "Dockerfile, .dockerignore and compose.yaml");
    }
}
