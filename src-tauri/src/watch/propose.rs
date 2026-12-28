//! "Add Watch Rules": a starting `develop.watch` for each service built from source, worked out from
//! its build context and Dockerfile, and added to the compose file when that can be done safely.
//!
//! The rules follow what the Dockerfile copies where: dependency manifests (package.json,
//! requirements.txt, *.csproj, …) and the Dockerfile rebuild; folders and files it copies sync to
//! the same place in the container, restarting it when they're code an interpreter loads at
//! startup. Compiled code (Go, Rust, .NET, Java) rebuilds. Rebuild rules come first and sync rules
//! ignore the manifests, so no file matches two rules, in Quayside or in Docker Compose.
//!
//! Adding to the file is text, not a YAML round trip, so comments, quoting and layout stay as they
//! are: each service's `develop:` block goes after its last line, indented like its other keys. The
//! result is parsed again, and only offered when it reads back as the same app plus the new rules.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{ignore::Patterns, sync::relative};
use crate::engine::{
    compose::{self, Project, Service, WatchAction},
    error::{EngineError, EngineResult},
};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedRule {
    pub action: WatchAction,
    /// As it's written in the file: relative to the compose file's folder.
    pub path: String,
    pub target: Option<String>,
    pub ignore: Vec<String>,
    /// One sentence on why this rule, for the review.
    pub why: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceProposal {
    pub name: String,
    pub rules: Vec<ProposedRule>,
    /// The `develop:` block, indented to paste under the service.
    pub snippet: String,
    /// The line (1-based) it goes after when Quayside adds it.
    pub after_line: Option<usize>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub file: String,
    pub services: Vec<ServiceProposal>,
    /// Whether Quayside can add the rules to the file itself; when not, `blocked` says why.
    pub can_apply: bool,
    pub blocked: Option<String>,
    /// A fingerprint of the file this was made from, so adding can tell if it changed since.
    pub hash: String,
    #[serde(skip)]
    patched: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ecosystem {
    Node,
    Python,
    Ruby,
    Php,
    Go,
    Rust,
    Dotnet,
    Java,
}

impl Ecosystem {
    fn interpreted(self) -> bool {
        matches!(self, Self::Node | Self::Python | Self::Ruby | Self::Php)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Node => "Node.js",
            Self::Python => "Python",
            Self::Ruby => "Ruby",
            Self::Php => "PHP",
            Self::Go => "Go",
            Self::Rust => "Rust",
            Self::Dotnet => ".NET",
            Self::Java => "Java",
        }
    }

    /// Whether a file at the context's root is one of this ecosystem's dependency manifests.
    fn manifest(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        match self {
            Self::Node => matches!(lower.as_str(), "package.json" | "package-lock.json" | "npm-shrinkwrap.json" | "yarn.lock" | "pnpm-lock.yaml" | "bun.lockb" | "bun.lock"),
            Self::Python => {
                Self::requirements(&lower)
                    || matches!(lower.as_str(), "pyproject.toml" | "poetry.lock" | "pipfile" | "pipfile.lock" | "uv.lock" | "setup.py" | "setup.cfg")
            }
            Self::Ruby => matches!(lower.as_str(), "gemfile" | "gemfile.lock"),
            Self::Php => matches!(lower.as_str(), "composer.json" | "composer.lock"),
            Self::Go => matches!(lower.as_str(), "go.mod" | "go.sum"),
            Self::Rust => matches!(lower.as_str(), "cargo.toml" | "cargo.lock"),
            Self::Dotnet => {
                [".csproj", ".fsproj", ".vbproj", ".sln", ".slnx"].iter().any(|ext| lower.ends_with(ext))
                    || matches!(lower.as_str(), "directory.build.props" | "directory.packages.props" | "nuget.config" | "global.json")
            }
            Self::Java => matches!(lower.as_str(), "pom.xml" | "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts"),
        }
    }

    /// A pip requirements file: requirements.txt, requirements-dev.txt and the like.
    fn requirements(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("requirements") && lower.ends_with(".txt")
    }

    /// The manifest that says a folder is this ecosystem's. A Ruby, PHP, Python or compiled app
    /// often has a package.json for its front end, so Node.js comes after them; a pyproject.toml
    /// alone may only configure tools, so it counts last.
    fn detect(names: &[String]) -> Option<Self> {
        let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
        let ext = |e: &str| names.iter().any(|x| x.to_ascii_lowercase().ends_with(e));
        Some(if has("Gemfile") {
            Self::Ruby
        } else if has("composer.json") {
            Self::Php
        } else if has("go.mod") {
            Self::Go
        } else if has("Cargo.toml") {
            Self::Rust
        } else if ext(".csproj") || ext(".fsproj") || ext(".vbproj") || ext(".sln") || ext(".slnx") {
            Self::Dotnet
        } else if has("pom.xml") || has("build.gradle") || has("build.gradle.kts") {
            Self::Java
        } else if has("Pipfile") || has("uv.lock") || has("poetry.lock") || names.iter().any(|n| Self::requirements(n)) {
            Self::Python
        } else if has("package.json") {
            Self::Node
        } else if names.iter().any(|n| Self::Python.manifest(n)) {
            Self::Python
        } else if ext(".cs") {
            // A C# file that runs on its own, without a project file.
            Self::Dotnet
        } else {
            return None;
        })
    }
}

/// Folders that hold what the app serves as is, so syncing them needs no restart.
const STATIC_FOLDERS: [&str; 13] = ["public", "static", "assets", "templates", "views", "wwwroot", "www", "html", "css", "styles", "img", "images", "media"];
/// Folders of installed packages, build output or caches: never synced.
const GENERATED_FOLDERS: [&str; 15] = ["node_modules", ".venv", "venv", "__pycache__", "dist", "build", "out", "bin", "obj", "target", "coverage", ".next", ".nuxt", "vendor", ".pytest_cache"];

/// Whether a folder at the context's root is generated. `bin` is build output for compiled code,
/// but where Node.js, Ruby, Python and PHP apps keep scripts they run (`bin/www`, `bin/rails`).
fn generated(name: &str, ecosystem: Option<Ecosystem>) -> bool {
    GENERATED_FOLDERS.contains(&name) && !(name == "bin" && ecosystem.is_some_and(Ecosystem::interpreted))
}

/// What a Dockerfile's final stage copies from the build context, and where to.
#[derive(Debug, Default, PartialEq)]
struct Layout {
    copies: Vec<CopyStep>,
}

#[derive(Debug, PartialEq)]
struct CopyStep {
    sources: Vec<String>,
    /// Absolute, with WORKDIR applied.
    dest: String,
    /// Whether `dest` names a folder (a trailing slash, or several sources).
    into_folder: bool,
}

fn join_container(base: &str, path: &str) -> String {
    let joined = if path.starts_with('/') { path.to_string() } else { format!("{}/{path}", base.trim_end_matches('/')) };
    crate::engine::files::container_path(&joined).unwrap_or(joined)
}

fn layout(dockerfile: &str) -> Layout {
    let mut layout = Layout::default();
    let mut workdir = "/".to_string();
    let mut logical = String::new();
    for raw in dockerfile.lines() {
        let line = raw.trim();
        if logical.is_empty() && (line.is_empty() || line.starts_with('#')) {
            continue;
        }
        if let Some(rest) = line.strip_suffix('\\') {
            logical.push_str(rest);
            logical.push(' ');
            continue;
        }
        logical.push_str(line);
        let statement = std::mem::take(&mut logical);
        let Some((keyword, rest)) = statement.split_once(char::is_whitespace) else { continue };
        match keyword.to_ascii_uppercase().as_str() {
            "FROM" => {
                layout.copies.clear();
                workdir = "/".into();
            }
            "WORKDIR" => workdir = join_container(&workdir, rest.trim().trim_matches('"')),
            "COPY" | "ADD" => {
                let rest = rest.trim();
                let words: Vec<String> = if rest.starts_with('[') {
                    serde_json::from_str(rest).unwrap_or_default()
                } else {
                    rest.split_whitespace().map(str::to_string).collect()
                };
                let mut args: Vec<String> = Vec::new();
                let mut from_stage = false;
                for w in words {
                    if args.is_empty() && w.starts_with("--") {
                        from_stage |= w.starts_with("--from");
                    } else {
                        args.push(w);
                    }
                }
                if from_stage || args.len() < 2 {
                    continue;
                }
                let raw_dest = args.pop().unwrap_or_default();
                let into_folder = raw_dest.ends_with('/') || args.len() > 1 || raw_dest == ".";
                layout.copies.push(CopyStep { sources: args, dest: join_container(&workdir, &raw_dest), into_folder });
            }
            _ => {}
        }
    }
    layout
}

/// Where each entry at the build context's root lands in the container, by name. `.` (the whole
/// context) maps every entry under its destination.
fn destinations(layout: &Layout, context: &Path) -> (Option<String>, HashMap<String, String>) {
    let mut whole = None;
    let mut map = HashMap::new();
    for step in &layout.copies {
        for source in &step.sources {
            let s = source.trim_start_matches("./").trim_end_matches('/');
            if s.is_empty() || s == "." {
                whole = Some(step.dest.clone());
                continue;
            }
            // Globs and nested paths are left to rebuild rules.
            if s.contains(['*', '?', '[', '/', '\\']) || s.starts_with("..") {
                continue;
            }
            let target = if context.join(s).is_dir() || !step.into_folder { step.dest.clone() } else { join_container(&step.dest, s) };
            map.insert(s.to_string(), target);
        }
    }
    (whole, map)
}

fn is_code(name: &str) -> bool {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(ext.as_str(), "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx" | "py" | "rb" | "php" | "erb")
}

/// A path as the compose file would write it: relative to its folder, with forward slashes.
fn written(project_dir: &Path, path: &Path) -> String {
    match relative(project_dir, path) {
        Some(rel) if rel.is_empty() => ".".into(),
        Some(rel) => format!("./{rel}"),
        None => path.to_string_lossy().into_owned(),
    }
}

/// The rules for one service built from source.
fn rules_for(project: &Project, service: &Service) -> Vec<ProposedRule> {
    let Some(build) = &service.build else { return Vec::new() };
    let dir = Path::new(&project.dir);
    let context = PathBuf::from(&build.context);
    let dockerignore = std::fs::read_to_string(context.join(".dockerignore")).map(|t| Patterns::parse(&t)).unwrap_or_default();
    let dockerfile = match &build.dockerfile {
        Some(f) if Path::new(f).is_absolute() => PathBuf::from(f),
        Some(f) => context.join(f),
        None => ["Dockerfile", "Containerfile", "dockerfile"].iter().map(|n| context.join(n)).find(|p| p.is_file()).unwrap_or_else(|| context.join("Dockerfile")),
    };
    let text = std::fs::read_to_string(&dockerfile).ok();
    rules_with(dir, &context, &dockerignore, &dockerfile, text.as_deref())
}

/// The rules for a service built from `context` with a Dockerfile and `.dockerignore` that may not
/// be written yet, as Containerize a Folder previews them. `dockerfile` is the Dockerfile's name in
/// the context; the compose file sits in `compose_dir`.
pub fn rules_for_draft(compose_dir: &Path, context: &Path, dockerfile: &str, dockerfile_text: &str, dockerignore_text: &str) -> Vec<ProposedRule> {
    rules_with(compose_dir, context, &Patterns::parse(dockerignore_text), &context.join(dockerfile), Some(dockerfile_text))
}

/// The `develop:` block for rules, each line starting at `indent` and nested by `step`.
pub fn develop_block(rules: &[ProposedRule], indent: &str, step: &str) -> Vec<String> {
    snippet(rules, indent, step)
}

fn rules_with(dir: &Path, context: &Path, dockerignore: &Patterns, dockerfile: &Path, dockerfile_text: Option<&str>) -> Vec<ProposedRule> {
    let context = context.to_path_buf();
    let mut entries: Vec<(String, bool)> = std::fs::read_dir(&context)
        .map(|rd| rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect())
        .unwrap_or_default();
    entries.retain(|(name, _)| !super::ignore::always_skipped(name) && !dockerignore.excludes(name) && name != ".dockerignore");
    entries.sort();
    let names: Vec<String> = entries.iter().map(|(n, _)| n.clone()).collect();
    let ecosystem = Ecosystem::detect(&names);

    let dockerfile_name = dockerfile.strip_prefix(&context).ok().map(|p| p.to_string_lossy().replace('\\', "/"));
    let layout = dockerfile_text.map(layout).unwrap_or_default();
    let (whole, destinations) = destinations(&layout, &context);

    let rebuild = |path: &Path, why: String| ProposedRule { action: WatchAction::Rebuild, path: written(dir, path), target: None, ignore: Vec::new(), why };
    let rebuild_all = |why: String| {
        let ignore = entries.iter().filter(|(n, d)| *d && generated(n, ecosystem)).map(|(n, _)| format!("{n}/")).collect();
        vec![ProposedRule { ignore, ..rebuild(&context, why) }]
    };

    let mut rules = Vec::new();
    match ecosystem {
        Some(eco) if !eco.interpreted() => {
            return rebuild_all(format!("{} code is compiled into the image, so any change to it rebuilds the image.", eco.label()));
        }
        _ => {}
    }
    if whole.is_none() && destinations.is_empty() {
        return rebuild_all("Quayside couldn't tell from the Dockerfile where files land in the container, so any change rebuilds the image.".into());
    }

    let manifests: Vec<&String> = names.iter().filter(|n| ecosystem.is_some_and(|e| e.manifest(n))).collect();
    for m in &manifests {
        rules.push(rebuild(&context.join(m), format!("{m} lists the app's dependencies, so a change reinstalls them in a new image.")));
    }
    // A Dockerfile the build context leaves out (it often does) can't trigger anything.
    if let Some(name) = dockerfile_name.as_ref().filter(|n| !dockerignore.excludes(n)) {
        rules.push(rebuild(dockerfile, format!("{name} defines the image, so a change rebuilds it.")));
    }
    let restart_note = " Use sync instead if the app reloads changes by itself (nodemon, --reload and the like).";
    let interpreted = ecosystem.is_some_and(Ecosystem::interpreted);

    if let Some(dest) = whole {
        let mut ignore: Vec<String> = manifests.iter().map(|m| m.to_string()).collect();
        ignore.extend(dockerfile_name.clone());
        ignore.extend(entries.iter().filter(|(n, d)| *d && generated(n, ecosystem)).map(|(n, _)| format!("{n}/")));
        let folder = context.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into());
        rules.push(ProposedRule {
            action: if interpreted { WatchAction::SyncRestart } else { WatchAction::Sync },
            path: written(dir, &context),
            target: Some(dest.clone()),
            ignore,
            why: if interpreted {
                format!("{folder} is copied to {dest}, so changes are copied straight in and the container restarts to load them.{restart_note}")
            } else {
                format!("{folder} is copied to {dest}, so changes are copied straight in.")
            },
        });
        return rules;
    }

    for (name, is_dir) in &entries {
        let Some(target) = destinations.get(name) else { continue };
        let is_manifest = ecosystem.is_some_and(|e| e.manifest(name));
        if is_manifest || Some(name) == dockerfile_name.as_ref() || generated(name, ecosystem) {
            continue;
        }
        let static_files = if *is_dir { STATIC_FOLDERS.contains(&name.to_ascii_lowercase().as_str()) } else { !is_code(name) };
        let restart = interpreted && !static_files;
        rules.push(ProposedRule {
            action: if restart { WatchAction::SyncRestart } else { WatchAction::Sync },
            path: written(dir, &context.join(name)),
            target: Some(target.clone()),
            ignore: Vec::new(),
            why: if restart {
                format!("{name} is code the app loads at startup, so changes are copied in and the container restarts.{restart_note}")
            } else {
                format!("{name} is copied to {target}, so changes are copied straight in.")
            },
        });
    }
    rules
}

/// A value as YAML, quoted only when it has to be.
fn scalar(value: &str) -> String {
    let plain = !value.is_empty()
        && !value.starts_with(|c: char| "!&*-?:,[]{}#|>@`%'\" ".contains(c))
        && !value.ends_with([' ', ':'])
        && !value.contains(": ")
        && !value.contains(" #")
        && !matches!(value.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "~")
        && value.parse::<f64>().is_err();
    if plain { value.to_string() } else { format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")) }
}

/// The `develop:` block, each line starting at `indent`, nested by `step`.
fn snippet(rules: &[ProposedRule], indent: &str, step: &str) -> Vec<String> {
    let item = format!("{indent}{step}{step}");
    let mut lines = vec![format!("{indent}develop:"), format!("{indent}{step}watch:")];
    for r in rules {
        lines.push(format!("{item}- action: {}", r.action.as_str()));
        lines.push(format!("{item}  path: {}", scalar(&r.path)));
        if let Some(t) = &r.target {
            lines.push(format!("{item}  target: {}", scalar(t)));
        }
        if !r.ignore.is_empty() {
            lines.push(format!("{item}  ignore:"));
            lines.extend(r.ignore.iter().map(|i| format!("{item}    - {}", scalar(i))));
        }
    }
    lines
}

/// Where a service's block ends in the file, and how its keys are indented.
#[derive(Debug, PartialEq)]
struct Spot {
    /// Index of the service's last line.
    last: usize,
    indent: usize,
    step: usize,
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_content(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.starts_with('#')
}

/// Finds each service's block in the file's text. Errors say, in a sentence, why the rules can't be
/// added in place.
fn locate(lines: &[&str], services: &[&str]) -> Result<Vec<Spot>, String> {
    if lines.iter().any(|l| l.starts_with('\t')) {
        return Err("The file is indented with tabs, so Quayside won't edit it.".into());
    }
    let key_of = |line: &str| -> Option<(String, String)> {
        let (key, rest) = line.trim().split_once(':')?;
        Some((key.trim().trim_matches(['"', '\'']).to_string(), rest.trim().to_string()))
    };
    let start = lines
        .iter()
        .position(|l| indent_of(l) == 0 && key_of(l).is_some_and(|(k, rest)| k == "services" && (rest.is_empty() || rest.starts_with('#'))))
        .ok_or("Quayside couldn't find a services: section written as a block, so it won't edit the file.")?;
    let end = lines.iter().enumerate().skip(start + 1).find(|(_, l)| is_content(l) && indent_of(l) == 0).map_or(lines.len(), |(i, _)| i);
    let service_indent = lines[start + 1..end].iter().find(|l| is_content(l)).map(|l| indent_of(l)).ok_or("The services: section is empty.")?;
    let mut spots = Vec::new();
    for name in services {
        let at = (start + 1..end)
            .find(|&i| indent_of(lines[i]) == service_indent && key_of(lines[i]).is_some_and(|(k, _)| k == *name))
            .ok_or_else(|| format!("Quayside couldn't find where {name} starts in the file."))?;
        let rest = key_of(lines[at]).map(|(_, r)| r).unwrap_or_default();
        let anchor_only = rest.starts_with('&') && rest.split_whitespace().nth(1).is_none_or(|w| w.starts_with('#'));
        if !(rest.is_empty() || rest.starts_with('#') || anchor_only) {
            return Err(format!("{name} is written on one line, so Quayside can't add to it safely."));
        }
        let body_end = (at + 1..end).find(|&i| is_content(lines[i]) && indent_of(lines[i]) <= service_indent).unwrap_or(end);
        let body: Vec<usize> = (at + 1..body_end).filter(|&i| !lines[i].trim().is_empty()).filter(|&i| indent_of(lines[i]) > service_indent).collect();
        let indent = body.iter().find(|&&i| is_content(lines[i])).map(|&i| indent_of(lines[i])).unwrap_or(service_indent + 2);
        if body.iter().any(|&i| indent_of(lines[i]) == indent && key_of(lines[i]).is_some_and(|(k, _)| k == "develop")) {
            return Err(format!("{name} already has a develop: section, so add the rules to it by hand."));
        }
        let last = body.last().copied().unwrap_or(at);
        spots.push(Spot { last, indent, step: (indent - service_indent).max(1) });
    }
    Ok(spots)
}

fn fingerprint(text: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(text.as_bytes()))
}

/// Whether two readings of the file describe the same app, apart from watch rules.
fn same_app(a: &Project, b: &Project) -> bool {
    let strip = |p: &Project| -> Vec<Service> {
        p.services
            .iter()
            .cloned()
            .map(|mut s| {
                s.extras.watch.clear();
                s.extras.watch_issues.clear();
                s
            })
            .collect()
    };
    a.name == b.name && a.networks == b.networks && a.volumes == b.volumes && a.skipped == b.skipped && strip(a) == strip(b)
}

/// Suggests watch rules for every service built from source that has none yet.
pub fn propose(file: &Path) -> EngineResult<Proposal> {
    let file = compose::find_file(file)?;
    let source = std::fs::read_to_string(&file).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", file.display())))?;
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let vars = compose::variables(&dir);
    let (project, _) = compose::parse_lenient(&source, &file, &dir, &vars)?;
    Ok(propose_for(&project, &source, |text| compose::parse_lenient(text, &file, &dir, &vars).ok().map(|(p, _)| p)))
}

fn propose_for(project: &Project, source: &str, reparse: impl Fn(&str) -> Option<Project>) -> Proposal {
    let mut services: Vec<(String, Vec<ProposedRule>)> = project
        .services
        .iter()
        .filter(|s| s.build.is_some() && s.extras.watch.is_empty())
        .map(|s| (s.name.clone(), rules_for(project, s)))
        .filter(|(_, rules)| !rules.is_empty())
        .collect();
    services.sort_by_key(|(name, _)| project.services.iter().position(|s| &s.name == name));
    let newline = if source.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = source.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let names: Vec<&str> = services.iter().map(|(n, _)| n.as_str()).collect();
    let spots = if services.is_empty() { Err("Nothing to add.".to_string()) } else { locate(&lines, &names) };

    let mut proposals: Vec<ServiceProposal> = services
        .iter()
        .enumerate()
        .map(|(i, (name, rules))| {
            let (indent, step, after) = match &spots {
                Ok(spots) => (spots[i].indent, spots[i].step, Some(spots[i].last + 1)),
                Err(_) => (4, 2, None),
            };
            let text = snippet(rules, &" ".repeat(indent), &" ".repeat(step)).join(newline);
            ServiceProposal { name: name.clone(), rules: rules.clone(), snippet: text, after_line: after }
        })
        .collect();

    let mut blocked = spots.as_ref().err().cloned();
    let mut patched = None;
    if let Ok(spots) = &spots {
        let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        let mut order: Vec<usize> = (0..spots.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(spots[i].last));
        for i in order {
            let s = &spots[i];
            let block = snippet(&services[i].1, &" ".repeat(s.indent), &" ".repeat(s.step));
            out.splice(s.last + 1..s.last + 1, block);
        }
        let text = out.join(newline);
        let added: usize = services.iter().map(|(_, r)| r.len()).sum();
        match reparse(&text) {
            Some(after) if same_app(project, &after) && after.services.iter().map(|s| s.extras.watch.len()).sum::<usize>() == added => patched = Some(text),
            _ => blocked = Some("Quayside couldn't add the rules without changing something else in the file.".into()),
        }
    }
    if patched.is_none() {
        for p in &mut proposals {
            p.after_line = None;
        }
    }
    Proposal { file: project.file.clone(), services: proposals, can_apply: patched.is_some(), blocked: blocked.filter(|_| patched.is_none()), hash: fingerprint(source), patched }
}

/// Adds the proposed rules to the compose file, if it's still the file they were proposed for.
pub fn apply(file: &Path, hash: &str) -> EngineResult<()> {
    let proposal = propose(file)?;
    if proposal.hash != hash {
        return Err(EngineError::InvalidInput("The compose file changed since Quayside suggested these rules. Look them over again.".into()));
    }
    let text = proposal.patched.ok_or_else(|| EngineError::InvalidInput(proposal.blocked.unwrap_or_else(|| "There's nothing to add.".into())))?;
    crate::persist::write_atomic(Path::new(&proposal.file), text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save the compose file: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quayside-propose-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn reads_where_the_dockerfile_copies_things() {
        let l = layout("FROM node:22 AS deps\nCOPY package.json /tmp/\nFROM node:22-alpine\nWORKDIR /app\nCOPY package*.json ./\nCOPY --from=deps /x /y\nCOPY server.js \\\n  ./\nADD [\"public\", \"public/\"]\nWORKDIR src\nCOPY lib lib\n");
        assert_eq!(
            l.copies,
            [
                CopyStep { sources: vec!["package*.json".into()], dest: "/app".into(), into_folder: true },
                CopyStep { sources: vec!["server.js".into()], dest: "/app".into(), into_folder: true },
                CopyStep { sources: vec!["public".into()], dest: "/app/public".into(), into_folder: true },
                CopyStep { sources: vec!["lib".into()], dest: "/app/src/lib".into(), into_folder: false },
            ]
        );
    }

    #[test]
    fn proposes_rules_for_a_node_service_and_adds_them_in_place() {
        let root = temp("node");
        write(&root.join("web/Dockerfile"), "FROM node:22-alpine\nWORKDIR /app\nCOPY package.json ./\nCOPY server.js ./\nCOPY public ./public\nCMD [\"node\", \"server.js\"]\n");
        write(&root.join("web/package.json"), "{}");
        write(&root.join("web/server.js"), "");
        write(&root.join("web/public/index.html"), "");
        write(&root.join("web/node_modules/x/index.js"), "");
        write(&root.join("web/.dockerignore"), "node_modules\n");
        let compose = "# shop\r\nname: shop\r\nservices:\r\n  web:   # the site\r\n    build: ./web\r\n    ports:\r\n      - \"8080:80\"\r\n    # trailing comment\r\n\r\n  db:\r\n    image: postgres\r\nvolumes: {}\r\n";
        write(&root.join("compose.yaml"), compose);

        let proposal = propose(&root.join("compose.yaml")).unwrap();
        assert!(proposal.can_apply, "{:?}", proposal.blocked);
        let web = &proposal.services[0];
        assert_eq!(web.name, "web");
        let summary: Vec<(&str, &str, Option<&str>)> = web.rules.iter().map(|r| (r.action.as_str(), r.path.as_str(), r.target.as_deref())).collect();
        assert_eq!(
            summary,
            [
                ("rebuild", "./web/package.json", None),
                ("rebuild", "./web/Dockerfile", None),
                ("sync", "./web/public", Some("/app/public")),
                ("sync+restart", "./web/server.js", Some("/app/server.js")),
            ]
        );
        assert_eq!(web.after_line, Some(8), "after the service's last line, comments included");
        assert!(web.snippet.starts_with("    develop:\r\n      watch:\r\n        - action: rebuild\r\n          path: ./web/package.json"));

        apply(&root.join("compose.yaml"), &proposal.hash).unwrap();
        let text = std::fs::read_to_string(root.join("compose.yaml")).unwrap();
        assert!(text.starts_with("# shop\r\nname: shop\r\nservices:\r\n  web:   # the site\r\n"), "comments and line endings stay");
        assert!(!text.replace("\r\n", "").contains('\n'), "every line keeps CRLF");
        let project = compose::load(&root.join("compose.yaml")).unwrap();
        assert_eq!(project.service("web").unwrap().extras.watch.len(), 4);
        assert!(propose(&root.join("compose.yaml")).unwrap().services.is_empty(), "nothing left to suggest");
        assert!(apply(&root.join("compose.yaml"), &proposal.hash).is_err(), "a stale proposal isn't applied");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compiled_code_rebuilds_and_flow_style_is_copy_only() {
        let root = temp("go");
        write(&root.join("api/Dockerfile"), "FROM golang:1.23\nWORKDIR /src\nCOPY . .\nRUN go build -o /app\n");
        write(&root.join("api/go.mod"), "module x");
        write(&root.join("api/main.go"), "package main");
        write(&root.join("compose.yaml"), "services:\n  api: { build: ./api }\n");
        let proposal = propose(&root.join("compose.yaml")).unwrap();
        let api = &proposal.services[0];
        assert_eq!(api.rules.len(), 1);
        assert_eq!((api.rules[0].action, api.rules[0].path.as_str()), (WatchAction::Rebuild, "./api"));
        assert!(!proposal.can_apply);
        assert!(proposal.blocked.as_deref().unwrap().contains("one line"));
        assert_eq!(api.after_line, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_whole_context_copy_becomes_one_sync_rule_that_skips_the_manifests() {
        let root = temp("python");
        write(&root.join("Dockerfile"), "FROM python:3.12-slim\nWORKDIR /srv\nCOPY requirements.txt .\nRUN pip install -r requirements.txt\nCOPY . .\n");
        write(&root.join("requirements.txt"), "flask");
        write(&root.join("app.py"), "");
        write(&root.join("compose.yaml"), "services:\n  app:\n    build: .\n");
        let proposal = propose(&root.join("compose.yaml")).unwrap();
        let rules = &proposal.services[0].rules;
        assert_eq!(rules.last().unwrap().action, WatchAction::SyncRestart);
        assert_eq!(rules.last().unwrap().path, ".");
        assert_eq!(rules.last().unwrap().target.as_deref(), Some("/srv"));
        assert_eq!(rules.last().unwrap().ignore, ["requirements.txt", "Dockerfile"]);
        assert!(proposal.can_apply);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn values_are_quoted_only_when_yaml_needs_it() {
        assert_eq!(scalar("./web/src"), "./web/src");
        assert_eq!(scalar("*.pyc"), "\"*.pyc\"");
        assert_eq!(scalar("node_modules/"), "node_modules/");
        assert_eq!(scalar("yes"), "\"yes\"");
        assert_eq!(scalar("C:\\src"), "C:\\src");
        assert_eq!(scalar("a: b"), "\"a: b\"");
    }

    #[test]
    fn a_bin_folder_is_code_for_interpreted_apps_and_output_for_compiled_ones() {
        let root = temp("bin");
        write(&root.join("package.json"), "{}");
        write(&root.join("bin/www"), "#!/usr/bin/env node\n");
        write(&root.join("node_modules/x/index.js"), "");
        let node = rules_for_draft(&root, &root, "Dockerfile", "FROM node:24-slim\nWORKDIR /app\nCOPY . .\nCMD [\"node\", \"bin/www\"]\n", "Dockerfile\n");
        let sync = node.iter().find(|r| r.action == WatchAction::SyncRestart).unwrap();
        assert_eq!(sync.ignore, ["package.json", "Dockerfile", "node_modules/"], "bin/www syncs like any script");
        std::fs::remove_file(root.join("package.json")).unwrap();
        write(&root.join("go.mod"), "module x\n");
        let go = rules_for_draft(&root, &root, "Dockerfile", "FROM golang:1.24\nCOPY . .\n", "");
        assert_eq!(go[0].ignore, ["bin/", "node_modules/"], "Go puts its binaries there");
        let _ = std::fs::remove_dir_all(&root);
    }
}
