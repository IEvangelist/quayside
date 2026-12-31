//! Which stack a folder holds, read from its manifests: the language and framework, the runtime
//! version, the package manager or build tool, what runs and on which port. Every fact names the
//! file it came from; a default Quayside picked has no file. Only manifests and a few entry files
//! are read, each capped, and `.env` files never are.

use std::{fs, io::Read, path::Path, sync::LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::walk::Tree;

const MAX_READ: u64 = 256 << 10;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Stack {
    Node,
    Python,
    Go,
    Dotnet,
    Java,
    Rust,
    Php,
    Ruby,
}

impl Stack {
    pub fn label(self) -> &'static str {
        match self {
            Stack::Node => "Node.js",
            Stack::Python => "Python",
            Stack::Go => "Go",
            Stack::Dotnet => ".NET",
            Stack::Java => "Java",
            Stack::Rust => "Rust",
            Stack::Php => "PHP",
            Stack::Ruby => "Ruby",
        }
    }
}

/// A detected fact and the file that says so; `from` is `None` for a default Quayside picked.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub value: String,
    pub from: Option<String>,
}

fn fact(value: impl Into<String>, from: Option<&str>) -> Fact {
    Fact { value: value.into(), from: from.map(str::to_string) }
}

/// What one file says about the project, in a few words.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    /// Relative to the folder, `/`-separated.
    pub file: String,
    pub says: String,
}

// ───────────── App shapes, for the generator ─────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodePm {
    Npm { lock: bool },
    Pnpm,
    Yarn { berry: bool },
    Bun,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// A server started with node.
    Server,
    Next {
        standalone: bool,
    },
    /// A single-page app built to static files, served by nginx.
    Static {
        output: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeApp {
    pub kind: NodeKind,
    pub pm: NodePm,
    /// The lockfile the install reads, when there is one.
    pub lockfile: Option<String>,
    /// Whether a build script runs before the app does.
    pub build: bool,
    /// What the container runs, as exec-form words.
    pub run: Vec<String>,
    /// Whether the run goes through the package manager, because Quayside couldn't tell what to run with node.
    pub via_script: bool,
    pub public: bool,
    /// Whether package.json lists packages the app needs at run time; without any, nothing is installed.
    pub runtime_deps: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PyTool {
    /// `pip install -r <file>`.
    Pip {
        file: String,
    },
    Uv,
    Poetry,
    /// A pyproject.toml without a lockfile; uv installs what it lists.
    Pyproject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PyKind {
    FastApi,
    Django,
    Flask,
    Script,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PyApp {
    pub kind: PyKind,
    pub tool: PyTool,
    pub run: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoApp {
    /// The main package to build: `.` or `./cmd/<name>`.
    pub package: String,
    pub sum: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DotnetApp {
    /// The project file, or the C# file of a file-based app, relative to the folder.
    pub project: String,
    pub assembly: String,
    pub web: bool,
    /// Whether `project` is a C# file that runs on its own (`dotnet run app.cs`), without a project file.
    pub file_based: bool,
    /// Project files and build settings to copy before restoring, relative to the folder.
    pub restore_inputs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaBuild {
    Maven,
    Gradle { kts: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JavaApp {
    pub build: JavaBuild,
    pub spring: bool,
    /// Build files to copy before resolving dependencies, relative to the folder. Empty for a
    /// multi-module build, which needs every module to resolve.
    pub inputs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RustApp {
    pub binary: String,
    pub locked: bool,
    /// A toolchain the project pins, such as `1.82`.
    pub toolchain: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhpApp {
    /// The folder Apache serves, relative to the app: `public` for Laravel and Symfony.
    pub docroot: Option<String>,
    pub composer: bool,
    pub lock: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RubyKind {
    Rails,
    Rack,
    Script,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RubyApp {
    pub kind: RubyKind,
    pub lock: bool,
    pub assets: bool,
    /// Native libraries the gems need at run time: `libpq5` for pg, `default-mysql-client` for mysql2.
    pub runtime_packages: Vec<&'static str>,
    pub build_packages: Vec<&'static str>,
    pub run: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum App {
    Node(NodeApp),
    Python(PyApp),
    Go(GoApp),
    Dotnet(DotnetApp),
    Java(JavaApp),
    Rust(RustApp),
    Php(PhpApp),
    Ruby(RubyApp),
}

/// Everything Quayside worked out about a project.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub stack: Stack,
    pub framework: Option<&'static str>,
    pub app: App,
    pub version: Fact,
    pub tool: Fact,
    pub entry: Option<Fact>,
    pub port: Option<Fact>,
    pub evidence: Vec<Evidence>,
    pub notes: Vec<String>,
    /// The apps in the folder to choose from, when there's more than one; `app` is the chosen one.
    pub apps: Vec<AppOption>,
}

/// One app Quayside could containerize, among several in the folder.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppOption {
    /// Its project file or C# file, relative to the folder, `/`-separated.
    pub path: String,
    pub detail: String,
}

impl Project {
    fn new(stack: Stack, app: App, version: Fact, tool: Fact) -> Self {
        Self { stack, framework: None, app, version, tool, entry: None, port: None, evidence: Vec::new(), notes: Vec::new(), apps: Vec::new() }
    }

    fn says(&mut self, file: &str, says: impl Into<String>) {
        let says = says.into();
        if !self.evidence.iter().any(|e| e.file == file && e.says == says) {
            self.evidence.push(Evidence { file: file.to_string(), says });
        }
    }

    pub fn port(&self) -> Option<u16> {
        self.port.as_ref().and_then(|p| p.value.parse().ok())
    }
}

// ───────────── Reading ─────────────

fn read(root: &Path, rel: &str) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(root.join(rel)).and_then(|f| f.take(MAX_READ).read_to_end(&mut bytes)).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Some(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

fn json(root: &Path, rel: &str) -> Option<Value> {
    serde_json::from_str(&read(root, rel)?).ok()
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join(rel).is_file()
}

/// A `[section]` of a TOML file: its lines up to the next header. Enough for the few keys Quayside
/// reads from pyproject.toml, Cargo.toml, rust-toolchain.toml and Pipfile.
fn toml_section<'a>(text: &'a str, section: &str) -> Option<&'a str> {
    let header = format!("[{section}]");
    let start = text.lines().scan(0usize, |at, line| {
        let here = *at;
        *at += line.len() + 1;
        Some((here, line))
    });
    let mut body_start = None;
    for (at, line) in start {
        let t = line.trim();
        if body_start.is_none() {
            if t == header {
                body_start = Some(at + line.len() + 1);
            }
        } else if t.starts_with('[') {
            return text.get(body_start?..at);
        }
    }
    body_start.and_then(|s| text.get(s.min(text.len())..))
}

/// A string value, `key = "value"`, in a TOML section's lines.
fn toml_string(section: &str, key: &str) -> Option<String> {
    for line in section.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        if k.trim() == key {
            let v = v.trim();
            let v = v.split(" #").next().unwrap_or(v).trim();
            return Some(v.trim_matches(['"', '\'']).to_string());
        }
    }
    None
}

/// The strings of an array value, `key = ["a", "b"]`, which may span lines.
fn toml_array(section: &str, key: &str) -> Vec<String> {
    let Some(at) = section.lines().position(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() == key)) else { return Vec::new() };
    let rest: String = section.lines().skip(at).collect::<Vec<_>>().join("\n");
    let Some(open) = rest.find('[') else { return Vec::new() };
    let mut depth = 0usize;
    let mut end = rest.len();
    let mut quote: Option<char> = None;
    for (i, c) in rest[open..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => depth += 1,
            (None, ']') => {
                depth -= 1;
                if depth == 0 {
                    end = open + i;
                    break;
                }
            }
            _ => {}
        }
    }
    static STRING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]*)"|'([^']*)'"#).expect("string pattern"));
    STRING.captures_iter(&rest[open..end]).filter_map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string())).collect()
}

/// Keys of a TOML table, such as `[tool.poetry.dependencies]`.
fn toml_keys(section: &str) -> Vec<String> {
    section
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k.trim().trim_matches(['"', '\'']).to_string()))
        .filter(|k| !k.is_empty() && !k.starts_with('#'))
        .collect()
}

fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let re = Regex::new(&format!(r"<{tag}>\s*([^<]+?)\s*</{tag}>")).ok()?;
    re.captures(text).map(|c| c[1].to_string())
}

/// A Python package name as PEP 503 normalizes it: lower case, runs of `-_.` as one `-`.
fn py_name(raw: &str) -> String {
    let name: String = raw.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect();
    let mut out = String::new();
    for c in name.to_ascii_lowercase().chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ───────────── Versions ─────────────

/// A version as numbers, missing parts as zero.
fn numbers(text: &str) -> Option<(u32, u32, u32)> {
    let text = text.trim().trim_start_matches(['v', 'V', '=']);
    let mut parts = text.split(['.', '-', '+']).map(|p| p.trim());
    let major: u32 = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

type Semver = (u32, u32, u32);
const LOWEST: Semver = (0, 0, 0);
const HIGHEST: Semver = (u32::MAX, 0, 0);

/// Whether some release of `major.minor` satisfies a version range in npm, Composer or PEP 440
/// syntax (`>=20`, `^8.2`, `~=3.11`, `>=3.9,<3.13`, `18.x || 20.x`). With `minor` as `None`, any
/// minor of the major counts. Each alternative is an interval, and the release line overlaps it.
fn allows(range: &str, major: u32, minor: Option<u32>) -> bool {
    static SPACED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([<>=!~^]=?)\s+").expect("operator pattern"));
    let range = SPACED.replace_all(range.trim(), "$1");
    if range.is_empty() || range == "*" {
        return true;
    }
    let line = match minor {
        Some(m) => ((major, m, 0), (major, m + 1, 0)),
        None => ((major, 0, 0), (major + 1, 0, 0)),
    };
    range.split("||").flat_map(|alt| alt.split(" | ")).any(|alt| {
        let (mut lo, mut hi) = (LOWEST, HIGHEST);
        for c in alt.split([',', ' ']).map(str::trim).filter(|c| !c.is_empty()) {
            let (l, h) = interval(c);
            lo = lo.max(l);
            hi = hi.min(h);
        }
        lo.max(line.0) < hi.min(line.1)
    })
}

/// The releases one comparator allows, as `[low, high)`.
fn interval(c: &str) -> (Semver, Semver) {
    let (op, rest) =
        ["~=", ">=", "<=", "==", "!=", ">", "<", "^", "~", "="].iter().find_map(|op| c.strip_prefix(op).map(|r| (*op, r.trim()))).unwrap_or(("", c));
    let given = rest.split('.').take_while(|p| !matches!(*p, "x" | "X" | "*" | "")).count();
    let Some(want) = numbers(rest.trim_end_matches(['.', 'x', 'X', '*'])) else { return (LOWEST, HIGHEST) };
    let bump = |by: usize| match by {
        0 | 1 => (want.0 + 1, 0, 0),
        2 => (want.0, want.1 + 1, 0),
        _ => (want.0, want.1, want.2 + 1),
    };
    match op {
        ">=" => (want, HIGHEST),
        ">" => (bump(given), HIGHEST),
        "<=" => (LOWEST, bump(given)),
        "<" => (LOWEST, want),
        "!=" => (LOWEST, HIGHEST),
        "^" => (want, if want.0 > 0 { (want.0 + 1, 0, 0) } else { (0, want.1 + 1, 0) }),
        "~" => (want, bump(if given >= 2 { 2 } else { 1 })),
        "~=" => (want, bump(given.saturating_sub(1).max(1))),
        _ => (want, bump(given)),
    }
}

// ───────────── Detecting ─────────────

/// A project in a subfolder, when the folder itself isn't one.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subproject {
    /// Relative to the folder, `/`-separated.
    pub folder: String,
    pub stack: Stack,
}

/// How sure a folder is a Python project: its manifests, or only a script that looks like an entry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PythonSign {
    None,
    Entry,
    Manifest,
}

/// The stack whose manifest is among `names` (the files in one folder), in the order that decides
/// between them: a Ruby, PHP or Python app often has a package.json for its front end, while a
/// stray script doesn't make a Node.js app a Python one.
fn manifest_stack(names: &[&str], python: PythonSign) -> Option<Stack> {
    let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    let ext = |e: &str| names.iter().any(|x| x.to_ascii_lowercase().ends_with(e));
    if has("Gemfile") {
        Some(Stack::Ruby)
    } else if has("composer.json") {
        Some(Stack::Php)
    } else if has("go.mod") {
        Some(Stack::Go)
    } else if has("Cargo.toml") {
        Some(Stack::Rust)
    } else if ext(".csproj") || ext(".fsproj") || ext(".vbproj") || ext(".sln") || ext(".slnx") {
        Some(Stack::Dotnet)
    } else if has("pom.xml") || has("build.gradle") || has("build.gradle.kts") {
        Some(Stack::Java)
    } else if has("requirements.txt") || has("Pipfile") || has("uv.lock") || has("poetry.lock") || python == PythonSign::Manifest {
        Some(Stack::Python)
    } else if has("package.json") {
        Some(Stack::Node)
    } else if python == PythonSign::Entry {
        Some(Stack::Python)
    } else {
        None
    }
}

/// Folders below this one that are projects of their own, at most two levels down.
pub fn subprojects(root: &Path, tree: &Tree) -> Vec<Subproject> {
    let mut by_folder: Vec<(String, Vec<&str>)> = Vec::new();
    for f in &tree.files {
        let Some((folder, name)) = f.rsplit_once('/') else { continue };
        if folder.matches('/').count() > 1 {
            continue;
        }
        match by_folder.iter_mut().find(|(d, _)| d == folder) {
            Some((_, names)) => names.push(name),
            None => by_folder.push((folder.to_string(), vec![name])),
        }
    }
    let mut out: Vec<Subproject> = by_folder
        .into_iter()
        .filter_map(|(folder, names)| {
            let python = if names.contains(&"pyproject.toml") { PythonSign::Manifest } else { PythonSign::None };
            manifest_stack(&names, python)
                .or_else(|| (!file_apps(root, &folder, &names).is_empty()).then_some(Stack::Dotnet))
                .map(|stack| Subproject { folder, stack })
        })
        .collect();
    // A project inside another one (web/client next to web) is part of it.
    let folders: Vec<String> = out.iter().map(|s| s.folder.clone()).collect();
    out.retain(|s| !folders.iter().any(|f| s.folder.starts_with(&format!("{f}/"))));
    out.truncate(12);
    out
}

/// Detects the project in `root`, from its manifests and the walk. `choice` picks one app when the
/// folder holds several (a project file or a C# file from `Project::apps`).
pub fn detect(root: &Path, tree: &Tree, choice: Option<&str>) -> Option<Project> {
    let top: Vec<&str> = tree.top_files().collect();
    let pyproject = top.contains(&"pyproject.toml") && read(root, "pyproject.toml").is_some_and(|t| t.contains("[project]") || t.contains("[tool.poetry"));
    let py_sign = if pyproject {
        PythonSign::Manifest
    } else if ["manage.py", "app.py", "main.py", "wsgi.py"].iter().any(|f| top.contains(f)) {
        PythonSign::Entry
    } else {
        PythonSign::None
    };
    let stack = manifest_stack(&top, py_sign).or_else(|| (!file_apps(root, "", &top).is_empty()).then_some(Stack::Dotnet))?;
    let mut project = match stack {
        Stack::Node => node(root, tree)?,
        Stack::Python => python(root, tree)?,
        Stack::Go => go(root, tree)?,
        Stack::Dotnet => dotnet(root, tree, choice)?,
        Stack::Java => java(root, tree)?,
        Stack::Rust => rust(root)?,
        Stack::Php => php(root, tree)?,
        Stack::Ruby => ruby(root, tree)?,
    };
    let others: Vec<&str> = [
        ("package.json", Stack::Node),
        ("requirements.txt", Stack::Python),
        ("go.mod", Stack::Go),
        ("Cargo.toml", Stack::Rust),
        ("pom.xml", Stack::Java),
        ("composer.json", Stack::Php),
    ]
    .iter()
    .filter(|(f, s)| *s != stack && top.contains(f))
    .map(|(f, _)| *f)
    .collect();
    if !others.is_empty() {
        project.notes.push(format!(
            "{} is here too. The image is built for {}; add steps to the Dockerfile if the build needs {}.",
            others.join(" and "),
            stack.label(),
            if others.len() == 1 { "it" } else { "them" }
        ));
    }
    Some(project)
}

// ───────────── Node.js ─────────────

static LISTEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:\.listen\(\s*\{?\s*(?:port\s*:\s*)?|PORT\s*(?:\|\||\?\?|:-|,)\s*['"]?|["']?port["']?\s*[:=]\s*)(\d{2,5})\b"#).expect("listen pattern")
});
static LOOPBACK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"['"](?:localhost|127\.0\.0\.1)(?::\d+)?['"]"#).expect("loopback pattern"));

/// The port a source file listens on, and whether it binds to loopback only.
fn port_in(text: &str) -> (Option<u16>, bool) {
    let port = LISTEN.captures_iter(text).filter_map(|c| c[1].parse::<u16>().ok()).find(|p| *p >= 80);
    (port, LOOPBACK.is_match(text) && (text.contains("listen(") || text.contains("Listen") || text.contains("bind(") || text.contains("serve(")))
}

/// Node.js's LTS majors, the active one first: the first one a project's range allows is used.
const NODE_LTS: [u32; 5] = [26, 24, 22, 20, 18];

fn node_version(root: &Path, pkg: &Value) -> Fact {
    for file in [".nvmrc", ".node-version"] {
        if let Some(text) = read(root, file) {
            let line = text.lines().next().unwrap_or("").trim().trim_start_matches('v');
            if let Some((major, _, _)) = numbers(line) {
                return fact(major.to_string(), Some(file));
            }
        }
    }
    if let Some(text) = read(root, ".tool-versions")
        && let Some(v) = text.lines().find_map(|l| l.strip_prefix("nodejs ")).and_then(numbers)
    {
        return fact(v.0.to_string(), Some(".tool-versions"));
    }
    if let Some(range) = pkg.pointer("/engines/node").and_then(Value::as_str)
        && let Some(major) = NODE_LTS.iter().find(|m| allows(range, **m, None))
    {
        return fact(major.to_string(), Some("package.json"));
    }
    fact(NODE_LTS[0].to_string(), None)
}

fn words(command: &str) -> Option<Vec<String>> {
    if command.chars().any(|c| "&|;<>$`'\"*?(){}\\".contains(c)) {
        return None;
    }
    Some(command.split_whitespace().map(str::to_string).collect())
}

fn node(root: &Path, tree: &Tree) -> Option<Project> {
    let pkg = json(root, "package.json")?;
    let deps: Vec<String> = ["dependencies", "devDependencies"]
        .iter()
        .flat_map(|k| pkg.get(k).and_then(Value::as_object).map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default())
        .collect();
    let dep = |name: &str| deps.iter().any(|d| d == name);
    let script = |name: &str| pkg.pointer(&format!("/scripts/{name}")).and_then(Value::as_str).map(str::to_string);
    let declared = pkg.get("packageManager").and_then(Value::as_str).unwrap_or("");
    let lock = |f: &str| exists(root, f).then(|| f.to_string());
    let (pm, lockfile) = if declared.starts_with("pnpm") || exists(root, "pnpm-lock.yaml") {
        (NodePm::Pnpm, lock("pnpm-lock.yaml"))
    } else if declared.starts_with("yarn") || exists(root, "yarn.lock") {
        let berry = exists(root, ".yarnrc.yml") || declared.strip_prefix("yarn@").and_then(numbers).is_some_and(|v| v.0 >= 2);
        (NodePm::Yarn { berry }, lock("yarn.lock"))
    } else if declared.starts_with("bun") || exists(root, "bun.lock") || exists(root, "bun.lockb") {
        (NodePm::Bun, lock("bun.lock").or_else(|| lock("bun.lockb")))
    } else {
        let file = lock("package-lock.json").or_else(|| lock("npm-shrinkwrap.json"));
        (NodePm::Npm { lock: file.is_some() }, file)
    };
    let pm_name = match pm {
        NodePm::Npm { .. } => "npm",
        NodePm::Pnpm => "pnpm",
        NodePm::Yarn { berry: false } => "Yarn 1",
        NodePm::Yarn { berry: true } => "Yarn",
        NodePm::Bun => "Bun",
    };
    let tool_from = if !declared.is_empty() { Some("package.json") } else { lockfile.as_deref() };
    let version = node_version(root, &pkg);
    let build_script = script("build");
    let start = script("start");

    let (framework, mut kind): (Option<&'static str>, NodeKind) = if dep("next") {
        let standalone = tree
            .top_files()
            .filter(|f| f.starts_with("next.config."))
            .any(|f| read(root, f).is_some_and(|t| Regex::new(r#"output\s*:\s*['"]standalone['"]"#).map(|re| re.is_match(&t)).unwrap_or(false)));
        (Some("Next.js"), NodeKind::Next { standalone })
    } else if dep("@nestjs/core") {
        (Some("NestJS"), NodeKind::Server)
    } else if dep("express") {
        (Some("Express"), NodeKind::Server)
    } else if dep("fastify") {
        (Some("Fastify"), NodeKind::Server)
    } else if dep("koa") {
        (Some("Koa"), NodeKind::Server)
    } else if dep("hono") {
        (Some("Hono"), NodeKind::Server)
    } else if dep("react-scripts") && build_script.is_some() {
        (Some("Create React App"), NodeKind::Static { output: "build".into() })
    } else if dep("vite") && build_script.is_some() && !["nuxt", "@sveltejs/kit", "astro", "@remix-run/node", "@react-router/node"].iter().any(|d| dep(d)) {
        let out = tree
            .top_files()
            .filter(|f| f.starts_with("vite.config."))
            .find_map(|f| read(root, f))
            .and_then(|t| Regex::new(r#"outDir\s*:\s*['"]([^'"]+)['"]"#).ok()?.captures(&t).map(|c| c[1].trim_start_matches("./").to_string()))
            .unwrap_or_else(|| "dist".into());
        (Some("Vite"), NodeKind::Static { output: out })
    } else {
        (None, NodeKind::Server)
    };

    let mut project = Project::new(
        Stack::Node,
        App::Node(NodeApp {
            kind: NodeKind::Server,
            pm,
            lockfile: lockfile.clone(),
            build: false,
            run: Vec::new(),
            via_script: false,
            public: tree.has_dir("public"),
            runtime_deps: ["dependencies", "optionalDependencies"].iter().any(|k| pkg.get(k).and_then(Value::as_object).is_some_and(|o| !o.is_empty())),
        }),
        version,
        fact(pm_name, tool_from),
    );
    project.framework = framework;
    if let Some(f) = framework {
        let name = match f {
            "Next.js" => "next",
            "NestJS" => "@nestjs/core",
            "Express" => "express",
            "Fastify" => "fastify",
            "Koa" => "koa",
            "Hono" => "hono",
            "Create React App" => "react-scripts",
            _ => "vite",
        };
        project.says("package.json", format!("lists {name}"));
    }
    match &lockfile {
        Some(file) => project.says(file, format!("{pm_name}'s lockfile")),
        None => project.notes.push(format!(
            "There's no lockfile, so the build runs {} and can get newer packages than you tested with.",
            if matches!(pm, NodePm::Npm { .. }) { "npm install" } else { "an install without one" }
        )),
    }
    if !declared.is_empty() {
        project.says("package.json", format!("packageManager is {declared}"));
    }
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("asks for Node.js {}", project.version.value));
    }

    // What runs.
    let mut entry_from = "package.json";
    let mut build = build_script.is_some();
    let mut via_script = false;
    let run: Vec<String> = match &kind {
        NodeKind::Next { standalone: true } => vec!["node".into(), "server.js".into()],
        NodeKind::Next { standalone: false } => vec!["node_modules/.bin/next".into(), "start".into()],
        NodeKind::Static { .. } => Vec::new(),
        NodeKind::Server => {
            let from_start = start.as_deref().and_then(words).filter(|w| w.first().is_some_and(|c| c == "node") && w.len() > 1);
            if let Some(w) = from_start {
                project.says("package.json", format!("start runs {}", w.join(" ")));
                w
            } else if framework == Some("NestJS") {
                vec!["node".into(), "dist/main.js".into()]
            } else if let Some(main) = pkg.get("main").and_then(Value::as_str).filter(|m| exists(root, m) || build) {
                project.says("package.json", format!("main is {main}"));
                vec!["node".into(), main.trim_start_matches("./").to_string()]
            } else if let Some(file) =
                ["server.js", "index.js", "app.js", "main.js", "src/index.js", "src/server.js", "server.mjs", "index.mjs"].into_iter().find(|f| exists(root, f))
            {
                entry_from = file;
                vec!["node".into(), file.to_string()]
            } else if start.is_some() {
                via_script = true;
                project.notes.push("start doesn't run node directly, so the container runs your start script through the package manager.".into());
                match pm {
                    NodePm::Npm { .. } => vec!["npm".into(), "start".into()],
                    NodePm::Pnpm => vec!["pnpm".into(), "start".into()],
                    NodePm::Yarn { .. } => vec!["yarn".into(), "start".into()],
                    NodePm::Bun => vec!["bun".into(), "run".into(), "start".into()],
                }
            } else {
                project
                    .notes
                    .push("Quayside couldn't find what starts the app, so the container runs node index.js. Add a start script to package.json.".into());
                entry_from = "";
                vec!["node".into(), "index.js".into()]
            }
        }
    };
    if matches!(pm, NodePm::Bun) && run.first().is_some_and(|c| c == "node") {
        let mut bun = run.clone();
        bun[0] = "bun".into();
        project.entry = Some(fact(bun.join(" "), (!entry_from.is_empty()).then_some(entry_from)));
    } else if !run.is_empty() {
        project.entry = Some(fact(run.join(" "), (!entry_from.is_empty()).then_some(entry_from)));
    }
    if framework == Some("NestJS") && build_script.is_none() {
        build = false;
        project.notes.push("package.json has no build script, so the image can't compile the NestJS app. Add \"build\": \"nest build\".".into());
    }
    if let Some(b) = &build_script {
        project.says("package.json", format!("build runs {b}"));
    }

    // Which port.
    let source = run.iter().skip(1).find(|w| !w.starts_with('-')).map(|w| w.trim_start_matches("./").to_string());
    let candidates: Vec<String> = match (&kind, framework) {
        (_, Some("NestJS")) => vec!["src/main.ts".into()],
        _ => source
            .iter()
            .cloned()
            .chain(["src/index.ts", "src/server.ts", "src/main.ts", "server.js", "index.js", "app.js"].iter().map(|s| s.to_string()))
            .collect(),
    };
    let (port, port_from) = match &kind {
        NodeKind::Static { .. } => (Some(8080), None),
        NodeKind::Next { .. } => (Some(3000), None),
        NodeKind::Server => {
            let mut found = (None, None);
            for file in &candidates {
                let Some(text) = read(root, file) else { continue };
                let (port, loopback) = port_in(&text);
                if loopback {
                    project.notes.push(format!("{file} listens on localhost, which can't be reached from outside the container. Listen on 0.0.0.0 instead."));
                }
                if let Some(p) = port {
                    project.says(file, format!("listens on port {p}"));
                    found = (Some(p), Some(file.clone()));
                    break;
                }
            }
            if found.0.is_none() {
                found = (Some(3000), None);
            }
            found
        }
    };
    project.port = port.map(|p| fact(p.to_string(), port_from.as_deref()));
    if let NodeKind::Static { output } = &kind {
        project.entry = Some(fact(format!("nginx serving {output}/"), None));
        project.notes.push(
            "nginx serves the built files on port 8080. A router that uses paths needs try_files $uri /index.html in an nginx config of your own.".into(),
        );
        build = true;
    }
    if let NodeKind::Next { standalone: false } = kind {
        project.notes.push("Setting output: \"standalone\" in next.config makes a much smaller image.".into());
    }
    if build && build_script.is_none() {
        build = false;
        if let NodeKind::Static { .. } = kind {
            kind = NodeKind::Server;
        }
    }
    if let App::Node(app) = &mut project.app {
        app.kind = kind;
        app.build = build;
        app.run = run;
        app.via_script = via_script;
    }
    Some(project)
}

// ───────────── Python ─────────────

const PYTHONS: [(u32, u32); 6] = [(3, 13), (3, 12), (3, 14), (3, 11), (3, 10), (3, 9)];

fn python(root: &Path, tree: &Tree) -> Option<Project> {
    let pyproject = read(root, "pyproject.toml");
    let section = |s: &str| pyproject.as_deref().and_then(|t| toml_section(t, s)).map(str::to_string);
    let mut deps: Vec<(String, &'static str)> = Vec::new();
    let requirements =
        ["requirements.txt", "requirements/prod.txt", "requirements/production.txt", "requirements/base.txt"].into_iter().find(|f| exists(root, f));
    if let Some(file) = requirements
        && let Some(text) = read(root, file)
    {
        for line in text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty() && !l.starts_with('-')) {
            deps.push((py_name(line), file));
        }
    }
    if let Some(project_section) = section("project") {
        for d in toml_array(&project_section, "dependencies") {
            deps.push((py_name(&d), "pyproject.toml"));
        }
    }
    if let Some(poetry) = section("tool.poetry.dependencies") {
        for k in toml_keys(&poetry).into_iter().filter(|k| k != "python") {
            deps.push((py_name(&k), "pyproject.toml"));
        }
    }
    if let Some(text) = read(root, "Pipfile")
        && let Some(packages) = toml_section(&text, "packages")
    {
        for k in toml_keys(packages) {
            deps.push((py_name(&k), "Pipfile"));
        }
    }
    let has = |name: &str| deps.iter().find(|(d, _)| d == name).map(|(_, f)| *f);

    let (tool, tool_name, tool_from): (PyTool, &str, Option<&str>) = if exists(root, "uv.lock") && pyproject.is_some() {
        (PyTool::Uv, "uv", Some("uv.lock"))
    } else if exists(root, "poetry.lock") && pyproject.is_some() {
        (PyTool::Poetry, "Poetry", Some("poetry.lock"))
    } else if let Some(file) = requirements {
        (PyTool::Pip { file: file.to_string() }, "pip", Some(file))
    } else if pyproject.as_deref().is_some_and(|t| t.contains("[tool.poetry")) {
        (PyTool::Poetry, "Poetry", Some("pyproject.toml"))
    } else if pyproject.is_some() {
        (PyTool::Pyproject, "uv", Some("pyproject.toml"))
    } else {
        (PyTool::Pip { file: String::new() }, "pip", None)
    };

    // Version.
    let mut version = fact("3.13", None);
    if let Some(text) = read(root, ".python-version")
        && let Some((3, minor, _)) = numbers(text.lines().next().unwrap_or(""))
    {
        version = fact(format!("3.{minor}"), Some(".python-version"));
    } else if let Some(text) = read(root, "runtime.txt")
        && let Some((3, minor, _)) = text.trim().strip_prefix("python-").and_then(numbers)
    {
        version = fact(format!("3.{minor}"), Some("runtime.txt"));
    } else if let Some(range) = section("project").and_then(|s| toml_string(&s, "requires-python"))
        && let Some((_, minor)) = PYTHONS.iter().find(|(ma, mi)| allows(&range, *ma, Some(*mi)))
    {
        version = fact(format!("3.{minor}"), Some("pyproject.toml"));
    } else if let Some(range) = section("tool.poetry.dependencies").and_then(|s| toml_string(&s, "python"))
        && let Some((_, minor)) = PYTHONS.iter().find(|(ma, mi)| allows(&range, *ma, Some(*mi)))
    {
        version = fact(format!("3.{minor}"), Some("pyproject.toml"));
    }

    let kind = if has("fastapi").is_some() {
        PyKind::FastApi
    } else if has("django").is_some() || exists(root, "manage.py") {
        PyKind::Django
    } else if has("flask").is_some() {
        PyKind::Flask
    } else {
        PyKind::Script
    };
    let gunicorn = has("gunicorn").is_some();
    let raw = [requirements.and_then(|f| read(root, f)), pyproject.clone()].into_iter().flatten().collect::<Vec<_>>().join("\n");
    let uvicorn = has("uvicorn").is_some() || raw.contains("fastapi[standard");

    // The module that holds the app object.
    let app_module = |object: &str| -> Option<(String, String)> {
        let re = Regex::new(&format!(r"(?m)^(\w+)\s*=\s*{object}\(")).ok()?;
        let files: Vec<&str> =
            ["main.py", "app.py", "server.py", "api.py", "wsgi.py", "app/main.py", "app/__init__.py", "src/main.py", "src/app.py", "api/main.py"]
                .into_iter()
                .chain(tree.files.iter().map(String::as_str).filter(|f| f.ends_with(".py") && f.matches('/').count() <= 2))
                .collect();
        for file in files {
            let Some(text) = read(root, file) else { continue };
            if let Some(c) = re.captures(&text) {
                let module = file.trim_end_matches(".py").trim_end_matches("/__init__").trim_start_matches("src/").replace('/', ".");
                return Some((format!("{module}:{}", &c[1]), file.to_string()));
            }
        }
        None
    };
    let strings = |words: &[&str]| words.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    let entry_from: Option<String>;
    let mut port = 8000u16;
    let mut notes = Vec::new();
    let run: Vec<String> = match kind {
        PyKind::FastApi => {
            let (target, file) = app_module("FastAPI").unwrap_or_else(|| ("main:app".into(), String::new()));
            entry_from = (!file.is_empty()).then_some(file);
            if !uvicorn {
                notes.push("uvicorn isn't in your dependencies, and the container runs the app with it. Add uvicorn, or fastapi[standard].".into());
            }
            strings(&["uvicorn", target.as_str(), "--host", "0.0.0.0", "--port", "8000"])
        }
        PyKind::Django => {
            let wsgi = tree.files.iter().find(|f| f.ends_with("/wsgi.py") && f.matches('/').count() == 1).cloned();
            let module = wsgi.as_deref().map(|f| f.trim_end_matches(".py").replace('/', ".")).unwrap_or_else(|| "config.wsgi".into());
            entry_from = wsgi.or_else(|| exists(root, "manage.py").then(|| "manage.py".to_string()));
            if gunicorn {
                strings(&["gunicorn", format!("{module}:application").as_str(), "--bind", "0.0.0.0:8000"])
            } else {
                notes.push("gunicorn isn't in your dependencies, so the container runs Django's development server. Add gunicorn for production.".into());
                strings(&["python", "manage.py", "runserver", "0.0.0.0:8000"])
            }
        }
        PyKind::Flask => {
            let (target, file) = app_module("Flask").unwrap_or_else(|| ("app:app".into(), String::new()));
            entry_from = (!file.is_empty()).then_some(file);
            if gunicorn {
                strings(&["gunicorn", target.as_str(), "--bind", "0.0.0.0:8000"])
            } else {
                port = 5000;
                let module = target.split(':').next().unwrap_or("app").to_string();
                strings(&["flask", "--app", module.as_str(), "run", "--host", "0.0.0.0", "--port", "5000"])
            }
        }
        PyKind::Script => {
            let file = ["main.py", "app.py", "server.py", "run.py", "bot.py", "worker.py"].into_iter().find(|f| exists(root, f));
            entry_from = file.map(str::to_string);
            if file.is_none() {
                notes.push("Quayside couldn't find the script that starts the app, so the container runs python main.py.".into());
            }
            vec!["python".into(), file.unwrap_or("main.py").to_string()]
        }
    };
    if matches!(&tool, PyTool::Pip { file } if file.is_empty()) {
        notes.push("There's no requirements.txt or pyproject.toml, so nothing is installed besides Python.".into());
    }
    let mut project = Project::new(Stack::Python, App::Python(PyApp { kind, tool, run: run.clone() }), version, fact(tool_name, tool_from));
    project.framework = match kind {
        PyKind::FastApi => Some("FastAPI"),
        PyKind::Django => Some("Django"),
        PyKind::Flask => Some("Flask"),
        PyKind::Script => None,
    };
    if let Some(f) = project.framework
        && let Some(file) = has(&f.to_ascii_lowercase())
    {
        project.says(file, format!("lists {}", f.to_ascii_lowercase()));
    }
    for server in ["gunicorn", "uvicorn"] {
        if let Some(file) = has(server)
            && run.first().is_some_and(|r| r == server)
        {
            project.says(file, format!("lists {server}"));
        }
    }
    if let Some(from) = project.tool.from.clone() {
        project.says(&from, format!("{tool_name} installs the dependencies"));
    }
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("asks for Python {}", project.version.value));
    }
    project.entry = Some(fact(run.join(" "), entry_from.as_deref()));
    if kind != PyKind::Script {
        project.port = Some(fact(port.to_string(), None));
    }
    project.notes.extend(notes);
    Some(project)
}

// ───────────── Go ─────────────

fn go(root: &Path, tree: &Tree) -> Option<Project> {
    let text = read(root, "go.mod")?;
    let directive = |name: &str| text.lines().find_map(|l| l.trim().strip_prefix(&format!("{name} ")).map(|v| v.trim().to_string()));
    let module = directive("module").unwrap_or_default();
    let lang = directive("go").and_then(|v| numbers(&v));
    let toolchain = directive("toolchain").and_then(|v| numbers(v.trim_start_matches("go")));
    let newest = match (lang, toolchain) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let version = match newest {
        Some((major, minor, _)) => fact(format!("{major}.{minor}"), Some("go.mod")),
        None => fact(super::generate::GO, None),
    };
    let mains: Vec<&str> = tree.files.iter().map(String::as_str).filter(|f| f.ends_with("main.go")).collect();
    let is_main = |f: &str| read(root, f).is_some_and(|t| t.lines().any(|l| l.trim() == "package main"));
    let package = if mains.contains(&"main.go") && is_main("main.go") {
        Some(".".to_string())
    } else {
        let base = module.rsplit('/').next().unwrap_or("");
        let cmds: Vec<&str> = mains.iter().copied().filter(|f| f.starts_with("cmd/") && f.matches('/').count() == 2 && is_main(f)).collect();
        cmds.iter().find(|f| f.split('/').nth(1) == Some(base)).or(cmds.first()).map(|f| format!("./{}", f.trim_end_matches("/main.go")))
    };
    let mut project = Project::new(
        Stack::Go,
        App::Go(GoApp { package: package.clone().unwrap_or_else(|| ".".into()), sum: exists(root, "go.sum") }),
        version,
        fact("Go modules", Some("go.mod")),
    );
    project.says("go.mod", format!("module {module}"));
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("needs Go {}", project.version.value));
        let builds = super::generate::newer(&project.version.value, super::generate::GO);
        if builds != project.version.value {
            project.notes.push(format!("go.mod asks for Go {} or newer, so the image builds with Go {builds}, the newest release.", project.version.value));
        }
    }
    match &package {
        Some(p) => {
            let file = if p == "." { "main.go".to_string() } else { format!("{}/main.go", p.trim_start_matches("./")) };
            project.entry = Some(fact(format!("go build {p}"), Some(&file)));
            let text = read(root, &file).unwrap_or_default();
            let (port, loopback) = port_in(&text);
            let colon = Regex::new(r#""(?:0\.0\.0\.0)?:(\d{2,5})""#).ok().and_then(|re| re.captures(&text)).and_then(|c| c[1].parse::<u16>().ok());
            let port = port.or(colon);
            if loopback {
                project.notes.push(format!(
                    "{file} listens on localhost, which can't be reached from outside the container. Listen on :{} instead.",
                    port.unwrap_or(8080)
                ));
            }
            project.port = Some(fact(port.unwrap_or(8080).to_string(), port.map(|_| file.as_str())));
            if let Some(p) = port {
                project.says(&file, format!("listens on port {p}"));
            }
        }
        None => project.notes.push("Quayside couldn't find a main package, so the build compiles the folder itself.".into()),
    }
    for (dep, label) in
        [("github.com/gin-gonic/gin", "Gin"), ("github.com/labstack/echo", "Echo"), ("github.com/gofiber/fiber", "Fiber"), ("github.com/go-chi/chi", "chi")]
    {
        if text.contains(dep) {
            project.framework = Some(label);
            project.says("go.mod", format!("requires {dep}"));
            break;
        }
    }
    Some(project)
}

// ───────────── .NET ─────────────

const PROJECT_FILES: [&str; 3] = [".csproj", ".fsproj", ".vbproj"];

fn is_project_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    PROJECT_FILES.iter().any(|e| lower.ends_with(e))
}

static MAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bstatic\s+(?:async\s+)?(?:void|int|Task|Task\s*<\s*int\s*>)\s+Main\s*\(").expect("main pattern"));

/// Whether a C# file runs as an app on its own: it has `#:` directives or a `#!` line, a `Main`
/// method, or starts with a statement rather than a declaration (top-level statements).
fn runs_on_its_own(text: &str) -> bool {
    if text.starts_with("#!") || text.lines().any(|l| l.starts_with("#:")) || MAIN.is_match(text) {
        return true;
    }
    let mut in_comment = false;
    for line in text.lines() {
        let t = line.trim();
        if in_comment {
            in_comment = !t.contains("*/");
            continue;
        }
        if t.starts_with("/*") {
            in_comment = !t.contains("*/");
            continue;
        }
        let using_directive = t.starts_with("global using ") || (t.starts_with("using ") && !t.starts_with("using var ") && !t.contains('('));
        if t.is_empty() || t.starts_with("//") || t.starts_with('#') || using_directive {
            continue;
        }
        let first = t.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
        let declaration = t.starts_with('[')
            || matches!(
                first,
                "namespace"
                    | "class"
                    | "record"
                    | "struct"
                    | "interface"
                    | "enum"
                    | "delegate"
                    | "public"
                    | "internal"
                    | "private"
                    | "protected"
                    | "static"
                    | "sealed"
                    | "abstract"
                    | "partial"
                    | "file"
                    | "readonly"
                    | "unsafe"
                    | "extern"
            );
        return !declaration;
    }
    false
}

/// The C# files in one folder that run as apps on their own, with their text. A C# file in a folder
/// with a project file belongs to that project.
fn file_apps(root: &Path, folder: &str, names: &[&str]) -> Vec<(String, String)> {
    if names.iter().any(|n| is_project_file(n)) {
        return Vec::new();
    }
    names
        .iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".cs"))
        .take(50)
        .filter_map(|n| {
            let path = if folder.is_empty() { n.to_string() } else { format!("{folder}/{n}") };
            let text = read(root, &path)?;
            runs_on_its_own(&text).then_some((path, text))
        })
        .collect()
}

/// The values of a file-based app's `#:<kind> <value>` directives, such as `#:sdk` or `#:project`.
fn directives<'a>(text: &'a str, kind: &str) -> Vec<&'a str> {
    let prefix = format!("#:{kind} ");
    text.lines().filter_map(|l| l.strip_prefix(prefix.as_str())).map(str::trim).collect()
}

/// A property a file-based app sets with `#:property Name=Value`.
fn directive_property(text: &str, name: &str) -> Option<String> {
    directives(text, "property").into_iter().find_map(|v| {
        let (key, value) = v.split_once(['=', ' '])?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_string())
    })
}

/// The project files a solution lists, `/`-separated: the `Project(...) = "Name", "path", ...`
/// lines of a `.sln`, or the `<Project Path="..." />` elements of a `.slnx`.
fn solution_projects(text: &str) -> Vec<String> {
    static SLN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*Project\("[^"]*"\)\s*=\s*"[^"]*"\s*,\s*"([^"]+)""#).expect("sln pattern"));
    static SLNX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<Project\s[^>]*?Path\s*=\s*"([^"]+)""#).expect("slnx pattern"));
    SLN.captures_iter(text)
        .chain(SLNX.captures_iter(text))
        .map(|c| c[1].replace('\\', "/"))
        .filter(|p| is_project_file(p))
        .filter_map(|p| normalize(&p))
        .collect()
}

/// A project's `<ProjectReference Include="..." />` paths, `/`-separated.
fn project_references(text: &str) -> Vec<String> {
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<ProjectReference\s+Include\s*=\s*"([^"]+)""#).expect("reference pattern"));
    REFERENCE.captures_iter(text).map(|c| c[1].replace('\\', "/")).collect()
}

/// What one of several apps is, as the choice shows it.
fn app_detail(text: &str, file_based: bool) -> String {
    let kind = if file_based {
        match directives(text, "sdk").first().map(|s| s.split('@').next().unwrap_or(s).trim()) {
            Some(sdk) if sdk.eq_ignore_ascii_case("Microsoft.NET.Sdk.Web") => "ASP.NET Core app in one C# file",
            Some(sdk) if sdk.eq_ignore_ascii_case("Microsoft.NET.Sdk.Worker") => "Worker in one C# file",
            _ => "Program in one C# file",
        }
    } else if text.contains("Microsoft.NET.Sdk.Web") {
        "ASP.NET Core project"
    } else if text.contains("Microsoft.NET.Sdk.Worker") {
        "Worker project"
    } else {
        "Console project"
    };
    kind.to_string()
}

fn dotnet(root: &Path, tree: &Tree, choice: Option<&str>) -> Option<Project> {
    let projects: Vec<(&str, String)> =
        tree.files.iter().map(String::as_str).filter(|f| is_project_file(f)).map(|f| (f, read(root, f).unwrap_or_default())).collect();
    let is_host = |t: &str| t.contains("Aspire.AppHost.Sdk") || t.contains("<IsAspireHost>true</IsAspireHost>");
    let runnable = |t: &str| {
        !is_host(t)
            && !t.contains("<IsTestProject>true</IsTestProject>")
            && !t.contains("Microsoft.NET.Test.Sdk")
            && (t.contains("Microsoft.NET.Sdk.Web") || t.contains("Microsoft.NET.Sdk.Worker") || t.contains("<OutputType>Exe</OutputType>"))
    };
    let top: Vec<&str> = tree.top_files().collect();

    // A solution at the top lists the projects that make up the app; others in the folder (samples,
    // tools) aren't part of it. Its list only counts when the walk reached what it lists.
    let solutions: Vec<(&str, Vec<String>)> = top
        .iter()
        .copied()
        .filter(|f| {
            let lower = f.to_ascii_lowercase();
            lower.ends_with(".sln") || lower.ends_with(".slnx")
        })
        .map(|f| (f, solution_projects(&read(root, f).unwrap_or_default())))
        .collect();
    let members: Vec<&String> = solutions.iter().flat_map(|(_, m)| m).collect();
    let membership = projects.iter().any(|(f, _)| members.iter().any(|m| m.eq_ignore_ascii_case(f)));
    let listed = |f: &str| !membership || members.iter().any(|m| m.eq_ignore_ascii_case(f));

    // The apps to choose from: a project at the top, then ones that serve web requests, then the rest.
    let mut runs: Vec<(&str, &str, bool)> = projects.iter().filter(|(f, t)| listed(f) && runnable(t)).map(|(f, t)| (*f, t.as_str(), false)).collect();
    runs.sort_by_key(|(f, t, _)| {
        if !f.contains('/') {
            0
        } else if t.contains("Microsoft.NET.Sdk.Web") {
            1
        } else {
            2
        }
    });
    let singles = file_apps(root, "", &top);
    let sdk_of = |t: &str| directives(t, "sdk").first().map(|s| s.split('@').next().unwrap_or(s).trim().to_string()).unwrap_or_default();
    let mut file_runs: Vec<(&str, &str, bool)> =
        singles.iter().filter(|(_, t)| !sdk_of(t).starts_with("Aspire.AppHost.Sdk")).map(|(f, t)| (f.as_str(), t.as_str(), true)).collect();
    file_runs.sort_by_key(|(_, t, _)| !sdk_of(t).eq_ignore_ascii_case("Microsoft.NET.Sdk.Web"));
    // A folder whose own manifest is a project or solution leads with its projects; one with only
    // C# files at the top leads with those.
    let mut apps = if top.iter().any(|f| is_project_file(f)) || !solutions.is_empty() {
        runs.into_iter().chain(file_runs).collect::<Vec<_>>()
    } else {
        file_runs.into_iter().chain(runs).collect()
    };
    apps.truncate(24);
    let host = projects
        .iter()
        .find(|(_, t)| is_host(t))
        .map(|(f, _)| f.to_string())
        .or_else(|| singles.iter().find(|(_, t)| sdk_of(t).starts_with("Aspire.AppHost.Sdk")).map(|(f, _)| f.clone()));
    let picked = choice.and_then(|c| apps.iter().position(|(f, ..)| *f == c));
    let (file, text, file_based) = *apps.get(picked.unwrap_or(0))?;

    let stem = file.rsplit('/').next().unwrap_or(file);
    let stem = stem.rsplit_once('.').map(|(s, _)| s).unwrap_or(stem);
    let sdk = if file_based { sdk_of(text) } else { String::new() };
    let (web, worker) = if file_based {
        (sdk.eq_ignore_ascii_case("Microsoft.NET.Sdk.Web"), sdk.eq_ignore_ascii_case("Microsoft.NET.Sdk.Worker"))
    } else {
        (text.contains("Microsoft.NET.Sdk.Web"), text.contains("Sdk.Worker"))
    };
    let property = |name: &str| if file_based { directive_property(text, name) } else { xml_tag(text, name) };
    let frameworks = property("TargetFramework").or_else(|| property("TargetFrameworks")).unwrap_or_default();
    let version = frameworks
        .split(';')
        .filter_map(|tf| tf.trim().strip_prefix("net").and_then(numbers))
        .filter(|v| v.0 >= 5)
        .max()
        .map(|(major, minor, _)| fact(format!("{major}.{minor}"), Some(file)))
        .unwrap_or_else(|| fact("10.0", None));
    let assembly = property("AssemblyName").unwrap_or_else(|| stem.to_string());

    let mut restore_inputs: Vec<String> = Vec::new();
    for extra in ["global.json", "nuget.config", "NuGet.config", "NuGet.Config", "Directory.Build.props", "Directory.Packages.props", "Directory.Build.targets"]
    {
        if exists(root, extra) {
            restore_inputs.push(extra.to_string());
        }
    }
    restore_inputs.push(file.to_string());
    // Every project the app references, and the ones those reference, so restoring finds them all.
    let resolve = |from: &str, reference: &str| -> Option<String> {
        let dir = from.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let joined = normalize(&if dir.is_empty() { reference.to_string() } else { format!("{dir}/{reference}") })?;
        projects
            .iter()
            .map(|(f, _)| *f)
            .find(|f| f.eq_ignore_ascii_case(&joined) || f.rsplit_once('/').is_some_and(|(d, _)| d.eq_ignore_ascii_case(&joined)))
            .map(str::to_string)
    };
    let first: Vec<String> =
        if file_based { directives(text, "project").iter().map(|r| r.trim_matches('"').replace('\\', "/")).collect() } else { project_references(text) };
    let mut referenced: Vec<String> = Vec::new();
    for found in first.iter().filter_map(|r| resolve(file, r)) {
        if !referenced.contains(&found) {
            referenced.push(found);
        }
    }
    let mut at = 0;
    while at < referenced.len() {
        let from = referenced[at].clone();
        let text = projects.iter().find(|(f, _)| *f == from).map(|(_, t)| t.as_str()).unwrap_or_default();
        for r in project_references(text) {
            if let Some(found) = resolve(&from, &r).filter(|f| !referenced.contains(f) && f != file) {
                referenced.push(found);
            }
        }
        at += 1;
    }
    for r in referenced {
        if !restore_inputs.contains(&r) {
            restore_inputs.push(r);
        }
    }

    let mut project = Project::new(
        Stack::Dotnet,
        App::Dotnet(DotnetApp { project: file.to_string(), assembly: assembly.clone(), web, file_based, restore_inputs }),
        version,
        fact("dotnet", Some(file)),
    );
    project.framework = Some(if web { "ASP.NET Core" } else { "Worker" });
    if file_based {
        project.says(file, "runs on its own, without a project file");
    }
    project.says(
        file,
        if web {
            "uses Microsoft.NET.Sdk.Web".to_string()
        } else if worker {
            "uses Microsoft.NET.Sdk.Worker".to_string()
        } else {
            "builds a program".to_string()
        },
    );
    if project.version.from.is_some() {
        project.says(file, format!("targets {}", frameworks.split(';').next().unwrap_or("")));
    }
    for (solution, listed) in &solutions {
        if membership && !listed.is_empty() {
            project.says(solution, format!("lists {} project{}", listed.len(), if listed.len() == 1 { "" } else { "s" }));
        }
    }
    if exists(root, "global.json") {
        project.says("global.json", "pins the SDK");
    }
    project.entry = Some(fact(format!("dotnet {assembly}.dll"), Some(file)));
    if web {
        project.port = Some(fact("8080", None));
    }
    if let Some(h) = host {
        project.notes.push(format!("{h} is an Aspire AppHost. To run the whole app, publish it from Deploy; this image holds {stem} alone."));
    }
    if file_based && directive_property(text, "PublishAot").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        project.notes.push(format!("{file} turns on native AOT. The image runs it on the .NET runtime instead; change the Dockerfile to publish it natively."));
    }
    if apps.len() > 1 {
        let why = if picked.is_some() {
            format!("is the one you chose of {} apps", apps.len())
        } else {
            format!("is one of {} apps; Quayside picked it because it {}", apps.len(), if web { "serves web requests" } else { "runs" })
        };
        project.says(file, why);
        project.apps = apps.iter().map(|(f, t, single)| AppOption { path: f.to_string(), detail: app_detail(t, *single) }).collect();
    }
    Some(project)
}

/// Folds `..` and `.` out of a relative path.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

// ───────────── Java ─────────────

fn java(root: &Path, tree: &Tree) -> Option<Project> {
    let (build, file) = if exists(root, "pom.xml") {
        (JavaBuild::Maven, "pom.xml")
    } else if exists(root, "build.gradle.kts") {
        (JavaBuild::Gradle { kts: true }, "build.gradle.kts")
    } else {
        (JavaBuild::Gradle { kts: false }, "build.gradle")
    };
    let text = read(root, file)?;
    let spring = text.contains("spring-boot") || text.contains("org.springframework.boot");
    let found = match build {
        JavaBuild::Maven => {
            xml_tag(&text, "java.version").or_else(|| xml_tag(&text, "maven.compiler.release")).or_else(|| xml_tag(&text, "maven.compiler.source"))
        }
        JavaBuild::Gradle { .. } => Regex::new(r"(?:JavaLanguageVersion\.of\(|VERSION_|(?:source|target)Compatibility\s*=\s*['\x22]?)(\d+)")
            .ok()
            .and_then(|re| re.captures(&text))
            .map(|c| c[1].to_string()),
    };
    let version = match found.as_deref().and_then(numbers) {
        Some((1, minor, _)) if minor >= 8 => fact(minor.to_string(), Some(file)),
        Some((major, _, _)) if major >= 8 => fact(major.to_string(), Some(file)),
        _ => fact("21", None),
    };
    let tool = match build {
        JavaBuild::Maven => "Maven",
        JavaBuild::Gradle { .. } => "Gradle",
    };
    let multi_module = match build {
        JavaBuild::Maven => text.contains("<modules>"),
        JavaBuild::Gradle { .. } => ["settings.gradle", "settings.gradle.kts"]
            .iter()
            .filter_map(|f| read(root, f))
            .any(|t| t.contains("include(") || t.contains("include '") || t.contains("include \"")),
    };
    let inputs: Vec<String> = if multi_module {
        Vec::new()
    } else {
        ["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", "gradle.properties", "gradle/libs.versions.toml"]
            .into_iter()
            .filter(|f| exists(root, f))
            .map(str::to_string)
            .collect()
    };
    let mut project = Project::new(Stack::Java, App::Java(JavaApp { build, spring, inputs }), version, fact(tool, Some(file)));
    if multi_module {
        project.says(file, "builds several modules");
    }
    if spring {
        project.framework = Some("Spring Boot");
        project.says(file, "uses Spring Boot");
    }
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("targets Java {}", project.version.value));
    }
    project.entry = Some(fact("java -jar app.jar", Some(file)));
    static SERVER_PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*server\.port\s*[=:]\s*(\d{2,5})").expect("server.port pattern"));
    static SERVER_PORT_YAML: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^server:\s*\n(?:\s+.*\n)*?\s+port:\s*(\d{2,5})").expect("server port pattern"));
    let mut port = 8080u16;
    let mut port_from = None;
    for props in ["src/main/resources/application.properties", "src/main/resources/application.yml", "src/main/resources/application.yaml"] {
        if !tree.has(props) {
            continue;
        }
        let text = read(root, props).unwrap_or_default();
        let found = SERVER_PORT.captures(&text).or_else(|| SERVER_PORT_YAML.captures(&text)).and_then(|c| c[1].parse().ok());
        if let Some(p) = found {
            port = p;
            port_from = Some(props);
            project.says(props, format!("sets server.port to {p}"));
            break;
        }
    }
    if spring || port_from.is_some() {
        project.port = Some(fact(port.to_string(), port_from));
    }
    if tree.has("mvnw") || tree.has("gradlew") {
        project.notes.push(format!(
            "The build uses the official {tool} image rather than the wrapper in the folder, so Windows line endings in the wrapper script can't break it."
        ));
    }
    Some(project)
}

// ───────────── Rust ─────────────

fn rust(root: &Path) -> Option<Project> {
    let text = read(root, "Cargo.toml")?;
    let package = toml_section(&text, "package")?;
    let name = toml_string(package, "name")?;
    let binary = Regex::new(r#"(?ms)^\[\[bin\]\]\s*\n(?:[^\[]*?\n)?\s*name\s*=\s*"([^"]+)""#)
        .ok()
        .and_then(|re| re.captures(&text))
        .map(|c| c[1].to_string())
        .unwrap_or_else(|| name.clone());
    let toolchain = read(root, "rust-toolchain.toml")
        .and_then(|t| toml_section(&t, "toolchain").and_then(|s| toml_string(s, "channel")))
        .or_else(|| read(root, "rust-toolchain").map(|t| t.trim().to_string()))
        .filter(|c| numbers(c).is_some());
    let msrv = toml_string(package, "rust-version");
    let version = match (&toolchain, &msrv) {
        (Some(t), _) => fact(t.clone(), Some(if exists(root, "rust-toolchain.toml") { "rust-toolchain.toml" } else { "rust-toolchain" })),
        (None, Some(m)) => fact(format!("{m} or newer"), Some("Cargo.toml")),
        _ => fact("1", None),
    };
    let mut project = Project::new(
        Stack::Rust,
        App::Rust(RustApp { binary: binary.clone(), locked: exists(root, "Cargo.lock"), toolchain: toolchain.clone() }),
        version,
        fact("Cargo", Some("Cargo.toml")),
    );
    project.says("Cargo.toml", format!("builds {binary}"));
    if let Some(m) = &msrv {
        project.says("Cargo.toml", format!("needs Rust {m} or newer"));
    }
    for (dep, label) in [("axum", "axum"), ("actix-web", "Actix Web"), ("rocket", "Rocket"), ("warp", "warp"), ("poem", "Poem")] {
        if Regex::new(&format!(r"(?m)^{dep}\s*=")).is_ok_and(|re| re.is_match(&text)) {
            project.framework = Some(label);
            project.says("Cargo.toml", format!("depends on {dep}"));
            break;
        }
    }
    project.entry = Some(fact(format!("/usr/local/bin/{binary}"), Some("Cargo.toml")));
    let main = read(root, "src/main.rs").unwrap_or_default();
    let found = Regex::new(r#"(?:0\.0\.0\.0|127\.0\.0\.1|localhost|\[::\])?:(\d{2,5})["']"#)
        .ok()
        .and_then(|re| re.captures(&main))
        .and_then(|c| c[1].parse::<u16>().ok());
    if main.contains("127.0.0.1:") || main.contains("\"localhost:") {
        project.notes.push("src/main.rs listens on localhost, which can't be reached from outside the container. Bind 0.0.0.0 instead.".into());
    }
    if let Some(p) = found {
        project.says("src/main.rs", format!("listens on port {p}"));
    }
    if found.is_some() || project.framework.is_some() {
        project.port = Some(fact(found.unwrap_or(8080).to_string(), found.map(|_| "src/main.rs")));
    }
    Some(project)
}

// ───────────── PHP ─────────────

const PHPS: [(u32, u32); 5] = [(8, 4), (8, 3), (8, 2), (8, 1), (8, 5)];

fn php(root: &Path, tree: &Tree) -> Option<Project> {
    let composer = json(root, "composer.json")?;
    let require = |name: &str| composer.pointer(&format!("/require/{}", name.replace('/', "~1"))).and_then(Value::as_str).map(str::to_string);
    let version = require("php")
        .and_then(|range| PHPS.iter().find(|(ma, mi)| allows(&range, *ma, Some(*mi))).map(|(ma, mi)| fact(format!("{ma}.{mi}"), Some("composer.json"))))
        .unwrap_or_else(|| fact("8.4", None));
    let laravel = require("laravel/framework").is_some();
    let symfony = require("symfony/framework-bundle").is_some();
    let docroot = if laravel || symfony || tree.has("public/index.php") { Some("public".to_string()) } else { None };
    let mut project = Project::new(
        Stack::Php,
        App::Php(PhpApp { docroot: docroot.clone(), composer: true, lock: exists(root, "composer.lock") }),
        version,
        fact("Composer", Some(if exists(root, "composer.lock") { "composer.lock" } else { "composer.json" })),
    );
    if laravel {
        project.framework = Some("Laravel");
        project.says("composer.json", "requires laravel/framework");
        project.notes.push("Laravel reads APP_KEY and its other settings from .env, which compose.yaml passes to the container.".into());
    } else if symfony {
        project.framework = Some("Symfony");
        project.says("composer.json", "requires symfony/framework-bundle");
    }
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("requires PHP {}", require("php").unwrap_or_default()));
    }
    if !exists(root, "composer.lock") {
        project.notes.push("There's no composer.lock, so the build resolves packages again and can get newer ones than you tested with.".into());
    }
    project.entry = Some(fact(format!("Apache serving {}", docroot.as_deref().map(|d| format!("{d}/")).unwrap_or_else(|| "the app folder".into())), None));
    project.port = Some(fact("8080", None));
    if exists(root, "package.json") && laravel {
        project.notes.push("Laravel's front end builds with npm; build it before the image, or add a Node.js stage.".into());
    }
    Some(project)
}

// ───────────── Ruby ─────────────

fn ruby(root: &Path, tree: &Tree) -> Option<Project> {
    let gemfile = read(root, "Gemfile")?;
    let lock = read(root, "Gemfile.lock");
    let gem = |name: &str| {
        Regex::new(&format!(r#"(?m)^\s*gem\s+['"]{name}['"]"#)).is_ok_and(|re| re.is_match(&gemfile))
            || lock.as_deref().is_some_and(|l| l.lines().any(|line| line.trim_start().starts_with(&format!("{name} ("))))
    };
    let version = read(root, ".ruby-version")
        .and_then(|t| numbers(t.lines().next().unwrap_or("").trim().trim_start_matches("ruby-")))
        .map(|(major, minor, _)| fact(format!("{major}.{minor}"), Some(".ruby-version")))
        .or_else(|| Regex::new(r#"(?m)^\s*ruby\s+['"](\d+\.\d+)"#).ok()?.captures(&gemfile).map(|c| fact(c[1].to_string(), Some("Gemfile"))))
        .unwrap_or_else(|| fact("3.4", None));
    let rails = gem("rails") && exists(root, "config/application.rb");
    let rack = !rails && exists(root, "config.ru");
    let kind = if rails {
        RubyKind::Rails
    } else if rack {
        RubyKind::Rack
    } else {
        RubyKind::Script
    };
    let mut runtime_packages = Vec::new();
    let mut build_packages = vec!["build-essential", "git", "pkg-config"];
    if gem("pg") {
        runtime_packages.push("libpq5");
        build_packages.push("libpq-dev");
    }
    if gem("mysql2") {
        runtime_packages.push("default-mysql-client");
        build_packages.push("default-libmysqlclient-dev");
    }
    if gem("psych") || rails {
        build_packages.push("libyaml-dev");
    }
    let script = ["app.rb", "main.rb", "server.rb"].into_iter().find(|f| exists(root, f));
    let run: Vec<String> = match kind {
        RubyKind::Rails => ["bundle", "exec", "rails", "server", "-b", "0.0.0.0", "-p", "3000"].iter().map(|s| s.to_string()).collect(),
        RubyKind::Rack => ["bundle", "exec", "rackup", "--host", "0.0.0.0", "--port", "9292"].iter().map(|s| s.to_string()).collect(),
        RubyKind::Script => vec!["bundle".into(), "exec".into(), "ruby".into(), script.unwrap_or("app.rb").to_string()],
    };
    let assets = rails && (tree.has_dir("app/assets") || tree.has_dir("app/javascript"));
    let mut project = Project::new(
        Stack::Ruby,
        App::Ruby(RubyApp { kind, lock: lock.is_some(), assets, runtime_packages, build_packages, run: run.clone() }),
        version,
        fact("Bundler", Some(if lock.is_some() { "Gemfile.lock" } else { "Gemfile" })),
    );
    if rails {
        project.framework = Some("Rails");
        project.says("Gemfile", "lists rails");
        project.notes.push("Rails needs SECRET_KEY_BASE or RAILS_MASTER_KEY in production. Put it in .env, which compose.yaml passes to the container.".into());
    } else if rack {
        project.says("config.ru", "starts a Rack app");
    }
    if let Some(from) = project.version.from.clone() {
        project.says(&from, format!("asks for Ruby {}", project.version.value));
    }
    for (name, pkg) in [("pg", "libpq5"), ("mysql2", "default-mysql-client")] {
        if gem(name) {
            project.says("Gemfile", format!("lists {name}, which needs {pkg} at run time"));
        }
    }
    project.entry = Some(fact(
        run.join(" "),
        Some(match kind {
            RubyKind::Rails => "config/application.rb",
            RubyKind::Rack => "config.ru",
            RubyKind::Script => script.unwrap_or("Gemfile"),
        }),
    ));
    if kind != RubyKind::Script || gem("sinatra") {
        project.port = Some(fact(
            if kind == RubyKind::Rack {
                "9292"
            } else if kind == RubyKind::Rails {
                "3000"
            } else {
                "4567"
            },
            None,
        ));
    }
    if kind == RubyKind::Script && gem("sinatra") {
        project.framework = Some("Sinatra");
        project.says("Gemfile", "lists sinatra");
        if let App::Ruby(app) = &mut project.app {
            app.run = vec!["bundle".into(), "exec".into(), "ruby".into(), script.unwrap_or("app.rb").into(), "-o".into(), "0.0.0.0".into()];
            project.entry = Some(fact(app.run.join(" "), script));
        }
    }
    Some(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ranges_in_npm_composer_and_pep_440() {
        assert!(allows(">=20", 24, None));
        assert!(!allows(">=20 <22", 22, None));
        assert!(allows("^20.11", 20, None));
        assert!(!allows("^20.11", 22, None));
        assert!(allows("18.x || 20.x", 20, None));
        assert!(!allows("18.x || 20.x", 22, None));
        assert!(allows(">=22.11", 22, None), "some 22 release satisfies it");
        assert!(allows("~22.3", 22, None));
        assert!(allows("^8.2", 8, Some(4)));
        assert!(!allows("~8.2.0", 8, Some(3)));
        assert!(allows(">=3.9,<3.13", 3, Some(12)));
        assert!(!allows(">=3.9,<3.13", 3, Some(13)));
        assert!(allows("~=3.11", 3, Some(13)));
        assert!(!allows("~=3.11.2", 3, Some(12)));
        assert!(allows("^3.10", 3, Some(13)));
        assert!(allows("*", 3, Some(13)));
        assert!(allows("8.2.*", 8, Some(2)));
        assert!(!allows("8.2.*", 8, Some(3)));
    }

    #[test]
    fn reads_the_toml_quayside_needs() {
        let text = "[project]\nname = \"shop\"\nrequires-python = \">=3.11\" # comment\ndependencies = [\n  \"fastapi>=0.115\",\n  'uvicorn[standard]',\n]\n\n[tool.poetry.dependencies]\npython = \"^3.12\"\nflask = \"^3\"\n\n[[tool.uv.index]]\nurl = \"x\"\n";
        let project = toml_section(text, "project").unwrap();
        assert_eq!(toml_string(project, "requires-python").as_deref(), Some(">=3.11"));
        assert_eq!(toml_array(project, "dependencies"), ["fastapi>=0.115", "uvicorn[standard]"]);
        assert_eq!(toml_keys(toml_section(text, "tool.poetry.dependencies").unwrap()), ["python", "flask"]);
        assert!(toml_section(text, "missing").is_none());
        assert_eq!(py_name("Django_REST.framework>=3"), "django-rest-framework");
    }

    #[test]
    fn csharp_files_that_run_on_their_own() {
        assert!(runs_on_its_own("#!/usr/bin/env dotnet\nnamespace X;\n"));
        assert!(runs_on_its_own("#:package Humanizer@2.14.1\n"));
        assert!(runs_on_its_own("/* a\n   b */\nusing static System.Math;\nusing var http = new HttpClient();\n"));
        assert!(runs_on_its_own("namespace Tools;\n\nclass Program\n{\n    static async Task<int> Main(string[] args) => 0;\n}\n"));
        assert!(!runs_on_its_own("using System;\n\n[assembly: CLSCompliant(true)]\n"));
        assert!(!runs_on_its_own("// Only a comment\nglobal using System.Linq;\n"));
        assert!(!runs_on_its_own("public sealed record Order(int Id);\n"));
        assert_eq!(directive_property("#:property TargetFramework=net11.0\n#:property PublishAot false\n", "PublishAot").as_deref(), Some("false"));
        assert_eq!(directive_property("#:property TargetFramework=net11.0\n", "targetframework").as_deref(), Some("net11.0"));
    }

    #[test]
    fn projects_a_solution_lists() {
        let sln = "Microsoft Visual Studio Solution File, Format Version 12.00\nProject(\"{2150E333-8FDC-42A3-9474-1A3956D46DE8}\") = \"src\", \"src\", \"{1}\"\nEndProject\nProject(\"{FAE04EC0-301F-11D3-BF4B-00C04F79EFBC}\") = \"Api\", \"src\\Api\\Api.csproj\", \"{2}\"\nEndProject\nProject(\"{F2A71F9B-5D33-465A-A702-920D77279786}\") = \"Jobs\", \"src\\Jobs\\..\\Jobs\\Jobs.fsproj\", \"{3}\"\nEndProject\n";
        assert_eq!(solution_projects(sln), ["src/Api/Api.csproj", "src/Jobs/Jobs.fsproj"]);
        let slnx = "<Solution>\n  <Project Type=\"Classic C#\" Path=\"Api/Api.csproj\" />\n  <Folder Name=\"/docs/\" />\n</Solution>\n";
        assert_eq!(solution_projects(slnx), ["Api/Api.csproj"]);
    }

    #[test]
    fn listen_calls_and_loopback_binds() {
        assert_eq!(port_in("app.listen(8081, () => {})"), (Some(8081), false));
        assert_eq!(port_in("const port = process.env.PORT || 4000;"), (Some(4000), false));
        assert_eq!(port_in("server.listen({ port: 3001, host: '0.0.0.0' })"), (Some(3001), false));
        assert_eq!(port_in("app.listen(3000, 'localhost')"), (Some(3000), true));
        assert_eq!(port_in("console.log('hello')"), (None, false));
    }
}
