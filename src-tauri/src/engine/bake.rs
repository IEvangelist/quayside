//! Docker Bake: the definition files Bake reads in a folder, the targets and groups in them as
//! `--print` resolves them, and a run's output split into each target's steps and log.

use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Backend,
    build::{BuildProgress, StepStatus, plain_failure},
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
    parse::strip_ansi,
};

/// The files Bake reads from a folder when it isn't given any, in the order it reads them.
pub const DEFAULT_FILES: [&str; 8] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
    "docker-bake.json",
    "docker-bake.hcl",
    "docker-bake.override.json",
    "docker-bake.override.hcl",
];

/// The most definition files one read takes.
const MAX_FILES: usize = 8;
/// An inline Dockerfile longer than this is cut, with a note, in what Quayside keeps.
const MAX_INLINE: usize = 64 << 10;

/// Whether the engine can run Bake.
pub fn bake_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker => Support::Available,
        EngineKind::Wslc => Support::Unsupported {
            reason: "Bake would run inside WSL Containers' session, which can't read the files on this PC. Use Docker Engine to bake, or build each image on its own.".into(),
        },
        EngineKind::Podman => Support::Unsupported { reason: "Podman builds with Buildah, which has no Bake. Build each image on its own, or use Docker Engine to bake.".into() },
        EngineKind::Apple => Support::Unsupported { reason: "Apple's builder has no Bake. Build each image on its own.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

fn unsupported(kind: EngineKind) -> EngineResult<()> {
    match bake_support(kind) {
        Support::Unsupported { reason } => Err(EngineError::Unsupported(reason)),
        Support::Available => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Hcl,
    Json,
    Compose,
}

fn kind_of(name: &str) -> Option<FileKind> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".hcl") {
        Some(FileKind::Hcl)
    } else if lower.ends_with(".json") {
        Some(FileKind::Json)
    } else if lower.ends_with(".yml") || lower.ends_with(".yaml") {
        Some(FileKind::Compose)
    } else {
        None
    }
}

/// A definition file Bake can read.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    pub path: String,
    pub name: String,
    pub kind: FileKind,
}

/// Bake's own files in a folder, in the order it reads them.
pub fn find_files(folder: &Path) -> Vec<FoundFile> {
    DEFAULT_FILES
        .iter()
        .map(|name| folder.join(name))
        .filter(|p| p.is_file())
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some(FoundFile { kind: kind_of(&name)?, path: p.to_string_lossy().into_owned(), name })
        })
        .collect()
}

/// What to read or run: a folder, and the definition files to read, or Bake's own files in the
/// folder when none are given. Bake runs in the folder, so relative contexts start there.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BakeSource {
    pub folder: String,
    #[serde(default)]
    pub files: Vec<String>,
}

impl BakeSource {
    /// The folder and the files to read, checked: the folder exists, and each file is a definition
    /// Bake reads (HCL, JSON or Compose YAML).
    pub fn checked(&self) -> EngineResult<(PathBuf, Vec<PathBuf>)> {
        let folder = PathBuf::from(self.folder.trim());
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(EngineError::InvalidInput(format!("Quayside can't find the folder {}.", self.folder.trim())));
        }
        if self.files.len() > MAX_FILES {
            return Err(EngineError::InvalidInput(format!("Bake reads up to {MAX_FILES} files at a time here.")));
        }
        let files: Vec<PathBuf> = if self.files.is_empty() {
            find_files(&folder).into_iter().map(|f| PathBuf::from(f.path)).collect()
        } else {
            let mut files = Vec::new();
            for file in &self.files {
                let path = Path::new(file.trim());
                let path = if path.is_absolute() { path.to_path_buf() } else { folder.join(path) };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if kind_of(&name).is_none() {
                    return Err(EngineError::InvalidInput(format!("{name} isn't a file Bake reads. Choose a .hcl, .json, .yml or .yaml file.")));
                }
                if !path.is_file() {
                    return Err(EngineError::InvalidInput(format!("{} is no longer there.", path.display())));
                }
                files.push(path);
            }
            files
        };
        if files.is_empty() {
            return Err(EngineError::InvalidInput(format!("There's no docker-bake.hcl, docker-bake.json or Compose file in {}.", folder.display())));
        }
        Ok((folder, files))
    }
}

/// A build argument as the definition sets it; a missing value takes the Dockerfile's default.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BakeArg {
    pub key: String,
    pub value: Option<String>,
}

/// A named build context, such as `base = "target:base"` or `src = "../shared"`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NamedContext {
    pub name: String,
    pub source: String,
    /// The target it builds first, for a `target:` context.
    pub target: Option<String>,
}

/// One target, as `--print` resolves it.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BakeTarget {
    pub name: String,
    pub description: Option<String>,
    /// The context as the definition gives it: a folder, or a Git or HTTP URL.
    pub context: String,
    /// The context on this PC, when it's a folder.
    pub context_path: Option<String>,
    pub dockerfile: Option<String>,
    /// The Dockerfile on this PC, when the context is a folder.
    pub dockerfile_path: Option<String>,
    /// The Dockerfile, when the definition writes it inline.
    pub dockerfile_inline: Option<String>,
    pub tags: Vec<String>,
    pub args: Vec<BakeArg>,
    /// The Dockerfile stage it builds (`target` in the definition).
    pub stage: Option<String>,
    pub platforms: Vec<String>,
    pub contexts: Vec<NamedContext>,
    /// Targets it builds on, through `target:` contexts.
    pub depends_on: Vec<String>,
    pub cache_from: Vec<String>,
    pub cache_to: Vec<String>,
    pub outputs: Vec<String>,
    /// The ids of the secrets it reads.
    pub secrets: Vec<String>,
    pub network: Option<String>,
    pub no_cache: bool,
    pub pull: bool,
    /// Groups that build it, directly or through another group.
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BakeGroup {
    pub name: String,
    pub description: Option<String>,
    /// Its members as written: targets and other groups.
    pub members: Vec<String>,
    /// Every target it builds, with groups in it expanded.
    pub targets: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BakeVariable {
    pub name: String,
    pub value: Option<String>,
    pub description: Option<String>,
}

/// A definition, read.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BakeDefinition {
    pub folder: String,
    pub files: Vec<String>,
    pub targets: Vec<BakeTarget>,
    pub groups: Vec<BakeGroup>,
    pub variables: Vec<BakeVariable>,
    /// What Bake builds when no target is named: the `default` group, or the only target.
    pub default_targets: Vec<String>,
    /// What Quayside couldn't read, such as every group on an older Buildx.
    pub notes: Vec<String>,
    pub took_ms: u64,
}

/// A name in `--list type=targets`.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    pub group: bool,
    pub description: Option<String>,
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn texts(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|v| text(Some(v))).collect()
}

/// Reads `--list type=targets,format=json`.
pub fn parse_list(out: &str) -> EngineResult<Vec<Listed>> {
    let items: Vec<Value> = serde_json::from_str(out.trim()).map_err(|e| EngineError::Io(format!("Quayside couldn't read Bake's list of targets: {e}")))?;
    Ok(items
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|o| {
            Some(Listed {
                name: text(o.get("name"))?,
                group: o.get("group").and_then(Value::as_bool).unwrap_or(false),
                description: text(o.get("description")),
            })
        })
        .collect())
}

/// Reads `--list type=variables,format=json`.
pub fn parse_variables(out: &str) -> Vec<BakeVariable> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(out.trim()) else { return Vec::new() };
    items
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|o| Some(BakeVariable { name: text(o.get("name"))?, value: text(o.get("value")), description: text(o.get("description")) }))
        .collect()
}

/// `{"type":"local","src":".cache"}` (Buildx 0.13 and later) or `"type=local,src=.cache"`
/// (before) → `type=local,src=.cache`.
fn option_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Object(map) => {
            let mut parts: Vec<String> = map.get("type").and_then(Value::as_str).map(|t| format!("type={t}")).into_iter().collect();
            let mut rest: Vec<(&String, &Value)> = map.iter().filter(|(k, _)| k.as_str() != "type").collect();
            rest.sort_by(|a, b| a.0.cmp(b.0));
            for (k, v) in rest {
                parts.push(format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_string)));
            }
            Some(parts.join(","))
        }
        _ => None,
    }
}

/// A secret's id, from either form.
fn secret_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(map) => text(map.get("id")),
        Value::String(s) => s.split(',').find_map(|part| part.strip_prefix("id=")).map(str::to_string),
        _ => None,
    }
}

/// A context that's a folder on this PC rather than a Git, HTTP or image source.
fn local_context(context: &str) -> Option<&str> {
    let context = context.strip_prefix("cwd://").unwrap_or(context);
    let remote = context.contains("://")
        || context.starts_with("git@")
        || context.starts_with("target:")
        || context.starts_with("docker-image:")
        || context.starts_with("oci-layout:");
    (!remote && context != "-").then_some(context)
}

/// `base` joined with `rel`, with `.` and `..` worked out as text.
pub(crate) fn joined(base: &Path, rel: &str) -> PathBuf {
    let rel = Path::new(rel);
    if rel.is_absolute() {
        return rel.to_path_buf();
    }
    let mut out = base.to_path_buf();
    for part in rel.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(p) => out.push(p),
            Component::RootDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// One target from `--print`'s `target` map.
fn parse_target(name: &str, t: &serde_json::Map<String, Value>, folder: &Path) -> BakeTarget {
    let context = text(t.get("context")).unwrap_or_else(|| ".".into());
    let context_path = local_context(&context).map(|c| joined(folder, c));
    let dockerfile = text(t.get("dockerfile"));
    let inline = text(t.get("dockerfile-inline")).map(|mut d| {
        if d.len() > MAX_INLINE {
            let mut cut = MAX_INLINE;
            while !d.is_char_boundary(cut) {
                cut -= 1;
            }
            d.truncate(cut);
            d.push_str("\n# … Quayside kept the first 64 KB.");
        }
        d
    });
    let dockerfile_path = match (&inline, &context_path, &dockerfile) {
        (None, Some(ctx), Some(file)) => Some(joined(ctx, file)),
        (None, Some(ctx), None) => Some(ctx.join("Dockerfile")),
        _ => None,
    };
    let mut args: Vec<BakeArg> = t
        .get("args")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(k, v)| BakeArg { key: k.clone(), value: v.as_str().map(str::to_string) })
        .collect();
    args.sort_by(|a, b| a.key.cmp(&b.key));
    let mut contexts: Vec<NamedContext> = t
        .get("contexts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let source = v.as_str()?.to_string();
            Some(NamedContext { name: k.clone(), target: source.strip_prefix("target:").map(str::to_string), source })
        })
        .collect();
    contexts.sort_by(|a, b| a.name.cmp(&b.name));
    let mut depends_on: Vec<String> = contexts.iter().filter_map(|c| c.target.clone()).collect();
    depends_on.dedup();
    let list = |key: &str| t.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(option_text).collect::<Vec<_>>();
    BakeTarget {
        name: name.to_string(),
        description: text(t.get("description")),
        context,
        context_path: context_path.map(|p| p.to_string_lossy().into_owned()),
        dockerfile: if inline.is_some() { None } else { dockerfile },
        dockerfile_path: dockerfile_path.map(|p| p.to_string_lossy().into_owned()),
        dockerfile_inline: inline,
        tags: texts(t.get("tags")),
        args,
        stage: text(t.get("target")),
        platforms: texts(t.get("platforms")),
        depends_on,
        contexts,
        cache_from: list("cache-from"),
        cache_to: list("cache-to"),
        outputs: list("output"),
        secrets: t.get("secret").and_then(Value::as_array).into_iter().flatten().filter_map(secret_id).collect(),
        network: text(t.get("network")),
        no_cache: t.get("no-cache").and_then(Value::as_bool).unwrap_or(false),
        pull: t.get("pull").and_then(Value::as_bool).unwrap_or(false),
        groups: Vec::new(),
    }
}

/// What `--print` printed: targets by name, and groups by name with their members as written.
#[derive(Debug, Default)]
pub struct Printed {
    pub targets: Vec<BakeTarget>,
    pub groups: Vec<(String, Option<String>, Vec<String>)>,
}

/// Reads `--print`'s JSON.
pub fn parse_print(out: &str, folder: &Path) -> EngineResult<Printed> {
    let doc: Value = serde_json::from_str(out.trim()).map_err(|e| EngineError::Io(format!("Quayside couldn't read what Bake printed: {e}")))?;
    let mut printed = Printed::default();
    for (name, t) in doc.get("target").and_then(Value::as_object).into_iter().flatten() {
        if let Some(t) = t.as_object() {
            printed.targets.push(parse_target(name, t, folder));
        }
    }
    for (name, g) in doc.get("group").and_then(Value::as_object).into_iter().flatten() {
        printed.groups.push((name.clone(), text(g.get("description")), texts(g.get("targets"))));
    }
    Ok(printed)
}

/// Every target a group builds, with groups in it expanded, in the order they're written.
fn expand(name: &str, groups: &HashMap<String, Vec<String>>, seen: &mut Vec<String>, out: &mut Vec<String>) {
    if seen.iter().any(|s| s == name) {
        return;
    }
    seen.push(name.to_string());
    for member in groups.get(name).into_iter().flatten() {
        if groups.contains_key(member) {
            expand(member, groups, seen, out);
        } else if !out.contains(member) {
            out.push(member.clone());
        }
    }
}

/// Puts a definition together: the targets and groups `--print` gave for every name but
/// `default`, and the `default` group from a `--print` of nothing, since naming targets makes
/// Bake print the names asked for as `default`.
pub fn definition(
    folder: &Path,
    files: &[PathBuf],
    listed: &[Listed],
    named: Printed,
    default: Option<Printed>,
    variables: Vec<BakeVariable>,
) -> BakeDefinition {
    let mut targets = named.targets;
    let mut groups: Vec<(String, Option<String>, Vec<String>)> = named.groups.into_iter().filter(|(name, ..)| name != "default").collect();
    let mut default_targets: Vec<String> = Vec::new();
    if let Some(default) = default {
        for t in default.targets {
            if !targets.iter().any(|x| x.name == t.name) {
                targets.push(t);
            }
        }
        if let Some((_, description, members)) = default.groups.into_iter().find(|(name, ..)| name == "default")
            && listed.iter().any(|l| l.name == "default" && l.group)
        {
            groups.push(("default".into(), description.or_else(|| listed.iter().find(|l| l.name == "default").and_then(|l| l.description.clone())), members));
        }
    }
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    // A group's description in --list falls back to its members, which --print already gives.
    for g in &mut groups {
        if g.1.is_none()
            && let Some(l) = listed.iter().find(|l| l.name == g.0)
            && l.description.as_deref() != Some(g.2.join(", ").as_str())
        {
            g.1 = l.description.clone();
        }
    }
    let members: HashMap<String, Vec<String>> = groups.iter().map(|(name, _, m)| (name.clone(), m.clone())).collect();
    let mut out_groups: Vec<BakeGroup> = groups
        .iter()
        .map(|(name, description, m)| {
            let mut expanded = Vec::new();
            expand(name, &members, &mut Vec::new(), &mut expanded);
            BakeGroup { name: name.clone(), description: description.clone(), members: m.clone(), targets: expanded }
        })
        .collect();
    out_groups.sort_by(|a, b| (a.name != "default", &a.name).cmp(&(b.name != "default", &b.name)));
    for t in &mut targets {
        t.groups = out_groups.iter().filter(|g| g.targets.contains(&t.name)).map(|g| g.name.clone()).collect();
    }
    if let Some(d) = out_groups.iter().find(|g| g.name == "default") {
        default_targets = d.targets.clone();
    } else if targets.len() == 1 {
        default_targets = vec![targets[0].name.clone()];
    }
    BakeDefinition {
        folder: folder.to_string_lossy().into_owned(),
        files: files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
        targets,
        groups: out_groups,
        variables,
        default_targets,
        notes: Vec::new(),
        took_ms: 0,
    }
}

/// Every target a run of `asked` builds: the targets, the groups expanded, and what they build on
/// through `target:` contexts, dependencies first.
pub fn run_order(def: &BakeDefinition, asked: &[String]) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    for name in asked {
        match def.groups.iter().find(|g| &g.name == name) {
            Some(g) => wanted.extend(g.targets.iter().cloned()),
            None => wanted.push(name.clone()),
        }
    }
    if asked.is_empty() {
        wanted = def.default_targets.clone();
    }
    let mut out = Vec::new();
    fn visit(def: &BakeDefinition, name: &str, out: &mut Vec<String>, seen: &mut Vec<String>) {
        if seen.iter().any(|s| s == name) {
            return;
        }
        seen.push(name.to_string());
        if let Some(t) = def.targets.iter().find(|t| t.name == name) {
            for dep in &t.depends_on {
                visit(def, dep, out, seen);
            }
            out.push(name.to_string());
        }
    }
    let mut seen = Vec::new();
    for name in &wanted {
        visit(def, name, &mut out, &mut seen);
    }
    out
}

/// A target or group name as Bake accepts it.
pub fn checked_name(name: &str) -> EngineResult<String> {
    let n = name.trim();
    if n.is_empty() || n.len() > 128 || n.starts_with('-') || !n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return Err(EngineError::InvalidInput(format!("“{n}” isn't a Bake target or group.")));
    }
    Ok(n.to_string())
}

/// `api`, `api and web`, `api, web and worker`.
pub fn list_words(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How a run builds.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunOptions {
    /// The builder to build with; the one `docker buildx` uses when empty.
    #[serde(default)]
    pub builder: Option<String>,
    #[serde(default)]
    pub no_cache: bool,
    #[serde(default)]
    pub pull: bool,
}

impl Backend {
    fn bake_args(&self, files: &[PathBuf]) -> EngineResult<Vec<String>> {
        unsupported(self.kind)?;
        let mut args: Vec<String> = vec!["buildx".into(), "bake".into()];
        for file in files {
            args.extend(["--file".into(), self.engine_path(file.to_string_lossy().into_owned())?]);
        }
        Ok(args)
    }

    /// Every target and group in the definition (Buildx 0.17 and later).
    pub fn args_bake_list(&self, files: &[PathBuf]) -> EngineResult<Vec<String>> {
        Ok([self.bake_args(files)?, vec!["--list".into(), "type=targets,format=json".into()]].concat())
    }

    /// Every variable, with the value it has now.
    pub fn args_bake_variables(&self, files: &[PathBuf]) -> EngineResult<Vec<String>> {
        Ok([self.bake_args(files)?, vec!["--list".into(), "type=variables,format=json".into()]].concat())
    }

    /// The targets `names` resolve to, without building; the default group for none.
    pub fn args_bake_print(&self, files: &[PathBuf], names: &[String]) -> EngineResult<Vec<String>> {
        let mut args = self.bake_args(files)?;
        args.push("--print".into());
        if !names.is_empty() {
            args.push("--".into());
            for name in names {
                args.push(checked_name(name)?);
            }
        }
        Ok(args)
    }

    /// A run of `names` with plain progress, writing each target's result to `metadata`. `load`
    /// puts the images into the engine, which only the `docker` driver does by itself.
    pub fn args_bake_run(&self, files: &[PathBuf], names: &[String], options: &RunOptions, load: bool, metadata: &Path) -> EngineResult<Vec<String>> {
        let mut args = self.bake_args(files)?;
        args.extend(["--progress".into(), "plain".into(), "--metadata-file".into(), self.engine_path(metadata.to_string_lossy().into_owned())?]);
        if let Some(builder) = options.builder.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
            args.extend(["--builder".into(), super::builders::checked_name(builder)?]);
        }
        if load {
            args.push("--load".into());
        }
        if options.no_cache {
            args.push("--no-cache".into());
        }
        if options.pull {
            args.push("--pull".into());
        }
        if !names.is_empty() {
            args.push("--".into());
            for name in names {
                args.push(checked_name(name)?);
            }
        }
        Ok(args)
    }
}

/// What a run wrote to its metadata file for one target.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TargetResult {
    /// The BuildKit history record, `builder/node/id`.
    pub buildkit_ref: Option<String>,
    pub image: Option<String>,
    pub digest: Option<String>,
}

/// Reads `--metadata-file`: an object per target.
pub fn parse_metadata(json: &str) -> HashMap<String, TargetResult> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else { return HashMap::new() };
    map.iter()
        .filter_map(|(name, v)| {
            let o = v.as_object()?;
            let r =
                TargetResult { buildkit_ref: text(o.get("buildx.build.ref")), image: text(o.get("image.name")), digest: text(o.get("containerimage.digest")) };
            (r != TargetResult::default()).then(|| (name.clone(), r))
        })
        .collect()
}

/// Where a line of a run's output belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// One target's log.
    Target(usize),
    /// Every target's: lines about the run as a whole.
    All,
}

/// A step: its stage and number within its target.
type StepKey = (Option<String>, u32);

/// A run's output, split by target. Bake prefixes each BuildKit step with its target
/// (`#9 [web build 2/3] RUN …`), and BuildKit numbers steps (`#9`) across every target at once,
/// reprinting a step's header whenever its lines resume, so each step number is followed to the
/// target and step its latest header named.
#[derive(Debug)]
pub struct BakeProgress {
    names: Vec<String>,
    pub targets: Vec<BuildProgress>,
    vertices: HashMap<u32, (usize, Option<StepKey>)>,
    /// Steps that save a target's image, and whether each finished.
    exports: HashMap<u32, usize>,
    exported: Vec<bool>,
    /// The target whose error block (`------`, `> [api 2/2] …`) is printing.
    error_block: Option<usize>,
    last: Route,
    /// Targets Bake named as failed (`ERROR: target api: …`), in order.
    pub failed: Vec<usize>,
    /// An error that names no target, such as a definition Bake couldn't read.
    pub error: Option<String>,
}

/// `2/3` or `build 2/3` → (stage, 2, 3).
fn counter(text: &str) -> Option<(Option<String>, u32, u32)> {
    let text = text.trim();
    let (stage, count) = match text.rsplit_once(' ') {
        Some((stage, count)) => (Some(stage.trim().to_string()), count),
        None => (None, text),
    };
    let (i, n) = count.split_once('/')?;
    Some((stage, i.parse().ok()?, n.parse().ok()?))
}

impl BakeProgress {
    pub fn new(names: &[String]) -> Self {
        Self {
            names: names.to_vec(),
            targets: names.iter().map(|_| BuildProgress::default()).collect(),
            vertices: HashMap::new(),
            exports: HashMap::new(),
            exported: vec![false; names.len()],
            error_block: None,
            last: Route::All,
            failed: Vec::new(),
            error: None,
        }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    /// `api 2/2` → (api, `2/2`); `internal` → no target.
    fn split_target<'a>(&self, bracket: &'a str) -> (Option<usize>, &'a str) {
        let (first, rest) = bracket.split_once(' ').unwrap_or((bracket, ""));
        match self.index(first) {
            Some(t) => (Some(t), rest),
            None => (None, bracket),
        }
    }

    /// Whether a target's image was saved before the run ended.
    pub fn exported(&self, target: usize) -> bool {
        self.exported.get(target).copied().unwrap_or(false)
    }

    /// Applies one line of output. Returns where the line belongs in the logs, and whether a
    /// target's visible progress changed.
    pub fn apply(&mut self, raw: &str) -> (Route, bool) {
        let line = strip_ansi(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return (self.last, false);
        }
        let (route, changed) = self.route(trimmed);
        self.last = route;
        (route, changed)
    }

    fn route(&mut self, trimmed: &str) -> (Route, bool) {
        if let Some(rest) = trimmed.strip_prefix('#') {
            let (id, body) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Ok(id) = id.parse::<u32>() {
                self.error_block = None;
                return self.vertex(id, body.trim());
            }
        }
        if let Some(rest) = trimmed.strip_prefix("> [") {
            let (target, _) = self.split_target(rest.split(']').next().unwrap_or_default());
            self.error_block = target;
            return (target.map_or(Route::All, Route::Target), false);
        }
        if let Some(rest) = trimmed.strip_prefix("ERROR: target ")
            && let Some((name, message)) = rest.split_once(": ")
            && let Some(t) = self.index(name)
        {
            self.error_block = None;
            self.targets[t].fail_build(message);
            if !self.failed.contains(&t) {
                self.failed.push(t);
            }
            return (Route::Target(t), true);
        }
        if let Some(message) = trimmed.strip_prefix("ERROR:") {
            self.error_block = None;
            // With one target, its failure needn't name it.
            if self.names.len() == 1 && self.targets[0].steps.iter().any(|s| s.status == StepStatus::Failed) {
                self.targets[0].fail_build(message);
                if !self.failed.contains(&0) {
                    self.failed.push(0);
                }
                return (Route::Target(0), true);
            }
            if self.error.is_none() {
                self.error = Some(plain_failure(message.trim()));
            }
            return (Route::All, true);
        }
        (self.error_block.map_or(Route::All, Route::Target), false)
    }

    fn vertex(&mut self, id: u32, body: &str) -> (Route, bool) {
        if let Some(inner) = body.strip_prefix('[')
            && let Some((bracket, after)) = inner.split_once(']')
        {
            let (target, rest) = self.split_target(bracket);
            let Some(t) = target else {
                // `#1 [internal] load local bake definitions`: about the run as a whole.
                self.vertices.remove(&id);
                return (Route::All, false);
            };
            if let Some((stage, i, n)) = counter(rest) {
                self.targets[t].begin(stage.clone(), i, n, after.trim().to_string());
                self.vertices.insert(id, (t, Some((stage, i))));
                return (Route::Target(t), true);
            }
            self.vertices.insert(id, (t, None));
            if rest.trim().is_empty() && after.trim_start().starts_with("exporting to") {
                self.exports.insert(id, t);
                self.targets[t].start_exporting();
                return (Route::Target(t), true);
            }
            return (Route::Target(t), false);
        }
        let Some((t, step)) = self.vertices.get(&id).cloned() else { return (Route::All, false) };
        let progress = &mut self.targets[t];
        if body == "CACHED" || body == "CANCELED" || body.starts_with("DONE") {
            let status = match body {
                "CACHED" => StepStatus::Cached,
                "CANCELED" => StepStatus::Cancelled,
                _ => StepStatus::Done,
            };
            match step {
                Some((stage, i)) => progress.set(&stage, i, status),
                None if status == StepStatus::Done && self.exports.get(&id) == Some(&t) => self.exported[t] = true,
                None => return (Route::Target(t), false),
            }
            return (Route::Target(t), true);
        }
        if let Some(message) = body.strip_prefix("ERROR:") {
            match step {
                Some((stage, i)) => progress.fail_step(&stage, i, message),
                None => progress.fail_build(message),
            }
            return (Route::Target(t), true);
        }
        // `#7 0.215 output line`
        let text = body.split_once(' ').filter(|(time, _)| time.parse::<f64>().is_ok()).map(|(_, rest)| rest).unwrap_or(body);
        match step {
            Some((stage, i)) => {
                progress.step_output(&stage, i, text);
                (Route::Target(t), true)
            }
            None => (Route::Target(t), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("bake").join(name)).unwrap()
    }

    /// The probe definition the fixtures came from (Docker Desktop 29.10.2, Buildx 0.39.0):
    /// `default` builds api and web, `all` builds default and base, and web builds on base
    /// through `contexts = { base = "target:base" }`.
    fn probe() -> BakeDefinition {
        let folder = Path::new(if cfg!(windows) { r"C:\src\probe" } else { "/src/probe" });
        let listed = parse_list(&fixture("list.json")).unwrap();
        let named = parse_print(&fixture("print.json"), folder).unwrap();
        let default = Printed { targets: vec![], groups: vec![("default".into(), None, vec!["api".into(), "web".into()])] };
        definition(folder, &[folder.join("docker-bake.hcl")], &listed, named, Some(default), parse_variables(&fixture("variables.json")))
    }

    #[test]
    fn reads_targets_groups_and_variables() {
        let def = probe();
        assert_eq!(def.targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["api", "base", "web"]);
        assert_eq!(
            def.groups.iter().map(|g| (g.name.as_str(), g.targets.join(","))).collect::<Vec<_>>(),
            [("default", "api,web".into()), ("all", "api,web,base".into())]
        );
        assert_eq!(def.groups[1].members, ["default", "base"], "a group's own members, with groups unexpanded");
        assert_eq!(def.default_targets, ["api", "web"], "not the names --print was asked for");
        assert_eq!(def.variables, [BakeVariable { name: "TAG".into(), value: Some("dev".into()), description: None }]);

        let web = def.targets.iter().find(|t| t.name == "web").unwrap();
        assert_eq!(web.depends_on, ["base"]);
        assert_eq!(web.contexts, [NamedContext { name: "base".into(), source: "target:base".into(), target: Some("base".into()) }]);
        assert_eq!(web.tags, ["quayside-probe/web:dev"]);
        assert_eq!(web.args, [BakeArg { key: "MODE".into(), value: Some("debug".into()) }]);
        assert_eq!(web.cache_from, ["type=local,src=.cache/web"]);
        assert_eq!(web.cache_to, ["type=local,dest=.cache/web,mode=max"]);
        assert_eq!(web.platforms, ["linux/amd64"]);
        assert_eq!(web.groups, ["default", "all"]);

        let api = def.targets.iter().find(|t| t.name == "api").unwrap();
        assert_eq!(api.stage, None, "an empty target is no stage");
        assert_eq!(api.context_path.as_deref().map(Path::new), Some(Path::new(&def.folder).join("api").as_path()));
        assert_eq!(
            api.dockerfile_path.as_deref().map(Path::new),
            Some(Path::new(&def.folder).join("api").join("Dockerfile").as_path()),
            "relative to the context"
        );

        let base = def.targets.iter().find(|t| t.name == "base").unwrap();
        assert_eq!(base.dockerfile_inline.as_deref(), Some("FROM alpine:3.21\nRUN echo base > /base"));
        assert_eq!((base.dockerfile.as_deref(), base.dockerfile_path.as_deref()), (None, None));
        assert_eq!(base.groups, ["all"]);
    }

    #[test]
    fn a_run_builds_what_targets_need_first() {
        let def = probe();
        assert_eq!(run_order(&def, &[]), ["api", "base", "web"], "the default group, and base for web");
        assert_eq!(run_order(&def, &["web".into()]), ["base", "web"]);
        assert_eq!(run_order(&def, &["all".into()]), ["api", "base", "web"]);
        assert_eq!(run_order(&def, &["nope".into()]), Vec::<String>::new());
    }

    #[test]
    fn reads_older_buildx_print_forms() {
        // Buildx before 0.13 printed cache and output entries as strings, and secrets with paths.
        let out = r#"{"group":{"default":{"targets":["app"]}},"target":{"app":{"context":"https://github.com/acme/app.git#main","dockerfile":"build/Dockerfile","args":{"VERSION":null},"cache-from":["type=registry,ref=ghcr.io/acme/app:cache"],"output":["type=docker"],"secret":["id=npm,src=/home/me/.npmrc"],"no-cache":true}}}"#;
        let printed = parse_print(out, Path::new("/src")).unwrap();
        let app = &printed.targets[0];
        assert_eq!((app.context_path.as_deref(), app.dockerfile_path.as_deref()), (None, None), "a Git context isn't a folder here");
        assert_eq!(app.args, [BakeArg { key: "VERSION".into(), value: None }]);
        assert_eq!(app.cache_from, ["type=registry,ref=ghcr.io/acme/app:cache"]);
        assert_eq!(app.outputs, ["type=docker"]);
        assert_eq!(app.secrets, ["npm"], "the id only");
        assert!(app.no_cache);
        assert!(parse_print("not json", Path::new("/src")).is_err());
        assert!(parse_list("[{\"name\":\"a\"}]").is_ok() && parse_list("oops").is_err());
    }

    #[test]
    fn checks_what_it_reads() {
        let dir = std::env::temp_dir().join(format!("quayside-bake-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = |files: &[&str]| BakeSource { folder: dir.display().to_string(), files: files.iter().map(|f| f.to_string()).collect() };
        assert!(matches!(source(&[]).checked(), Err(EngineError::InvalidInput(m)) if m.contains("no docker-bake.hcl")));
        std::fs::write(dir.join("docker-bake.hcl"), "target \"a\" {}").unwrap();
        std::fs::write(dir.join("compose.yaml"), "services: {}").unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let found = find_files(&dir);
        assert_eq!(
            found.iter().map(|f| (f.name.as_str(), f.kind)).collect::<Vec<_>>(),
            [("compose.yaml", FileKind::Compose), ("docker-bake.hcl", FileKind::Hcl)],
            "Bake's order"
        );
        assert_eq!(source(&[]).checked().unwrap().1.len(), 2);
        assert_eq!(source(&["docker-bake.hcl"]).checked().unwrap().1, [dir.join("docker-bake.hcl")]);
        assert!(source(&["notes.txt"]).checked().is_err());
        assert!(source(&["missing.hcl"]).checked().is_err());
        assert!(BakeSource { folder: "relative".into(), files: vec![] }.checked().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bake_arguments() {
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        let file = PathBuf::from(if cfg!(windows) { r"C:\src\shop\docker-bake.hcl" } else { "/src/shop/docker-bake.hcl" });
        let file_text = file.display().to_string();
        assert_eq!(docker.args_bake_list(std::slice::from_ref(&file)).unwrap(), ["buildx", "bake", "--file", &file_text, "--list", "type=targets,format=json"]);
        assert_eq!(docker.args_bake_print(std::slice::from_ref(&file), &["web".into(), "api".into()]).unwrap()[4..], ["--print", "--", "web", "api"]);
        assert_eq!(docker.args_bake_print(std::slice::from_ref(&file), &[]).unwrap()[4..], ["--print"]);
        let meta = std::env::temp_dir().join("meta.json");
        let options = RunOptions { builder: Some("multiarch".into()), no_cache: true, pull: true };
        let args = docker.args_bake_run(std::slice::from_ref(&file), &["release".into()], &options, true, &meta).unwrap();
        assert_eq!(
            args[4..],
            [
                "--progress",
                "plain",
                "--metadata-file",
                &meta.display().to_string(),
                "--builder",
                "multiarch",
                "--load",
                "--no-cache",
                "--pull",
                "--",
                "release"
            ]
        );
        assert!(docker.args_bake_run(std::slice::from_ref(&file), &["--push".into()], &RunOptions::default(), false, &meta).is_err());
        assert!(docker.args_bake_print(std::slice::from_ref(&file), &["a b".into()]).is_err());
        for kind in [EngineKind::Wslc, EngineKind::Podman, EngineKind::Apple] {
            let other = Backend { kind, exe: "x".into(), prefix: Vec::new() };
            assert!(matches!(other.args_bake_list(std::slice::from_ref(&file)), Err(EngineError::Unsupported(_))), "{kind:?}");
        }
    }

    fn replay(text: &str, names: &[&str]) -> (BakeProgress, Vec<(Route, String)>) {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let mut p = BakeProgress::new(&names);
        let mut routed = Vec::new();
        for line in text.lines() {
            let (route, _) = p.apply(line);
            routed.push((route, line.to_string()));
        }
        (p, routed)
    }

    fn statuses(p: &BuildProgress) -> Vec<(Option<&str>, u32, StepStatus)> {
        p.steps.iter().map(|s| (s.stage.as_deref(), s.index, s.status)).collect()
    }

    #[test]
    fn splits_a_run_by_target() {
        let (p, routed) = replay(&fixture("run-ok.txt"), &["api", "base", "web"]);
        assert!(p.failed.is_empty() && p.error.is_none(), "{p:?}");
        let (api, base, web) = (&p.targets[0], &p.targets[1], &p.targets[2]);
        assert_eq!(statuses(api), [(None, 1, StepStatus::Done), (None, 2, StepStatus::Cached)], "an earlier run built api's RUN step: {api:#?}");
        assert!(api.steps[1].instruction.starts_with("RUN echo api"), "{api:#?}");
        assert!(statuses(base).iter().all(|(.., s)| matches!(s, StepStatus::Done | StepStatus::Cached)), "{base:#?}");
        assert!(!web.steps.is_empty() && web.steps.iter().all(|s| matches!(s.status, StepStatus::Done | StepStatus::Cached)), "{web:#?}");
        assert!(p.exported(0) && p.exported(2), "api and web saved their images");
        // Lines go to the target they're about, and lines about the whole run go to every target.
        let api_lines: Vec<&str> = routed.iter().filter(|(r, _)| *r == Route::Target(0)).map(|(_, l)| l.as_str()).collect();
        assert!(api_lines.iter().any(|l| l.contains("naming to docker.io/quayside-probe/api:dev")), "{api_lines:#?}");
        assert!(!api_lines.iter().any(|l| l.contains("quayside-probe/web")), "{api_lines:#?}");
        assert!(routed.iter().any(|(r, l)| *r == Route::All && l.starts_with("#0 building with")));
        assert!(routed.iter().any(|(r, l)| *r == Route::All && l.contains("load local bake definitions")));
    }

    #[test]
    fn a_failed_target_is_the_one_bake_names() {
        let (p, routed) = replay(&fixture("run-failed.txt"), &["api", "base", "web"]);
        assert_eq!(p.failed, [0]);
        let api = &p.targets[0];
        assert_eq!(api.error.as_deref(), Some("The command \"echo api && exit 3\" failed with exit code 3."));
        let failed = api.steps.iter().find(|s| s.status == StepStatus::Failed).unwrap();
        assert!(failed.instruction.contains("exit 3") && failed.output.contains(&"api".to_string()), "{api:#?}");
        assert!(p.targets[2].error.is_none() && p.exported(2), "web finished before api failed");
        assert!(!p.exported(0));
        // The error block under the steps is api's.
        assert!(routed.iter().any(|(r, l)| *r == Route::Target(0) && l.contains(">>> RUN echo api && exit 3")));
        assert!(routed.iter().any(|(r, l)| *r == Route::Target(0) && l.starts_with("ERROR: target api:")));
    }

    #[test]
    fn errors_that_name_no_target() {
        let (p, routed) = replay(
            "#1 [internal] load local bake definitions\n#1 reading docker-bake.hcl 32B / 32B done\n#1 DONE 0.0s\nERROR: docker-bake.hcl:2,3-4: Missing key/value separator; Expected an equals sign (\"=\") to mark the beginning of the attribute value.",
            &["web"],
        );
        assert!(p.failed.is_empty());
        assert!(p.error.as_deref().is_some_and(|e| e.contains("Missing key/value separator")), "{p:?}");
        assert!(routed.iter().all(|(r, _)| *r == Route::All));
        // One target whose step failed: its failure needn't name it.
        let (one, _) = replay(
            "#5 [web 1/1] RUN exit 2\n#5 ERROR: process \"/bin/sh -c exit 2\" did not complete successfully: exit code: 2\nERROR: failed to build: failed to solve: process \"/bin/sh -c exit 2\" did not complete successfully: exit code: 2",
            &["web"],
        );
        assert_eq!(one.failed, [0]);
        assert_eq!(one.targets[0].error.as_deref(), Some("The command \"exit 2\" failed with exit code 2."));
    }

    #[test]
    fn stages_cancellations_and_shared_steps() {
        // Two targets share a base image step (#4); app's stages run side by side until the run is stopped.
        let (p, _) = replay(
            "#4 [app build 1/2] FROM docker.io/library/golang:1.25\n#4 DONE 0.2s\n#6 [app build 2/2] RUN go build ./...\n#6 1.204 compiling\n#8 [app runtime 1/1] FROM gcr.io/distroless/static\n#4 [tools 1/2] FROM docker.io/library/golang:1.25\n#4 CACHED\n#7 [tools 2/2] RUN sleep 30\n#6 [app build 2/2] RUN go build ./...\n#6 2.000 linking\n#8 DONE 0.4s\n#6 CANCELED\n#7 CANCELED",
            &["app", "tools"],
        );
        assert_eq!(
            statuses(&p.targets[0]),
            [(Some("build"), 1, StepStatus::Done), (Some("build"), 2, StepStatus::Cancelled), (Some("runtime"), 1, StepStatus::Done)],
            "a step that starts beside another leaves it running"
        );
        assert_eq!(p.targets[0].steps[1].output, ["compiling", "linking"]);
        assert_eq!(
            statuses(&p.targets[1]),
            [(None, 1, StepStatus::Cached), (None, 2, StepStatus::Cancelled)],
            "#4 belongs to tools once its header names tools"
        );
    }

    #[test]
    fn reads_the_metadata_file() {
        let results = parse_metadata(&fixture("metadata.json"));
        let api = &results["api"];
        assert!(api.buildkit_ref.as_deref().is_some_and(|r| r.starts_with("desktop-linux/desktop-linux/")), "{api:?}");
        assert_eq!(api.image.as_deref(), Some("docker.io/quayside-probe/api:dev"));
        assert!(api.digest.as_deref().is_some_and(|d| d.starts_with("sha256:")));
        assert!(results["base"].image.is_none() && results["base"].buildkit_ref.is_some(), "base only feeds web");
        assert!(parse_metadata("").is_empty());
    }

    #[test]
    fn joins_paths_as_text() {
        let base = Path::new(if cfg!(windows) { r"C:\src\shop" } else { "/src/shop" });
        assert_eq!(joined(base, "./api/../web"), base.join("web"));
        assert_eq!(joined(base, "."), base);
        assert_eq!(local_context("cwd://api"), Some("api"));
        assert_eq!(local_context("https://github.com/acme/app.git"), None);
        assert_eq!(local_context("target:base"), None);
    }
}
