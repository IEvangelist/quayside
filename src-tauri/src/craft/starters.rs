//! Starters for a new Dockerfile, and creating it (docs/specs/dockerfile-editor.md, "New
//! Dockerfile"). With a folder chosen, the first starter is the one Containerize a Folder drafts for
//! the project Quayside finds there. Every folder also gets one per language Containerize knows,
//! drafted by the same generator for a typical project in that language, so versions and bases stay
//! in `scaffold::generate`; a static site, a multi-stage skeleton and an empty file come from the
//! files in `starters/`. Each starter is checked against the folder as it would be with the
//! starter's `.dockerignore` in it, and comes with that `.dockerignore` while the folder has none.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{
    Check, StageView, check_file,
    context::{self, ContextFacts},
    dockerfile_name,
    scaffold::{
        self, Report, Review,
        detect::{
            self, App, DotnetApp, Fact, GoApp, JavaApp, JavaBuild, NodeApp, NodeKind, NodePm, PhpApp, Project, PyApp, PyKind, PyTool, RubyApp, RubyKind,
            RustApp, Stack, Subproject,
        },
        generate, walk,
    },
};
use crate::engine::error::{EngineError, EngineResult};

/// The largest Dockerfile Quayside creates: as much as it reads.
const MAX_TEXT: usize = 1 << 20;
const MAX_IGNORE: usize = 256 << 10;
/// The longest name a new Dockerfile can have.
const MAX_NAME: usize = 128;
/// How many entries of a folder are looked at for Dockerfiles already in it.
const MAX_ENTRIES: usize = 10_000;

const STATIC_SITE: &str = include_str!("starters/static-site.tmpl");
const MULTI_STAGE: &str = include_str!("starters/multi-stage.tmpl");
const DOCKERIGNORE: &str = include_str!("starters/dockerignore.tmpl");

/// Every language Containerize knows, in the order the dialog lists them.
const LANGUAGES: [Stack; 8] = [Stack::Node, Stack::Python, Stack::Go, Stack::Dotnet, Stack::Java, Stack::Rust, Stack::Php, Stack::Ruby];

/// Endings a system opens by running something, which a `Dockerfile.<name>` mustn't take.
/// `src/lib/dockerfileStarters.ts` holds the same list.
const RUNNABLE: [&str; 44] = [
    "app", "bash", "bat", "cmd", "com", "command", "cpl", "csh", "desktop", "exe", "fish", "hta", "inf", "jar", "js", "jse", "ksh", "lnk", "msc", "msi", "msp",
    "pif", "pl", "plist", "ps1", "psd1", "psm1", "py", "pyw", "rb", "reg", "scf", "scr", "service", "sh", "url", "vb", "vbe", "vbs", "ws", "wsc", "wsf", "wsh",
    "zsh",
];

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StarterKind {
    /// Drafted for the project Quayside found in the folder.
    Detected,
    /// Drafted for a typical project in one language, or a static site.
    Language,
    /// The multi-stage skeleton.
    Skeleton,
    Empty,
}

/// A starter for a new Dockerfile, with Quayside's check of it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Starter {
    /// `detected`, a language's stack (`node`, `python` …), `static`, `multistage` or `empty`.
    pub id: String,
    pub kind: StarterKind,
    /// The stack it's drafted for, for detected and language starters.
    pub stack: Option<Stack>,
    pub text: String,
    /// The `.dockerignore` it comes with; `None` when the folder has one, which stays as it is.
    pub dockerignore: Option<String>,
    /// The image the final stage starts from.
    pub image: Option<String>,
    /// What installs and what runs, in a few words each: `npm`, `node server.js`.
    pub tool: Option<String>,
    pub entry: Option<String>,
    pub port: Option<u16>,
    /// Quayside's checks of the text against the folder; `None` for the empty file.
    pub review: Option<Review>,
}

/// The starters for a folder, or for none.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Starters {
    pub folder: Option<String>,
    /// What Quayside found in the folder, as Containerize a Folder reports it.
    pub report: Option<Report>,
    /// The app the detected starter is for, by its path, when the folder holds several.
    pub project: Option<String>,
    /// Projects in subfolders, when the folder itself isn't one.
    pub subprojects: Vec<Subproject>,
    /// Dockerfiles in the folder already, by name.
    pub existing: Vec<String>,
    /// Whether the folder has a `.dockerignore`, which a new Dockerfile leaves as it is.
    pub ignore_exists: bool,
    /// The detected project's first, then each language's, a static site, the multi-stage skeleton and the empty file.
    pub starters: Vec<Starter>,
}

/// What creating a Dockerfile did.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Created {
    /// The Dockerfile is in the folder, checked, with the `.dockerignore` when it was written too.
    Created { check: Box<Check>, wrote_ignore: bool },
    /// The folder has something by that name already, so nothing was written.
    Exists { path: String },
}

/// A starter before it's checked against a folder.
struct Draft {
    id: String,
    kind: StarterKind,
    stack: Option<Stack>,
    text: String,
    /// Its `.dockerignore`, before the lines a folder needs besides.
    ignore: String,
    tool: Option<String>,
    entry: Option<String>,
    port: Option<u16>,
}

/// The folder a new Dockerfile goes in, as its checks see it.
struct Folder {
    path: PathBuf,
    ctx: ContextFacts,
    ignore_exists: bool,
}

/// How Quayside names a stack in a starter's id and in `Dockerfile.<name>`.
fn stack_id(stack: Stack) -> &'static str {
    match stack {
        Stack::Node => "node",
        Stack::Python => "python",
        Stack::Go => "go",
        Stack::Dotnet => "dotnet",
        Stack::Java => "java",
        Stack::Rust => "rust",
        Stack::Php => "php",
        Stack::Ruby => "ruby",
    }
}

/// A file in `starters/` with Containerize's versions in it, its lines ended as Quayside writes them.
fn template(text: &str) -> String {
    text.replace("\r\n", "\n").replace("{{NGINX}}", generate::NGINX).replace("{{ALPINE}}", generate::ALPINE)
}

/// A typical project in a language, as Containerize finds one in a folder that asks for no version
/// of its own: what the language's starter is drafted from. Its versions are the ones detection
/// picks, which a test holds them to.
fn typical(stack: Stack) -> Project {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    let (app, version, tool, entry, port): (App, &str, &str, &str, u16) = match stack {
        Stack::Node => (
            App::Node(NodeApp {
                kind: NodeKind::Server,
                pm: NodePm::Npm { lock: true },
                lockfile: Some("package-lock.json".into()),
                build: false,
                run: words(&["node", "server.js"]),
                via_script: false,
                public: false,
                runtime_deps: true,
            }),
            "26",
            "npm",
            "node server.js",
            3000,
        ),
        Stack::Python => (
            App::Python(PyApp { kind: PyKind::Script, tool: PyTool::Pip { file: "requirements.txt".into() }, run: words(&["python", "main.py"]) }),
            "3.13",
            "pip",
            "python main.py",
            8000,
        ),
        Stack::Go => (App::Go(GoApp { package: ".".into(), sum: true }), "1.27", "Go modules", "go build .", 8080),
        Stack::Dotnet => (
            App::Dotnet(DotnetApp {
                project: "App.csproj".into(),
                assembly: "App".into(),
                web: true,
                file_based: false,
                restore_inputs: vec!["App.csproj".into()],
            }),
            "10.0",
            "dotnet",
            "dotnet App.dll",
            8080,
        ),
        Stack::Java => {
            (App::Java(JavaApp { build: JavaBuild::Maven, spring: false, inputs: vec!["pom.xml".into()] }), "21", "Maven", "java -jar app.jar", 8080)
        }
        Stack::Rust => (App::Rust(RustApp { binary: "app".into(), locked: true, toolchain: None }), "1", "Cargo", "/usr/local/bin/app", 8080),
        Stack::Php => (App::Php(PhpApp { docroot: None, composer: true, lock: true }), "8.4", "Composer", "Apache", 8080),
        Stack::Ruby => (
            App::Ruby(RubyApp {
                kind: RubyKind::Rack,
                lock: true,
                assets: false,
                runtime_packages: Vec::new(),
                build_packages: vec!["build-essential", "git", "pkg-config"],
                run: words(&["bundle", "exec", "rackup", "--host", "0.0.0.0", "--port", "9292"]),
            }),
            "3.4",
            "Bundler",
            "bundle exec rackup",
            9292,
        ),
    };
    let fact = |v: &str| Fact { value: v.to_string(), from: None };
    Project {
        stack,
        framework: None,
        app,
        version: fact(version),
        tool: fact(tool),
        entry: Some(fact(entry)),
        port: Some(fact(&port.to_string())),
        evidence: Vec::new(),
        notes: Vec::new(),
        apps: Vec::new(),
    }
}

/// The starter Containerize drafts for a project, on its recommended base.
fn drafted(id: &str, kind: StarterKind, project: &Project) -> Option<Draft> {
    let bases = generate::bases(project);
    let base = bases.first()?;
    let port = project.port();
    Some(Draft {
        id: id.to_string(),
        kind,
        stack: Some(project.stack),
        text: generate::dockerfile(project, base, port),
        ignore: generate::dockerignore(project, &[], None),
        tool: Some(project.tool.value.clone()),
        entry: project.entry.as_ref().map(|e| e.value.clone()),
        port,
    })
}

fn from_files(id: &str, kind: StarterKind, text: &str, entry: Option<&str>, port: Option<u16>) -> Draft {
    Draft { id: id.to_string(), kind, stack: None, text: template(text), ignore: template(DOCKERIGNORE), tool: None, entry: entry.map(str::to_string), port }
}

/// The draft with its `.dockerignore` covering what the folder holds, checked against the folder.
fn finish(d: Draft, folder: Option<&Folder>) -> Starter {
    let (dockerignore, ctx) = match folder {
        None => (Some(d.ignore), ContextFacts::default()),
        Some(f) if f.ignore_exists => (None, f.ctx.clone()),
        Some(f) => {
            let at = f.path.join(".dockerignore");
            let mut ignore = d.ignore;
            let mut ctx = f.ctx.clone().with_ignore(&ignore, &at);
            // Most folders hold nothing the starter's own lines miss, so its patterns are read once.
            if ctx.found.iter().any(|x| !x.ignored) {
                let missing = scaffold::gaps(&f.ctx, &ignore, &at);
                if !missing.is_empty() {
                    ignore.push_str(&missing.join("\n"));
                    ignore.push('\n');
                    ctx = f.ctx.clone().with_ignore(&ignore, &at);
                }
            }
            (Some(ignore), ctx)
        }
    };
    let review = (!d.text.is_empty()).then(|| scaffold::review(&d.text, &ctx));
    Starter {
        image: review.as_ref().and_then(|r| final_image(&r.stages)),
        review,
        id: d.id,
        kind: d.kind,
        stack: d.stack,
        text: d.text,
        dockerignore,
        tool: d.tool,
        entry: d.entry,
        port: d.port,
    }
}

/// The image the final stage starts from, following the stages it builds on, as `final_base` does.
fn final_image(stages: &[StageView]) -> Option<String> {
    let mut at = stages.last()?;
    while let Some(earlier) = at.from_stage {
        at = stages.get(earlier)?;
    }
    at.image.clone()
}

/// Names of the Dockerfiles in a folder already, sorted, at most 50.
fn existing(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .take(MAX_ENTRIES)
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| dockerfile_name(Path::new(n)) && !n.to_ascii_lowercase().ends_with(".dockerignore"))
        .collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names.truncate(50);
    names
}

/// The starters for `folder`, or for no folder yet. Reading the folder is bounded the way
/// Containerize's is: the walk stops at its cap, and only manifests are read.
pub fn starters(folder: Option<&Path>) -> EngineResult<Starters> {
    let mut out =
        Starters { folder: None, report: None, project: None, subprojects: Vec::new(), existing: Vec::new(), ignore_exists: false, starters: Vec::new() };
    let mut drafts = Vec::new();
    let read = match folder {
        None => None,
        Some(folder) => {
            let path = scaffold::checked_folder(folder)?;
            let tree = walk::walk(&path);
            match detect::detect(&path, &tree, None) {
                Some(project) => {
                    drafts.extend(drafted("detected", StarterKind::Detected, &project));
                    out.project = match &project.app {
                        App::Dotnet(app) if !project.apps.is_empty() => Some(app.project.clone()),
                        _ => None,
                    };
                    out.report = Some(Report::of(&project));
                }
                None => out.subprojects = detect::subprojects(&path, &tree),
            }
            out.existing = existing(&path);
            out.ignore_exists = path.join(".dockerignore").symlink_metadata().is_ok();
            out.folder = Some(path.to_string_lossy().into_owned());
            Some(Folder { ctx: context::gather(&path, &path.join("Dockerfile")), ignore_exists: out.ignore_exists, path })
        }
    };
    drafts.extend(LANGUAGES.into_iter().filter_map(|stack| drafted(stack_id(stack), StarterKind::Language, &typical(stack))));
    drafts.push(from_files("static", StarterKind::Language, STATIC_SITE, Some("nginx"), Some(8080)));
    drafts.push(from_files("multistage", StarterKind::Skeleton, MULTI_STAGE, None, None));
    drafts.push(from_files("empty", StarterKind::Empty, "", None, None));
    out.starters = drafts.into_iter().map(|d| finish(d, read.as_ref())).collect();
    Ok(out)
}

fn is_device(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit())
}

/// Why `name` can't be a new Dockerfile's name, if it can't: `Dockerfile`, `Containerfile`,
/// `Dockerfile.<name>` or `<name>.Dockerfile`, in letters, numbers, dots, dashes and underscores,
/// never a Windows device's name and never an ending a system runs.
fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Name the Dockerfile.".into());
    }
    if name.len() > MAX_NAME || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Some("Quayside names files with letters, numbers, dots, dashes and underscores only.".into());
    }
    let lower = name.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();
    let named = |p: &str| p == "dockerfile" || p == "containerfile";
    let ending = parts[parts.len() - 1];
    if parts.contains(&"") || (!named(parts[0]) && !named(ending)) || ending == "dockerignore" {
        return Some(format!(
            "{name} isn't a Dockerfile's name. Use Dockerfile or Containerfile, or add to that name, as in Dockerfile.dev or api.Dockerfile."
        ));
    }
    if is_device(parts[0]) {
        return Some(format!("Windows keeps {} for a device, so Quayside won't name a file {name}.", parts[0].to_ascii_uppercase()));
    }
    if !named(ending) && RUNNABLE.contains(&ending) {
        return Some(format!("A file ending in .{ending} can run as a program, so Quayside won't create {name}."));
    }
    None
}

/// Creates `name` in `folder` with `text`, and `dockerignore` as the folder's `.dockerignore` when
/// it's given and the folder has none. Nothing that's there already is replaced. When the
/// `.dockerignore` can't be written, the Dockerfile is taken back out, so it's both or neither.
pub fn create(folder: &Path, name: &str, text: &str, dockerignore: Option<&str>) -> EngineResult<Created> {
    let folder = scaffold::checked_folder(folder)?;
    if let Some(problem) = name_problem(name) {
        return Err(EngineError::InvalidInput(problem));
    }
    if text.len() > MAX_TEXT || text.contains('\0') {
        return Err(EngineError::InvalidInput("The Dockerfile is larger than 1 MiB, or isn't text.".into()));
    }
    if dockerignore.is_some_and(|i| i.len() > MAX_IGNORE || i.contains('\0')) {
        return Err(EngineError::InvalidInput("The .dockerignore is larger than 256 KiB, or isn't text.".into()));
    }
    let path = folder.join(name);
    if path.symlink_metadata().is_ok() {
        return Ok(Created::Exists { path: path.to_string_lossy().into_owned() });
    }
    crate::persist::write_atomic(&path, text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't create {name}: {e}")))?;
    let ignore_at = folder.join(".dockerignore");
    let mut wrote_ignore = false;
    if let Some(ignore) = dockerignore
        && ignore_at.symlink_metadata().is_err()
    {
        if let Err(e) = crate::persist::write_atomic(&ignore_at, ignore.as_bytes()) {
            let _ = std::fs::remove_file(&path);
            return Err(EngineError::Io(format!("Quayside couldn't create .dockerignore, so it didn't create {name} either: {e}")));
        }
        wrote_ignore = true;
    }
    Ok(Created::Created { check: Box::new(check_file(&path, None)?), wrote_ignore })
}

// ───────────── Commands ─────────────

/// Starters for a new Dockerfile: the one for the project in `folder` first, when Quayside finds
/// one, then one per language, a static site, a multi-stage skeleton and an empty file, each
/// checked against the folder.
#[crate::telemetry::command]
pub async fn craft_dockerfile_starters(folder: Option<String>) -> EngineResult<Starters> {
    super::joined(
        tauri::async_runtime::spawn_blocking(move || {
            let folder = folder.as_deref().map(str::trim).filter(|f| !f.is_empty()).map(PathBuf::from);
            starters(folder.as_deref())
        })
        .await,
    )
}

/// Creates a Dockerfile in a folder, and its starter's `.dockerignore` when asked and the folder
/// has none. A file that's there already is left alone.
#[crate::telemetry::command]
pub async fn craft_dockerfile_create(folder: String, name: String, text: String, dockerignore: Option<String>) -> EngineResult<Created> {
    super::joined(tauri::async_runtime::spawn_blocking(move || create(Path::new(&folder), &name, &text, dockerignore.as_deref())).await)
}

#[cfg(test)]
mod tests;
