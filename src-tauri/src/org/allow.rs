//! The registries an organization lets Quayside use (`registries.allow`), and on Windows the list
//! Intune or Group Policy gives WSL Containers (`WSLContainerRegistryAllowlist`, which WSL itself
//! also enforces for its pulls).
//!
//! Every way Quayside reaches a registry asks here first: pulls (the Images page, Explore, Apps,
//! Templates, image updates and agents all pull through `Backend::args_pull`), pushes, runs that
//! would pull, the base images of builds and Bake targets, Compose up, and the Docker API Quayside
//! serves (`super::dockerapi`). Images already on the engine still run: the list is about what
//! Quayside fetches, as Docker's registry access management is. A refusal names the policy key and
//! the registry, never the whole list.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use serde::Serialize;

use crate::{
    engine::{
        build::{BuildSpec, CacheKind},
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::RwLockExt,
    policy::Policy,
};

/// The policy key.
pub const KEY: &str = "registries.allow";
/// The name of Windows' policy for WSL Containers, as its ADMX and Intune's settings catalog call it.
pub const INTUNE_NAME: &str = "WSLContainerRegistryAllowlist";
/// Where Group Policy and Intune write it: one string value per registry, `AllowedRegistry1` on.
#[cfg(windows)]
pub const INTUNE_KEY: &str = r"SOFTWARE\Policies\WSL\WSLContainerRegistryAllowlist";
#[cfg(any(windows, test))]
pub const INTUNE_LOCATION: &str = r"HKLM\SOFTWARE\Policies\WSL\WSLContainerRegistryAllowlist";

// ───────────── Where an image comes from ─────────────

/// A reference's registry, with its port, and repository: `redis` is `docker.io` and
/// `library/redis`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub registry: String,
    pub repository: String,
}

impl Origin {
    pub fn named(&self) -> String {
        format!("{}/{}", self.registry, self.repository)
    }
}

/// Docker Hub goes by several names.
fn canonical_host(host: &str) -> String {
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => "docker.io".into(),
        _ => host,
    }
}

/// An image ID, with or without `sha256:`, names an image already on the engine.
pub fn is_image_id(reference: &str) -> bool {
    let r = reference.trim();
    let hex = r.strip_prefix("sha256:").unwrap_or(r);
    hex.len() == 64 && hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// Where an image reference pulls from, as Docker reads it: a first part with a dot or a port, or
/// `localhost`, is the registry; anything else is on Docker Hub, under `library/` when it has no
/// namespace. `None` when it can't be read, such as with a variable left in it.
pub fn origin(reference: &str) -> Option<Origin> {
    let s = reference.trim();
    if s.is_empty() || s.len() > 1024 || s.chars().any(|c| c.is_whitespace() || c.is_control()) || s.contains(['$', '{', '}']) {
        return None;
    }
    let name = s.split_once('@').map_or(s, |(n, _)| n);
    let slash = name.rfind('/').map_or(0, |i| i + 1);
    let name = match name[slash..].rfind(':') {
        Some(i) => &name[..slash + i],
        None => name,
    };
    let (registry, path) = match name.split_once('/') {
        Some((first, rest)) if first.contains(['.', ':']) || first.eq_ignore_ascii_case("localhost") => (canonical_host(first), rest.to_ascii_lowercase()),
        _ => ("docker.io".to_string(), name.to_ascii_lowercase()),
    };
    if path.is_empty() || registry.is_empty() || path.split('/').any(str::is_empty) {
        return None;
    }
    let repository = if registry == "docker.io" && !path.contains('/') { format!("library/{path}") } else { path };
    Some(Origin { registry, repository })
}

/// `host:5000` → (`host`, `5000`).
fn split_port(host: &str) -> (&str, Option<&str>) {
    match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => (name, Some(port)),
        _ => (host, None),
    }
}

// ───────────── Patterns ─────────────

/// One entry of a list: a host (or `*.` and a domain), an optional port and an optional path
/// prefix. Without a port it covers the host on any port.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
    wildcard: bool,
    host: String,
    port: Option<String>,
    path: String,
}

impl Pattern {
    fn parse(text: &str) -> Option<Pattern> {
        let text = text.trim().to_ascii_lowercase();
        if !crate::policy::registry_pattern(&text) {
            return None;
        }
        let (host, path) = text.split_once('/').unwrap_or((&text, ""));
        let (wildcard, host) = match host.strip_prefix("*.") {
            Some(h) => (true, h),
            None => (false, host),
        };
        let (name, port) = split_port(host);
        Some(Pattern {
            wildcard,
            host: if wildcard { name.to_string() } else { canonical_host(name) },
            port: port.map(str::to_string),
            path: path.trim_end_matches('/').to_string(),
        })
    }

    fn covers_host(&self, registry: &str) -> bool {
        let (name, port) = split_port(registry);
        let named = if self.wildcard { name.len() > self.host.len() + 1 && name.ends_with(&format!(".{}", self.host)) } else { name == self.host };
        named && self.port.as_deref().is_none_or(|p| Some(p) == port)
    }

    fn covers(&self, origin: &Origin) -> bool {
        if !self.covers_host(&origin.registry) {
            return false;
        }
        let under = |prefix: &str| origin.repository == prefix || origin.repository.starts_with(&format!("{prefix}/"));
        // On Docker Hub, `docker.io/redis` names the official image as well as a namespace.
        self.path.is_empty() || under(&self.path) || (origin.registry == "docker.io" && !self.path.contains('/') && under(&format!("library/{}", self.path)))
    }
}

// ───────────── Lists ─────────────

/// One list of registries and where it's set.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// `registries.allow`, or `WSLContainerRegistryAllowlist` for Windows' list.
    pub key: String,
    /// Where it's set: the policy's place, or the registry key Windows' list is under.
    pub source: String,
    pub patterns: Vec<String>,
    /// The engines it limits; every engine when empty.
    pub engines: Vec<EngineKind>,
    /// Entries that aren't registries, which match nothing.
    pub invalid: Vec<String>,
    #[serde(skip)]
    parsed: Vec<Pattern>,
}

impl Rule {
    fn new(key: &str, source: &str, patterns: Vec<String>, engines: Vec<EngineKind>) -> Rule {
        let mut parsed = Vec::new();
        let mut invalid = Vec::new();
        for p in &patterns {
            match Pattern::parse(p) {
                Some(pattern) => parsed.push(pattern),
                None => invalid.push(p.clone()),
            }
        }
        Rule { key: key.into(), source: source.into(), patterns, engines, invalid, parsed }
    }

    fn applies(&self, engine: Option<EngineKind>) -> bool {
        self.engines.is_empty() || engine.is_some_and(|e| self.engines.contains(&e))
    }

    fn refusal(&self, name: &str) -> String {
        if self.key == KEY {
            format!("Your organization doesn't allow images from {name} ({KEY}).")
        } else {
            format!("Windows doesn't allow WSL Containers to use images from {name} ({INTUNE_NAME}).")
        }
    }

    /// Why this list refuses `reference`, if it does.
    fn check(&self, reference: &str) -> Result<(), Refusal> {
        let Some(origin) = origin(reference) else {
            let shown: String = reference.trim().chars().filter(|c| !c.is_control()).take(120).collect();
            return Err(Refusal {
                key: self.key.clone(),
                registry: shown.clone(),
                message: format!("Quayside can't tell which registry {shown} comes from, and your organization limits the registries it uses ({}).", self.key),
            });
        };
        if self.parsed.iter().any(|p| p.covers(&origin)) {
            return Ok(());
        }
        let name = if self.parsed.iter().any(|p| p.covers_host(&origin.registry)) { origin.named() } else { origin.registry.clone() };
        Err(Refusal { key: self.key.clone(), message: self.refusal(&name), registry: name })
    }
}

/// Why a list refuses an image.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    pub key: String,
    /// The registry, or the registry and repository when the list allows part of the registry.
    pub registry: String,
    pub message: String,
}

impl From<Refusal> for EngineError {
    fn from(r: Refusal) -> Self {
        EngineError::Blocked(r.message)
    }
}

/// Every list in effect.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Allowlist {
    pub rules: Vec<Rule>,
}

impl Allowlist {
    pub fn new(policy: &Policy, intune: Option<&Intune>) -> Allowlist {
        let mut rules = Vec::new();
        if let Some((patterns, source)) = policy.strings(KEY) {
            rules.push(Rule::new(KEY, source, patterns, Vec::new()));
        }
        if let Some(intune) = intune {
            rules.push(Rule::new(INTUNE_NAME, &intune.location, intune.registries.clone(), vec![EngineKind::Wslc]));
        }
        Allowlist { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Why `reference` can't be fetched for `engine`, if it can't. Without an engine, only the
    /// lists for every engine apply.
    pub fn check(&self, engine: Option<EngineKind>, reference: &str) -> Result<(), Refusal> {
        if self.rules.is_empty() || is_image_id(reference) {
            return Ok(());
        }
        for rule in self.rules.iter().filter(|r| r.applies(engine)) {
            rule.check(reference)?;
        }
        Ok(())
    }
}

// ───────────── Windows' list for WSL Containers ─────────────

/// What Intune or Group Policy set for WSL Containers.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Intune {
    pub location: String,
    pub registries: Vec<String>,
}

/// The registries in the policy's key: each string value, in the order of its number
/// (`AllowedRegistry1`, `AllowedRegistry2`…), and any multi-string value. `None` for an empty key.
#[cfg(any(windows, test))]
pub fn intune_from(key: &crate::policy::RegKey) -> Option<Intune> {
    use crate::policy::RegValue;
    let mut numbered: Vec<(u64, String)> = Vec::new();
    for (name, value) in &key.values {
        let order = name.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u64>().unwrap_or(u64::MAX);
        match value {
            RegValue::Sz(s) if !s.trim().is_empty() => numbered.push((order, s.trim().to_string())),
            RegValue::MultiSz(items) => numbered.extend(items.iter().filter(|i| !i.trim().is_empty()).map(|i| (order, i.trim().to_string()))),
            _ => {}
        }
    }
    numbered.sort_by_key(|(n, _)| *n);
    let registries: Vec<String> = numbered.into_iter().map(|(_, r)| r).take(500).collect();
    (!registries.is_empty()).then(|| Intune { location: INTUNE_LOCATION.into(), registries })
}

#[cfg(windows)]
fn read_intune() -> Option<Intune> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    crate::policy::registry::read(HKEY_LOCAL_MACHINE, INTUNE_KEY).ok().flatten().and_then(|key| intune_from(&key))
}

#[cfg(not(windows))]
fn read_intune() -> Option<Intune> {
    None
}

static INTUNE: RwLock<Option<Arc<Option<Intune>>>> = RwLock::new(None);

/// Windows' list, read once and again when View Policy reads the policy again.
pub fn intune() -> Arc<Option<Intune>> {
    #[cfg(test)]
    if let Some(list) = testing::intune() {
        return list;
    }
    if let Some(kept) = INTUNE.read_safe().clone() {
        return kept;
    }
    let read = Arc::new(read_intune());
    *INTUNE.write_safe() = Some(read.clone());
    read
}

/// Reads Windows' list again; true when it changed.
pub fn reload_intune() -> bool {
    let before = intune();
    let fresh = Arc::new(read_intune());
    let changed = *before != *fresh;
    *INTUNE.write_safe() = Some(fresh);
    changed
}

type Kept = (Arc<Policy>, Arc<Option<Intune>>, Arc<Allowlist>);
static CURRENT: RwLock<Option<Kept>> = RwLock::new(None);

/// The lists in effect, built again only when the policy or Windows' list changes. What's kept
/// holds both, so neither can be freed and another take its address.
pub fn current() -> Arc<Allowlist> {
    let policy = crate::policy::current();
    let intune = intune();
    #[cfg(test)]
    if testing::active() {
        return Arc::new(Allowlist::new(&policy, intune.as_ref().as_ref()));
    }
    if let Some((p, i, list)) = CURRENT.read_safe().as_ref()
        && Arc::ptr_eq(p, &policy)
        && Arc::ptr_eq(i, &intune)
    {
        return list.clone();
    }
    let list = Arc::new(Allowlist::new(&policy, intune.as_ref().as_ref()));
    *CURRENT.write_safe() = Some((policy, intune, list.clone()));
    list
}

/// Refuses `reference` on `engine` when a list leaves its registry out.
pub fn enforce(engine: EngineKind, reference: &str) -> EngineResult<()> {
    current().check(Some(engine), reference).map_err(EngineError::from)
}

// ───────────── Builds ─────────────

/// An image a Dockerfile pulls: a `FROM`, `COPY --from` or `RUN --mount=…,from=` that names an
/// image rather than an earlier stage, with build arguments filled in as Docker fills them.
#[derive(Debug, Clone, PartialEq)]
pub struct BaseImage {
    /// The line its instruction starts on, from 1.
    pub line: usize,
    pub reference: String,
}

/// Fills in `$NAME`, `${NAME}`, `${NAME:-default}` and `${NAME:+alternative}`; a name with no
/// value is empty, as in Docker.
fn expand(text: &str, args: &[(String, String)]) -> String {
    let value = |name: &str| args.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'{') {
            chars.next();
            let inner: String = chars.by_ref().take_while(|c| *c != '}').collect();
            let (name, rest) = inner.split_once(':').map_or((inner.as_str(), None), |(n, r)| (n, Some(r)));
            let set = value(name).filter(|v| !v.is_empty());
            out.push_str(&match rest {
                Some(r) if r.starts_with('-') => set.unwrap_or_else(|| expand(&r[1..], args)),
                Some(r) if r.starts_with('+') => set.map(|_| expand(&r[1..], args)).unwrap_or_default(),
                _ => set.unwrap_or_default(),
            });
        } else {
            let name: String = std::iter::from_fn(|| chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_')).collect();
            if name.is_empty() {
                out.push('$');
            } else {
                out.push_str(&value(&name).unwrap_or_default());
            }
        }
    }
    out
}

/// Every image a Dockerfile pulls. `build_args` are the values a build gives; they fill in the
/// `ARG`s the file declares, over their defaults.
pub fn base_images(text: &str, build_args: &[(String, String)]) -> Vec<BaseImage> {
    let escape = text
        .lines()
        .take_while(|l| l.trim_start().starts_with('#'))
        .find_map(|l| l.trim_start().trim_start_matches('#').trim().strip_prefix("escape=").map(|e| e.trim().chars().next().unwrap_or('\\')))
        .unwrap_or('\\');
    let mut images = Vec::new();
    let mut stages: Vec<String> = Vec::new();
    let mut global: Vec<(String, String)> = Vec::new();
    let mut local: Vec<(String, String)> = Vec::new();
    let mut in_stage = false;
    let given = |name: &str| build_args.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let mut logical = String::new();
    let mut start = 0;
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if logical.is_empty() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            start = index + 1;
        } else if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_suffix(escape) {
            logical.push_str(rest);
            logical.push(' ');
            continue;
        }
        logical.push_str(line);
        let statement = std::mem::take(&mut logical);
        let mut words = statement.split_whitespace();
        let Some(keyword) = words.next() else { continue };
        let words: Vec<&str> = words.collect();
        let is_stage = |stages: &[String], name: &str| stages.iter().any(|s| s.eq_ignore_ascii_case(name));
        match keyword.to_ascii_uppercase().as_str() {
            "ARG" => {
                for decl in words {
                    let (key, default) = match decl.split_once('=') {
                        Some((k, v)) => (k, Some(v.trim_matches('"').to_string())),
                        None => (decl, None),
                    };
                    let scope: Vec<(String, String)> = if in_stage { global.iter().chain(local.iter()).cloned().collect() } else { global.clone() };
                    let inherited = in_stage.then(|| global.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())).flatten();
                    let value = given(key).or_else(|| default.map(|d| expand(&d, &scope))).or(inherited).unwrap_or_default();
                    if in_stage { &mut local } else { &mut global }.push((key.to_string(), value));
                }
            }
            "FROM" => {
                in_stage = true;
                local.clear();
                let rest: Vec<&str> = words.into_iter().filter(|w| !w.starts_with("--")).collect();
                let Some(image) = rest.first() else { continue };
                let image = expand(image, &global);
                if let [_, as_kw, name, ..] = rest.as_slice()
                    && as_kw.eq_ignore_ascii_case("as")
                {
                    stages.push(name.to_string());
                }
                if !image.eq_ignore_ascii_case("scratch") && !is_stage(&stages, &image) {
                    images.push(BaseImage { line: start, reference: image });
                }
            }
            "COPY" | "ADD" | "RUN" => {
                let scope: Vec<(String, String)> = global.iter().chain(local.iter()).cloned().collect();
                for flag in words.iter().take_while(|w| w.starts_with("--")) {
                    let from = if let Some(from) = flag.strip_prefix("--from=") {
                        Some(from.to_string())
                    } else if let Some(mount) = flag.strip_prefix("--mount=") {
                        mount.split(',').find_map(|o| o.strip_prefix("from=")).map(str::to_string)
                    } else {
                        None
                    };
                    let Some(from) = from.map(|f| expand(f.trim_matches('"'), &scope)) else { continue };
                    if !from.is_empty() && !is_stage(&stages, &from) && !from.chars().all(|c| c.is_ascii_digit()) {
                        images.push(BaseImage { line: start, reference: from });
                    }
                }
            }
            _ => {}
        }
    }
    images
}

/// Refuses a Dockerfile that pulls an image from a registry a list leaves out, naming its line.
pub fn check_dockerfile(list: &Allowlist, engine: EngineKind, text: &str, build_args: &[(String, String)], shown: &str) -> Result<(), Refusal> {
    for image in base_images(text, build_args) {
        list.check(Some(engine), &image.reference).map_err(|r| Refusal { message: format!("{shown}, line {}: {}", image.line, r.message), ..r })?;
    }
    Ok(())
}

/// The Dockerfile a build reads: `dockerfile` (absolute, or under the context), or the context's
/// own `Dockerfile`, `Containerfile` or `dockerfile`.
fn dockerfile_path(context: &str, dockerfile: Option<&str>) -> Option<PathBuf> {
    let context = Path::new(context);
    match dockerfile.map(str::trim).filter(|f| !f.is_empty()) {
        Some(file) => {
            let file = PathBuf::from(file);
            Some(if file.is_absolute() { file } else { context.join(file) })
        }
        None => ["Dockerfile", "Containerfile", "dockerfile"].iter().map(|n| context.join(n)).find(|p| p.is_file()),
    }
}

fn file_label(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "The Dockerfile".into())
}

/// `type=registry,ref=ghcr.io/contoso/cache` → the reference.
fn cache_ref(option: &str) -> Option<&str> {
    option.split(',').find_map(|part| part.trim().strip_prefix("ref="))
}

/// Refuses a build whose Dockerfile pulls, or whose cache reads or writes, a registry a list leaves
/// out. Reads nothing when no list is in effect.
pub fn check_build(engine: EngineKind, spec: &BuildSpec) -> EngineResult<()> {
    let list = current();
    if list.is_empty() {
        return Ok(());
    }
    for cache in spec.cache_from.iter().chain(&spec.cache_to) {
        if matches!(cache.kind, CacheKind::Registry) {
            list.check(Some(engine), &cache.location)?;
        }
    }
    let Some(path) = dockerfile_path(&spec.context, spec.dockerfile.as_deref()) else { return Ok(()) };
    // A Dockerfile that's missing or too big fails the build on its own.
    let Ok(Some(text)) = crate::builds::read_dockerfile(&path) else { return Ok(()) };
    let args: Vec<(String, String)> = spec.build_args.iter().map(|a| (a.key.trim().to_string(), a.value.clone())).collect();
    check_dockerfile(&list, engine, &text, &args, &file_label(&path))?;
    Ok(())
}

/// Refuses the Dockerfile at `path` when it pulls from a registry a list leaves out, as
/// `check_build` does. While a list is in effect, a Dockerfile Quayside can't read is refused too,
/// since what it pulls can't be checked.
pub fn check_dockerfile_at(engine: EngineKind, path: &Path, build_args: &[(String, String)]) -> EngineResult<()> {
    let list = current();
    if list.is_empty() {
        return Ok(());
    }
    let Ok(Some(text)) = crate::builds::read_dockerfile(path) else {
        return Err(EngineError::Blocked(format!(
            "Quayside checks a build's base images against your organization's registries ({KEY}), and it couldn't read {}.",
            path.display()
        )));
    };
    check_dockerfile(&list, engine, &text, build_args, &file_label(path))?;
    Ok(())
}

/// Refuses a Bake target the same way: its Dockerfile, written inline or in a file, its named
/// contexts that are images, and its caches.
pub fn check_bake_target(engine: EngineKind, target: &crate::engine::bake::BakeTarget) -> EngineResult<()> {
    let list = current();
    if list.is_empty() {
        return Ok(());
    }
    let refused = |r: Refusal| EngineError::Blocked(format!("{}: {}", target.name, r.message));
    for named in &target.contexts {
        if let Some(image) = named.source.strip_prefix("docker-image://") {
            list.check(Some(engine), image).map_err(refused)?;
        }
    }
    for cache in target.cache_from.iter().chain(&target.cache_to) {
        if cache.contains("type=registry")
            && let Some(reference) = cache_ref(cache)
        {
            list.check(Some(engine), reference).map_err(refused)?;
        }
    }
    let args: Vec<(String, String)> = target.args.iter().filter_map(|a| Some((a.key.clone(), a.value.clone()?))).collect();
    let (text, shown) = match (&target.dockerfile_inline, &target.dockerfile_path) {
        (Some(inline), _) => (inline.clone(), "The inline Dockerfile".to_string()),
        (None, Some(path)) => match crate::builds::read_dockerfile(Path::new(path)) {
            Ok(Some(text)) => (text, file_label(Path::new(path))),
            _ => return Ok(()),
        },
        (None, None) => return Ok(()),
    };
    check_dockerfile(&list, engine, &text, &args, &shown).map_err(refused)
}

/// Refuses a Compose app before anything starts when a service would pull or build from a
/// registry a list leaves out, so it doesn't stop halfway. An image already on the engine is fine.
pub async fn check_project(backend: &crate::engine::Backend, project: &crate::engine::compose::Project) -> EngineResult<()> {
    let list = current();
    if list.is_empty() {
        return Ok(());
    }
    for service in &project.services {
        if let Some(spec) = crate::apps::build_spec(project, service) {
            check_build(backend.kind, &spec).map_err(|e| match e {
                EngineError::Blocked(m) => EngineError::Blocked(format!("{}: {m}", service.name)),
                other => other,
            })?;
            continue;
        }
        let image = project.image(service);
        if let Err(refusal) = list.check(Some(backend.kind), &image)
            && backend.inspect(crate::engine::ObjectType::Image, &image).await.is_err()
        {
            return Err(EngineError::Blocked(format!("{}: {}", service.name, refusal.message)));
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    //! Puts Windows' list in effect for one test's thread, as `policy::testing` does the policy.
    use std::{cell::RefCell, sync::Arc};

    use super::Intune;

    thread_local! {
        static INTUNE: RefCell<Option<Arc<Option<Intune>>>> = const { RefCell::new(None) };
    }

    pub struct Guard(Option<Arc<Option<Intune>>>);

    impl Drop for Guard {
        fn drop(&mut self) {
            let previous = self.0.take();
            INTUNE.with(|i| *i.borrow_mut() = previous);
        }
    }

    pub fn set(list: Option<Intune>) -> Guard {
        Guard(INTUNE.with(|i| i.borrow_mut().replace(Arc::new(list))))
    }

    pub(super) fn intune() -> Option<Arc<Option<Intune>>> {
        INTUNE.with(|i| i.borrow().clone())
    }

    /// Whether a test set either list, so nothing it sets is kept for other tests.
    pub(super) fn active() -> bool {
        intune().is_some() || crate::policy::testing::active()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::persist::fixtures;

    fn list(patterns: &[&str]) -> Allowlist {
        Allowlist::new(&crate::policy::from_value("policy.json", json!({ "registries": { "allow": patterns } })), None)
    }

    fn backend(kind: EngineKind) -> crate::engine::Backend {
        crate::engine::Backend { kind, exe: "no-such-engine.exe".into(), prefix: Vec::new() }
    }

    /// The cases `src/test/org.test.ts` checks the window's copy of these rules against.
    #[test]
    fn the_shared_cases_hold() {
        let cases: Value = serde_json::from_slice(&std::fs::read(fixtures::path("registry-allow/cases.json")).unwrap()).unwrap();
        let patterns: Vec<&str> = cases["patterns"].as_array().unwrap().iter().map(|p| p.as_str().unwrap()).collect();
        let allow = list(&patterns);
        for case in cases["cases"].as_array().unwrap() {
            let reference = case["reference"].as_str().unwrap();
            let result = allow.check(Some(EngineKind::Docker), reference);
            assert_eq!(result.is_ok(), case["allowed"].as_bool().unwrap(), "{reference}: {result:?}");
            if let Some(name) = case["blockedAs"].as_str() {
                let refusal = result.unwrap_err();
                assert_eq!(refusal.registry, name, "{reference}");
                assert!(refusal.message.contains(name) && refusal.message.contains("registries.allow"), "{}", refusal.message);
            }
            if let Some(expected) = case["origin"].as_str() {
                assert_eq!(origin(reference).map(|o| o.named()).as_deref(), Some(expected), "{reference}");
            }
        }
    }

    #[test]
    fn a_refusal_names_the_key_and_the_registry_never_the_whole_list() {
        let allow = list(&["mcr.microsoft.com", "ghcr.io/contoso", "*.azurecr.io"]);
        let refusal = allow.check(Some(EngineKind::Wslc), "redis:7").unwrap_err();
        assert_eq!(refusal.message, "Your organization doesn't allow images from docker.io (registries.allow).");
        for other in ["mcr.microsoft.com", "ghcr.io/contoso", "azurecr"] {
            assert!(!refusal.message.contains(other), "{}", refusal.message);
        }
        let partly = allow.check(Some(EngineKind::Wslc), "ghcr.io/other/app:1").unwrap_err();
        assert_eq!(partly.registry, "ghcr.io/other/app", "a registry the list allows part of is named with the repository");
        assert!(allow.check(Some(EngineKind::Wslc), "ghcr.io/contoso/app@sha256:0123").is_ok());
    }

    #[test]
    fn no_policy_allows_everything_and_an_empty_list_allows_nothing() {
        assert!(Allowlist::new(&Policy::default(), None).check(Some(EngineKind::Docker), "anything/at:all").is_ok());
        let none = list(&[]);
        assert!(!none.is_empty());
        assert!(none.check(Some(EngineKind::Docker), "mcr.microsoft.com/dotnet/sdk:9.0").is_err());
        assert!(none.check(Some(EngineKind::Docker), &"a".repeat(64)).is_ok(), "an image ID names an image already here");
    }

    #[test]
    fn windows_list_for_wsl_containers_reads_from_its_registry_key_and_limits_only_that_engine() {
        let key = crate::policy::testing::parse_reg(&std::fs::read(fixtures::path("v0.12.0/wsl-registry-allowlist.reg")).unwrap());
        let intune = intune_from(&key).unwrap();
        assert_eq!(intune.registries, ["mcr.microsoft.com", "ghcr.io", "contoso.azurecr.io"], "in the order of their numbers");
        let both = Allowlist::new(&crate::policy::from_value("p", json!({ "registries": { "allow": ["ghcr.io", "docker.io"] } })), Some(&intune));
        let wslc = both.check(Some(EngineKind::Wslc), "redis").unwrap_err();
        assert_eq!(wslc.key, INTUNE_NAME);
        assert_eq!(wslc.message, "Windows doesn't allow WSL Containers to use images from docker.io (WSLContainerRegistryAllowlist).");
        assert!(both.check(Some(EngineKind::Docker), "redis").is_ok(), "Windows' list is for WSL Containers only");
        assert_eq!(both.check(Some(EngineKind::Wslc), "quay.io/x/y").unwrap_err().key, KEY, "the organization's own list is checked first");
        assert!(both.check(Some(EngineKind::Wslc), "ghcr.io/x/y").is_ok());
        assert!(intune_from(&crate::policy::RegKey::default()).is_none(), "an empty key is no list");
    }

    #[test]
    fn the_hooks_put_a_policy_and_windows_list_in_effect_for_one_thread() {
        let _policy = crate::policy::testing::file(&fixtures::path("v0.12.0/policy.json"));
        assert!(enforce(EngineKind::Docker, "mcr.microsoft.com/dotnet/aspnet:9.0").is_ok());
        let err = enforce(EngineKind::Docker, "nginx").unwrap_err();
        assert!(matches!(&err, EngineError::Blocked(m) if m.contains("docker.io")), "{err:?}");
        assert_eq!(err.code(), "blocked");
        let _wsl = testing::set(Some(Intune { location: INTUNE_LOCATION.into(), registries: vec!["mcr.microsoft.com".into()] }));
        assert!(enforce(EngineKind::Wslc, "ghcr.io/contoso/app").unwrap_err().to_string().contains(INTUNE_NAME));
    }

    #[test]
    fn base_images_follow_build_arguments_and_skip_stages() {
        let text = "# syntax=docker/dockerfile:1\nARG REGISTRY=mcr.microsoft.com\nARG TAG\nFROM ${REGISTRY}/dotnet/sdk:9.0 AS build\nARG TAG=fallback\nCOPY --from=ghcr.io/contoso/tools:1 /bin/tool /tool\nRUN --mount=type=cache,target=/root/.nuget \\\n    --mount=type=bind,from=build,source=/src,target=/src dotnet build\nFROM build AS test\nFROM $REGISTRY/dotnet/aspnet:${TAG:-9.0}\nCOPY --from=build /app /app\nCOPY --from=0 /x /x\nFROM scratch\n";
        let found: Vec<(usize, String)> = base_images(text, &[]).into_iter().map(|b| (b.line, b.reference)).collect();
        assert_eq!(
            found,
            [(4, "mcr.microsoft.com/dotnet/sdk:9.0".to_string()), (6, "ghcr.io/contoso/tools:1".into()), (10, "mcr.microsoft.com/dotnet/aspnet:9.0".into())]
        );
        let given = base_images(text, &[("REGISTRY".into(), "docker.io/library".into())]);
        assert_eq!(given[0].reference, "docker.io/library/dotnet/sdk:9.0", "a build argument wins over the default");
        let escaped = base_images("# escape=`\nFROM `\n  redis:7\n", &[]);
        assert_eq!(escaped, [BaseImage { line: 2, reference: "redis:7".into() }], "the escape directive changes how lines continue");
    }

    #[test]
    fn a_build_names_the_dockerfile_line_that_reaches_a_blocked_registry() {
        let dir = std::env::temp_dir().join(format!("quayside-allow-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Dockerfile"),
            "FROM mcr.microsoft.com/dotnet/sdk:9.0 AS build\nRUN dotnet publish\nFROM nginx:1.29\nCOPY --from=build /app /usr/share/nginx/html\n",
        )
        .unwrap();
        let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
        let spec = BuildSpec { context: dir.to_string_lossy().into_owned(), ..Default::default() };
        let err = check_build(EngineKind::Docker, &spec).unwrap_err();
        assert_eq!(err.to_string(), "Dockerfile, line 3: Your organization doesn't allow images from docker.io (registries.allow).");
        let engine = backend(EngineKind::Docker);
        assert!(matches!(engine.args_build(&spec), Err(EngineError::Blocked(_))), "builds refuse it before running");
        std::fs::write(dir.join("Dockerfile"), "FROM mcr.microsoft.com/dotnet/aspnet:9.0\n").unwrap();
        assert!(engine.args_build(&spec).is_ok());
        let cached = BuildSpec {
            cache_from: vec![crate::engine::build::CacheOption { kind: CacheKind::Registry, location: "ghcr.io/contoso/cache".into(), all_stages: false }],
            ..spec
        };
        assert!(check_build(EngineKind::Docker, &cached).unwrap_err().to_string().contains("ghcr.io"), "a cache in a registry counts too");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn compose_up_stops_before_anything_starts_when_a_service_needs_a_blocked_registry() {
        let _policy = crate::policy::testing::value(json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
        let _windows = testing::set(None);
        let dir = std::env::temp_dir();
        let source = "services:\n  api:\n    image: mcr.microsoft.com/dotnet/aspnet:9.0\n  cache:\n    image: redis:7\n";
        let project = crate::engine::compose::parse(source, &dir.join("compose.yaml"), &dir, &Default::default()).unwrap();
        // The engine's CLI is missing, so no image is here already and each would be pulled.
        let err = check_project(&backend(EngineKind::Docker), &project).await.unwrap_err();
        assert_eq!(err.to_string(), "cache: Your organization doesn't allow images from docker.io (registries.allow).");
        let allowed = crate::engine::compose::parse(
            "services:\n  api:\n    image: mcr.microsoft.com/dotnet/aspnet:9.0\n",
            &dir.join("compose.yaml"),
            &dir,
            &Default::default(),
        )
        .unwrap();
        assert!(check_project(&backend(EngineKind::Docker), &allowed).await.is_ok());
    }

    #[test]
    fn checking_a_reference_takes_a_few_microseconds_at_most() {
        let allow = list(&["mcr.microsoft.com", "*.azurecr.io", "ghcr.io/contoso", "registry.contoso.com:5000/team", "quay.io", "docker.io/library"]);
        let refs = ["redis:7", "contoso.azurecr.io/web:1", "ghcr.io/other/app:2", "mcr.microsoft.com/dotnet/aspnet:9.0@sha256:abc"];
        let mut allowed = 0;
        let mut each: Vec<f64> = (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                for i in 0..20_000 {
                    allowed += usize::from(allow.check(Some(EngineKind::Docker), refs[i % refs.len()]).is_ok());
                }
                started.elapsed().as_nanos() as f64 / 20_000.0
            })
            .collect();
        each.sort_by(f64::total_cmp);
        assert!(allowed > 0);
        println!("A registry check takes {:.0} ns (median of 5 runs)", each[2]);
        // Release builds take about a microsecond; debug builds several.
        let budget = if cfg!(debug_assertions) { 20_000.0 } else { 2_000.0 };
        assert!(each[2] < budget, "{:.0} ns a check", each[2]);
    }
}
