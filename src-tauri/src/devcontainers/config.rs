//! What a devcontainer.json says, for the page: where the image comes from, its features, forwarded
//! ports, lifecycle commands and who you are inside it. Quayside only reads the file; building from
//! it is the Dev Container CLI's job (`tool.rs`).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use super::{
    jsonc::{self, Problem},
    paths,
};

/// The most of a devcontainer.json Quayside reads; real ones are a few kilobytes.
const MAX_BYTES: u64 = 1 << 20;
/// How far up a folder Quayside looks for its git repository.
const MAX_DEPTH: usize = 32;

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DevConfig {
    pub name: Option<String>,
    pub source: Source,
    pub features: Vec<Feature>,
    pub forward_ports: Vec<ForwardPort>,
    /// `appPort`: published on this computer like `-p`, rather than forwarded by VS Code.
    pub app_ports: Vec<String>,
    pub lifecycle: Vec<Lifecycle>,
    pub remote_user: Option<String>,
    pub container_user: Option<String>,
    /// `workspaceFolder` as written, with the folder's own variables filled in.
    pub workspace_folder: Option<String>,
    /// `customizations.vscode.extensions`.
    pub extensions: Vec<String>,
    pub shutdown_action: Option<String>,
    pub run_args: Vec<String>,
    pub mounts: Vec<String>,
    /// Names of `containerEnv` and `remoteEnv` variables. Their values can be secrets, so they're never kept.
    pub env: Vec<String>,
    pub host_requirements: Vec<Requirement>,
}

/// Where the container's image comes from.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Source {
    Image {
        image: String,
    },
    Dockerfile {
        dockerfile: String,
        context: String,
        target: Option<String>,
        /// Names of the build arguments; their values can be secrets.
        args: Vec<String>,
    },
    Compose {
        files: Vec<String>,
        service: Option<String>,
        run_services: Vec<String>,
    },
    /// It names no image, Dockerfile or Compose file.
    #[default]
    None,
}

impl Source {
    pub fn is_compose(&self) -> bool {
        matches!(self, Source::Compose { .. })
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Feature {
    /// `ghcr.io/devcontainers/features/node:1`
    pub id: String,
    pub options: Vec<Setting>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ForwardPort {
    pub port: u16,
    /// Another service's name, for `"db:5432"` in a Compose dev container.
    pub host: Option<String>,
    /// From `portsAttributes`.
    pub label: Option<String>,
    pub protocol: Option<String>,
}

/// One lifecycle hook and what it runs.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    /// `postCreateCommand`
    pub hook: String,
    /// `initializeCommand` runs on this computer, before the container exists; the rest run in it.
    pub on_host: bool,
    pub commands: Vec<LifecycleCommand>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LifecycleCommand {
    /// The name, when the hook runs several commands side by side.
    pub name: Option<String>,
    pub command: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    pub name: String,
    pub value: String,
}

/// Lifecycle hooks in the order the CLI runs them.
pub const HOOKS: [&str; 6] = ["initializeCommand", "onCreateCommand", "updateContentCommand", "postCreateCommand", "postStartCommand", "postAttachCommand"];

/// What reading a devcontainer.json came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    Config(Box<DevConfig>),
    /// Not valid JSONC; where and why.
    Invalid(Problem),
    /// Not there, or Quayside may not open it (a network share).
    Missing,
    /// There, but unreadable or too large; why.
    Unreadable(String),
}

/// Reads and summarizes the devcontainer.json at `config` for the dev container of `folder`.
pub fn read(config: &str, folder: &str) -> Read {
    if !crate::mounts::may_touch(config) {
        return Read::Missing;
    }
    let path = Path::new(config);
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Read::Missing,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
        Err(e) => return Read::Unreadable(format!("Quayside couldn't read it: {e}")),
    };
    if meta.len() > MAX_BYTES {
        return Read::Unreadable(format!("It's {} KB; Quayside reads devcontainer.json files up to 1 MB.", meta.len() / 1024));
    }
    match std::fs::read(path) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes), config, folder),
        Err(e) => Read::Unreadable(format!("Quayside couldn't read it: {e}")),
    }
}

/// `read`, now, with every file a rebuild builds from and the SHA-256 of what was read: the
/// devcontainer.json, the Dockerfile and Compose files it names with each file those read (env
/// files, `extends`, `include`), and its local features' devcontainer-feature.json. A rebuild for an
/// agent checks them again just before the Dev Container CLI reads them, and refuses when any
/// changed (`compose::Inputs::changed`).
pub fn read_checked(config: &str, folder: &str) -> (Read, crate::engine::compose::Inputs) {
    let mut inputs = crate::engine::compose::Inputs::default();
    let path = Path::new(config);
    let bytes = crate::mounts::may_touch(config).then(|| std::fs::read(path).ok()).flatten();
    inputs.add(path, bytes.as_deref());
    let read = match &bytes {
        Some(b) if b.len() as u64 <= MAX_BYTES => parse(&String::from_utf8_lossy(b), config, folder),
        _ => read(config, folder),
    };
    if let Read::Config(c) = &read {
        match &c.source {
            Source::Dockerfile { dockerfile, .. } => add_input(&mut inputs, dockerfile),
            Source::Compose { files, .. } => {
                for file in files {
                    add_input(&mut inputs, file);
                    if crate::mounts::may_touch(file) {
                        let (_, read) = crate::engine::compose::recorded(|| crate::engine::compose::load_lenient(Path::new(file)));
                        inputs.extend(read);
                    }
                }
            }
            _ => {}
        }
        for feature in c.features.iter().filter(|f| f.id.starts_with("./") || f.id.starts_with("../")) {
            add_input(&mut inputs, &paths::join(&paths::parent(config), &[feature.id.as_str(), "devcontainer-feature.json"]));
        }
    }
    (read, inputs)
}

/// Notes a file a rebuild reads, with its hash, or as missing.
fn add_input(inputs: &mut crate::engine::compose::Inputs, file: &str) {
    if crate::mounts::may_touch(file) {
        let path = Path::new(file);
        inputs.add(path, std::fs::read(path).ok().as_deref());
    }
}

/// Summarizes a devcontainer.json's text. Relative paths in it are from the file's own folder.
pub fn parse(text: &str, config: &str, folder: &str) -> Read {
    match jsonc::parse(text) {
        Ok(Value::Object(map)) => Read::Config(Box::new(summarize(&map, config, folder))),
        Ok(_) => Read::Invalid(Problem { message: "A devcontainer.json holds one object, in { }.".into(), line: 1, column: 1, excerpt: Vec::new() }),
        Err(problem) => Read::Invalid(problem),
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn texts(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(items)) => items.iter().filter_map(|i| text(Some(i))).collect(),
        Some(single) => text(Some(single)).into_iter().collect(),
        None => Vec::new(),
    }
}

/// An array command as a person would type it.
fn command_line(parts: &[Value]) -> String {
    parts
        .iter()
        .filter_map(|p| text(Some(p)))
        .map(|p| if p.contains(char::is_whitespace) || p.is_empty() { format!("\"{}\"", p.replace('"', "\\\"")) } else { p })
        .collect::<Vec<_>>()
        .join(" ")
}

fn commands(v: &Value) -> Vec<LifecycleCommand> {
    match v {
        Value::String(s) if !s.trim().is_empty() => vec![LifecycleCommand { name: None, command: s.trim().to_string() }],
        Value::Array(parts) if !parts.is_empty() => vec![LifecycleCommand { name: None, command: command_line(parts) }],
        Value::Object(named) => named
            .iter()
            .filter_map(|(name, c)| {
                let command = match c {
                    Value::Array(parts) => command_line(parts),
                    other => text(Some(other))?,
                };
                (!command.is_empty()).then(|| LifecycleCommand { name: Some(name.clone()), command })
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Fills in the variables that only need the folder: `${localWorkspaceFolder}` and its basename.
/// Others (`${localEnv:…}`, `${containerEnv:…}`) are left as written; they aren't Quayside's to read.
pub fn fill(value: &str, folder: &str) -> String {
    value.replace("${localWorkspaceFolderBasename}", paths::basename(folder)).replace("${localWorkspaceFolder}", folder)
}

/// A path the file gives, from the file's own folder.
fn resolve(config: &str, relative: &str, folder: &str) -> String {
    let relative = fill(relative, folder);
    if paths::is_absolute(&relative) {
        return paths::tidy(&relative);
    }
    paths::join(&paths::parent(config), &[&relative])
}

fn summarize(map: &Map<String, Value>, config: &str, folder: &str) -> DevConfig {
    let get = |key: &str| map.get(key);
    let build = get("build").and_then(Value::as_object);
    let dockerfile = build.and_then(|b| text(b.get("dockerfile")).or_else(|| text(b.get("dockerFile")))).or_else(|| text(get("dockerFile")));
    let source = if let Some(files) = get("dockerComposeFile").map(|v| texts(Some(v))).filter(|f| !f.is_empty()) {
        Source::Compose {
            files: files.iter().map(|f| resolve(config, f, folder)).collect(),
            service: text(get("service")),
            run_services: texts(get("runServices")),
        }
    } else if let Some(dockerfile) = dockerfile {
        let context = build.and_then(|b| text(b.get("context"))).or_else(|| text(get("context"))).unwrap_or_else(|| ".".into());
        Source::Dockerfile {
            dockerfile: resolve(config, &dockerfile, folder),
            context: resolve(config, &context, folder),
            target: build.and_then(|b| text(b.get("target"))),
            args: build.and_then(|b| b.get("args")).and_then(Value::as_object).map(|a| a.keys().cloned().collect()).unwrap_or_default(),
        }
    } else if let Some(image) = text(get("image")) {
        Source::Image { image: fill(&image, folder) }
    } else {
        Source::None
    };

    let features = get("features")
        .and_then(Value::as_object)
        .map(|f| {
            f.iter()
                .filter(|(_, v)| !matches!(v, Value::Bool(false)))
                .map(|(id, v)| Feature {
                    id: id.clone(),
                    options: match v {
                        Value::Object(o) => o.iter().filter_map(|(name, value)| Some(Setting { name: name.clone(), value: text(Some(value))? })).collect(),
                        Value::String(s) if !s.is_empty() => vec![Setting { name: "version".into(), value: s.clone() }],
                        _ => Vec::new(),
                    },
                })
                .collect()
        })
        .unwrap_or_default();

    let attributes = get("portsAttributes").and_then(Value::as_object);
    let forward_ports = get("forwardPorts")
        .and_then(Value::as_array)
        .map(|ports| {
            ports
                .iter()
                .filter_map(|p| {
                    let raw = text(Some(p))?;
                    let (host, port) = match raw.rsplit_once(':') {
                        Some((host, port)) => (Some(host.to_string()), port),
                        None => (None, raw.as_str()),
                    };
                    let port: u16 = port.trim().parse().ok()?;
                    let attrs = attributes.and_then(|a| a.get(&raw).or_else(|| a.get(&port.to_string()))).and_then(Value::as_object);
                    Some(ForwardPort { port, host, label: attrs.and_then(|a| text(a.get("label"))), protocol: attrs.and_then(|a| text(a.get("protocol"))) })
                })
                .collect()
        })
        .unwrap_or_default();

    let lifecycle = HOOKS
        .iter()
        .filter_map(|hook| {
            let commands = commands(get(hook)?);
            (!commands.is_empty()).then(|| Lifecycle { hook: hook.to_string(), on_host: *hook == "initializeCommand", commands })
        })
        .collect();

    let mounts = get("mounts")
        .and_then(Value::as_array)
        .map(|m| {
            m.iter()
                .filter_map(|mount| match mount {
                    Value::String(s) => Some(fill(s, folder)),
                    Value::Object(o) => {
                        let part = |k: &str| text(o.get(k)).map(|v| format!("{k}={}", fill(&v, folder)));
                        let parts: Vec<String> = ["type", "source", "target"].iter().filter_map(|k| part(k)).collect();
                        (!parts.is_empty()).then(|| parts.join(","))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let mut env: Vec<String> = ["containerEnv", "remoteEnv"].iter().filter_map(|k| get(k).and_then(Value::as_object)).flat_map(|o| o.keys().cloned()).collect();
    env.sort();
    env.dedup();

    let requirements = get("hostRequirements").and_then(Value::as_object);
    let host_requirements = ["cpus", "memory", "storage", "gpu"]
        .iter()
        .filter_map(|name| {
            let value = requirements?.get(*name)?;
            let value = match value {
                Value::Object(o) => o.iter().filter_map(|(k, v)| text(Some(v)).map(|v| format!("{k} {v}"))).collect::<Vec<_>>().join(", "),
                other => text(Some(other))?,
            };
            (!value.is_empty()).then(|| Requirement { name: name.to_string(), value })
        })
        .collect();

    DevConfig {
        name: text(get("name")).map(|n| fill(&n, folder)),
        source,
        features,
        forward_ports,
        app_ports: texts(get("appPort")),
        lifecycle,
        remote_user: text(get("remoteUser")),
        container_user: text(get("containerUser")),
        workspace_folder: text(get("workspaceFolder")).map(|w| fill(&w, folder)),
        extensions: map.get("customizations").and_then(|c| c.get("vscode")).and_then(|v| v.get("extensions")).map(|e| texts(Some(e))).unwrap_or_default(),
        shutdown_action: text(get("shutdownAction")),
        run_args: texts(get("runArgs")),
        mounts,
        env,
        host_requirements,
    }
}

/// The folder VS Code and the CLI open in the container: `workspaceFolder` when the file sets it,
/// `/` for Compose, and otherwise `/workspaces/<name>`, where the name is the git repository's
/// folder the dev container's folder is in (they mount the whole repository), then the path inside it.
pub fn workspace_folder(config: Option<&DevConfig>, folder: &str) -> String {
    if let Some(set) = config.and_then(|c| c.workspace_folder.clone()) {
        return set;
    }
    if config.is_some_and(|c| c.source.is_compose()) {
        return "/".into();
    }
    // `..` and doubled separators go first, so the folder and the repository it's in line up.
    let folder = paths::tidy(folder);
    match git_root(&folder).and_then(|root| inside(&root, &folder).map(|path| (root, path))) {
        Some((root, path)) if !paths::basename(&root).is_empty() => format!("/workspaces/{}/{path}", paths::basename(&root)),
        _ => format!("/workspaces/{}", paths::basename(&folder)),
    }
}

/// `folder`'s path below `root`, with `/` between its parts, or `None` when it isn't below it.
fn inside(root: &str, folder: &str) -> Option<String> {
    let head = folder.get(..root.len())?;
    let rest = folder.get(root.len()..)?;
    let boundary = root.ends_with(['\\', '/']) || rest.starts_with(['\\', '/']);
    let path = rest.trim_start_matches(['\\', '/']);
    (paths::same(head, root) && boundary && !path.is_empty()).then(|| path.replace('\\', "/"))
}

/// The nearest folder at or above `folder` with a `.git` in it.
fn git_root(folder: &str) -> Option<String> {
    if !crate::mounts::may_touch(folder) {
        return None;
    }
    let mut at = Some(Path::new(folder));
    for _ in 0..MAX_DEPTH {
        let dir = at?;
        if dir.join(".git").exists() {
            return Some(dir.to_string_lossy().into_owned());
        }
        at = dir.parent();
    }
    None
}

/// The devcontainer.json files a folder has, the way VS Code looks for them:
/// `.devcontainer/devcontainer.json`, `.devcontainer.json`, then `.devcontainer/<name>/devcontainer.json`.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    let dot = folder.join(".devcontainer");
    let mut found: Vec<PathBuf> = [dot.join("devcontainer.json"), folder.join(".devcontainer.json")].into_iter().filter(|p| p.is_file()).collect();
    if let Ok(entries) = std::fs::read_dir(&dot) {
        let mut nested: Vec<PathBuf> = entries.flatten().map(|e| e.path().join("devcontainer.json")).filter(|p| p.is_file()).collect();
        nested.sort();
        found.extend(nested);
    }
    found
}

/// The folder a devcontainer.json belongs to: the one holding `.devcontainer` (or `.devcontainer.json`).
pub fn folder_of(config: &Path) -> Option<PathBuf> {
    let dir = config.parent()?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    if name(config).as_deref() == Some(".devcontainer.json") {
        return Some(dir.to_path_buf());
    }
    if name(dir).as_deref() == Some(".devcontainer") {
        return dir.parent().map(Path::to_path_buf);
    }
    let up = dir.parent()?;
    (name(up).as_deref() == Some(".devcontainer")).then(|| up.parent().map(Path::to_path_buf)).flatten()
}

/// Whether `config` is where VS Code looks first, so opening the folder alone opens it.
pub fn is_default(config: &str, folder: &str) -> bool {
    let tidy = paths::tidy(config);
    [paths::join(folder, &[".devcontainer", "devcontainer.json"]), paths::join(folder, &[".devcontainer.json"])].iter().any(|p| paths::same(p, &tidy))
}

/// What a non-default configuration is called: its folder under `.devcontainer`, such as `python`.
pub fn variant(config: &str, folder: &str) -> Option<String> {
    if is_default(config, folder) {
        return None;
    }
    let tidy = paths::tidy(config);
    let parent = tidy.rsplit_once(['\\', '/'])?.0;
    Some(paths::basename(parent).to_string()).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(".devcontainer"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> DevConfig {
        match parse(text, r"C:\src\shop\.devcontainer\devcontainer.json", r"c:\src\shop") {
            Read::Config(c) => *c,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_image_with_features_ports_and_hooks() {
        let c = summary(include_str!("../../tests/fixtures/devcontainers/node/.devcontainer/devcontainer.json"));
        assert_eq!(c.name.as_deref(), Some("Storefront (Node.js)"));
        assert_eq!(c.source, Source::Image { image: "mcr.microsoft.com/devcontainers/typescript-node:22-bookworm".into() });
        assert_eq!(
            c.features.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["ghcr.io/devcontainers/features/docker-outside-of-docker:1", "ghcr.io/devcontainers/features/github-cli:1"]
        );
        assert_eq!(c.features[0].options, [Setting { name: "moby".into(), value: "false".into() }]);
        assert_eq!(
            c.forward_ports,
            [
                ForwardPort { port: 3000, host: None, label: Some("Storefront".into()), protocol: Some("http".into()) },
                ForwardPort { port: 9229, host: None, label: Some("Node debugger".into()), protocol: None },
            ]
        );
        let hooks: Vec<(&str, bool, Vec<&str>)> =
            c.lifecycle.iter().map(|l| (l.hook.as_str(), l.on_host, l.commands.iter().map(|c| c.command.as_str()).collect())).collect();
        assert_eq!(
            hooks,
            [
                ("initializeCommand", true, vec!["git config --global --get user.email"]),
                ("postCreateCommand", false, vec!["npm ci", "npx playwright install --with-deps chromium"]),
                ("postStartCommand", false, vec!["npm run dev -- --host 0.0.0.0"]),
            ]
        );
        assert_eq!(c.lifecycle[1].commands[0].name.as_deref(), Some("deps"));
        assert_eq!(c.remote_user.as_deref(), Some("node"));
        assert_eq!(c.extensions, ["dbaeumer.vscode-eslint", "esbenp.prettier-vscode"]);
        assert_eq!(c.env, ["NODE_ENV", "NPM_TOKEN"], "names only, never values");
        assert_eq!(c.host_requirements, [Requirement { name: "cpus".into(), value: "4".into() }, Requirement { name: "memory".into(), value: "8gb".into() }]);
    }

    #[test]
    fn a_dockerfile_from_the_files_own_folder() {
        let c = summary(
            r#"{ "build": { "dockerfile": "Dockerfile", "context": "..", "target": "dev", "args": { "PYTHON": "3.13", "TOKEN": "${localEnv:TOKEN}" } } }"#,
        );
        assert_eq!(
            c.source,
            Source::Dockerfile {
                dockerfile: r"C:\src\shop\.devcontainer\Dockerfile".into(),
                context: r"C:\src\shop".into(),
                target: Some("dev".into()),
                args: vec!["PYTHON".into(), "TOKEN".into()]
            }
        );
        let legacy = summary(r#"{ "dockerFile": "../build/Dockerfile.dev" }"#);
        assert_eq!(
            legacy.source,
            Source::Dockerfile {
                dockerfile: r"C:\src\shop\build\Dockerfile.dev".into(),
                context: r"C:\src\shop\.devcontainer".into(),
                target: None,
                args: vec![]
            }
        );
    }

    #[test]
    fn compose_with_its_service_and_named_ports() {
        let c = summary(
            r#"{ "dockerComposeFile": ["../compose.yaml", "compose.dev.yaml"], "service": "app", "runServices": ["app", "db"], "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}", "forwardPorts": ["db:5432", 8080] }"#,
        );
        assert_eq!(
            c.source,
            Source::Compose {
                files: vec![r"C:\src\shop\compose.yaml".into(), r"C:\src\shop\.devcontainer\compose.dev.yaml".into()],
                service: Some("app".into()),
                run_services: vec!["app".into(), "db".into()]
            }
        );
        assert_eq!(c.forward_ports[0], ForwardPort { port: 5432, host: Some("db".into()), label: None, protocol: None });
        assert_eq!(c.workspace_folder.as_deref(), Some("/workspaces/shop"));
        assert_eq!(workspace_folder(Some(&summary(r#"{ "dockerComposeFile": "compose.yaml" }"#)), r"c:\src\shop"), "/");
    }

    #[test]
    fn hook_shapes() {
        let c = summary(
            r#"{ "onCreateCommand": ["bash", "-c", "echo hi there"], "postCreateCommand": { "a": "make", "b": ["npm", "i"] }, "postStartCommand": "" }"#,
        );
        assert_eq!(c.lifecycle.len(), 2, "an empty command isn't a hook");
        assert_eq!(c.lifecycle[0].commands[0].command, "bash -c \"echo hi there\"");
        assert_eq!(
            c.lifecycle[1].commands.iter().map(|c| (c.name.as_deref(), c.command.as_str())).collect::<Vec<_>>(),
            [(Some("a"), "make"), (Some("b"), "npm i")]
        );
    }

    #[test]
    fn not_an_object_or_not_json() {
        assert!(matches!(parse("[1]", "/x/.devcontainer.json", "/x"), Read::Invalid(p) if p.message.contains("one object")));
        assert!(matches!(parse("{ \"image\": }", "/x/.devcontainer.json", "/x"), Read::Invalid(p) if p.line == 1));
    }

    #[test]
    fn the_workspace_folder_follows_the_git_repository() {
        let root = std::env::temp_dir().join(format!("quayside-devc-git-{}", std::process::id()));
        let app = root.join("apps").join("web");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let folder = app.to_string_lossy().into_owned();
        let name = root.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(workspace_folder(None, &folder), format!("/workspaces/{name}/apps/web"));
        assert_eq!(workspace_folder(None, &root.to_string_lossy()), format!("/workspaces/{name}"));
        let set = DevConfig { workspace_folder: Some("/src".into()), ..DevConfig::default() };
        assert_eq!(workspace_folder(Some(&set), &folder), "/src");
        // A label's `..` climbs out of the repository before anything is looked for.
        let out = format!(
            "{}{}..{}..{}..{}elsewhere",
            app.display(),
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR
        );
        assert_eq!(workspace_folder(None, &out), "/workspaces/elsewhere");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_path_below_another_only_at_a_separator() {
        assert_eq!(inside(r"c:\src\shop", r"C:\src\shop\apps\web").as_deref(), Some("apps/web"));
        assert_eq!(inside(r"c:\", r"c:\src").as_deref(), Some("src"));
        assert_eq!(inside("/opt/homebrew", "/opt/x"), None, "a longer root than the folder");
        assert_eq!(inside("/src/shop", "/src/shopping"), None);
        assert_eq!(inside("/src/shop", "/src/shop"), None);
        assert_eq!(inside("/srv/é", "/srv/éa"), None);
        assert_eq!(inside("/srv/e", "/srv/é"), None, "not a character boundary");
    }

    #[test]
    fn finding_configs_in_a_folder() {
        let root = std::env::temp_dir().join(format!("quayside-devc-find-{}", std::process::id()));
        let dot = root.join(".devcontainer");
        std::fs::create_dir_all(dot.join("python")).unwrap();
        std::fs::create_dir_all(dot.join("node")).unwrap();
        for p in [
            dot.join("devcontainer.json"),
            root.join(".devcontainer.json"),
            dot.join("python").join("devcontainer.json"),
            dot.join("node").join("devcontainer.json"),
        ] {
            std::fs::write(p, "{}").unwrap();
        }
        let found = find(&root);
        assert_eq!(
            found,
            [
                dot.join("devcontainer.json"),
                root.join(".devcontainer.json"),
                dot.join("node").join("devcontainer.json"),
                dot.join("python").join("devcontainer.json")
            ]
        );
        for config in &found {
            assert_eq!(folder_of(config).as_deref(), Some(root.as_path()), "{config:?}");
        }
        let folder = root.to_string_lossy().into_owned();
        assert!(is_default(&found[0].to_string_lossy(), &folder));
        assert!(is_default(&found[1].to_string_lossy(), &folder));
        assert_eq!(variant(&found[3].to_string_lossy(), &folder).as_deref(), Some("python"));
        assert_eq!(variant(&found[0].to_string_lossy(), &folder), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
