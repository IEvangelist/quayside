//! The template catalog: `templates/catalog.json` and the Compose files in `templates/stacks`, built
//! into Quayside. `templates/README.md` says what each field means.

use std::{collections::BTreeMap, sync::OnceLock};
#[cfg(test)]
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};

use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::engine::compose;
use crate::engine::{
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
};

const CATALOG: &str = include_str!("../../../templates/catalog.json");

/// Each stack's Compose file, by its name in a template's `stack`.
pub const STACKS: &[(&str, &str)] = &[
    ("postgres-pgadmin.yaml", include_str!("../../../templates/stacks/postgres-pgadmin.yaml")),
    ("kafka-ui.yaml", include_str!("../../../templates/stacks/kafka-ui.yaml")),
    ("servicebus.yaml", include_str!("../../../templates/stacks/servicebus.yaml")),
    ("eventhubs.yaml", include_str!("../../../templates/stacks/eventhubs.yaml")),
];

/// The icons the Templates page draws (`src/lib/templates.ts`).
#[cfg(test)]
pub const ICONS: &[&str] = &[
    "database",
    "server",
    "leaf",
    "zap",
    "rabbit",
    "logs",
    "radio-tower",
    "mail",
    "archive",
    "key",
    "cloud",
    "cloud-cog",
    "dashboard",
    "aspire",
    "activity",
    "chart",
    "layers",
];

/// How long a launch waits for its template to be ready when the template doesn't say.
pub const READY_TIMEOUT_SECS: u64 = 180;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(rename = "$schema", default)]
    _schema: Option<String>,
    /// The catalog's format; its tests check it's the one this code reads.
    #[serde(rename = "version")]
    _version: u32,
    pub categories: Vec<Category>,
    pub templates: Vec<Template>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub name: String,
    pub category: String,
    pub icon: String,
    pub summary: String,
    pub description: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub stack: Option<String>,
    pub platforms: Vec<String>,
    pub size: Size,
    #[serde(default)]
    pub memory: Option<String>,
    #[serde(default = "yes")]
    pub auth: bool,
    #[serde(default)]
    pub values: Vec<Value>,
    pub ports: Vec<Port>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub command: Option<Vec<String>>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub volumes: Vec<Mount>,
    #[serde(default)]
    pub health: Option<Health>,
    pub ready: Ready,
    #[serde(default)]
    pub ready_timeout: Option<u64>,
    #[serde(default)]
    pub open: Option<Open>,
    #[serde(default)]
    pub accept: Option<Accept>,
    pub connections: Vec<Connection>,
    pub docs: String,
    #[serde(default)]
    pub licenses: Vec<License>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Size {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amd64: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm64: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Value {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub generate: Option<Generate>,
    #[serde(default)]
    pub input: Option<Input>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Generate {
    /// 24 letters and digits, with at least one capital, lowercase letter and digit.
    Password,
    /// 40 letters and digits.
    Secret,
    /// 20 capitals and digits, like an S3 access key ID.
    AccessKey,
    /// A Kafka cluster ID: 16 random bytes in URL-safe Base64.
    ClusterId,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    pub help: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub id: String,
    pub label: String,
    pub container: ContainerPort,
    pub preferred: u16,
    #[serde(default = "tcp")]
    pub protocol: String,
}

fn tcp() -> String {
    "tcp".into()
}

/// The port inside the container, or the same port it's published on.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ContainerPort {
    Fixed(u16),
    Host(SameAsHost),
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum SameAsHost {
    #[serde(rename = "host")]
    Host,
}

impl ContainerPort {
    /// The container's port when the host's is `host`.
    pub fn for_host(self, host: u16) -> u16 {
        match self {
            ContainerPort::Fixed(p) => p,
            ContainerPort::Host(_) => host,
        }
    }

    pub fn fixed(self) -> Option<u16> {
        match self {
            ContainerPort::Fixed(p) => Some(p),
            ContainerPort::Host(_) => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub id: String,
    pub target: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Health {
    pub command: String,
    pub interval: String,
    pub timeout: String,
    pub start_period: String,
    pub retries: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Ready {
    pub port: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub any_status: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub port: String,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    #[serde(default)]
    pub env: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct License {
    pub name: String,
    pub url: String,
}

impl Template {
    pub fn is_stack(&self) -> bool {
        self.stack.is_some()
    }

    pub fn value(&self, id: &str) -> Option<&Value> {
        self.values.iter().find(|v| v.id == id)
    }

    pub fn port(&self, id: &str) -> Option<&Port> {
        self.ports.iter().find(|p| p.id == id)
    }

    /// The stack's Compose file as the catalog has it.
    pub fn stack_text(&self) -> Option<&'static str> {
        let file = self.stack.as_deref()?;
        STACKS.iter().find(|(name, _)| *name == file).map(|(_, text)| *text)
    }

    /// The images it runs, pinned: its own, or each its stack names.
    pub fn images(&self) -> Vec<String> {
        match (&self.image, self.stack_text()) {
            (Some(image), _) => vec![image.clone()],
            (None, Some(text)) => stack_images(text),
            (None, None) => Vec::new(),
        }
    }

    pub fn ready_timeout(&self) -> u64 {
        self.ready_timeout.unwrap_or(READY_TIMEOUT_SECS)
    }

    /// Whether a stack waits for one of its services to report healthy before starting another.
    pub fn waits_on_health(&self) -> bool {
        self.stack_text().is_some_and(|t| t.contains("service_healthy"))
    }
}

/// `image:` references in a Compose file, in order.
pub fn stack_images(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("image:"))
        .map(|rest| rest.trim().trim_matches(['"', '\'']).split_whitespace().next().unwrap_or_default().to_string())
        .filter(|r| !r.is_empty())
        .collect()
}

/// `docker.io/library/postgres:18.7-alpine@sha256:…` as people read it: `postgres:18.7-alpine`.
pub fn display_image(reference: &str) -> String {
    let unpinned = reference.split('@').next().unwrap_or(reference);
    unpinned.strip_prefix("docker.io/library/").or_else(|| unpinned.strip_prefix("docker.io/")).unwrap_or(unpinned).to_string()
}

/// The catalog, read once. It's built into Quayside and its tests check it, so this fails only on a bug.
pub fn catalog() -> EngineResult<&'static Catalog> {
    static CATALOG_CELL: OnceLock<Result<Catalog, String>> = OnceLock::new();
    CATALOG_CELL
        .get_or_init(|| serde_json::from_str(CATALOG).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| EngineError::Io(format!("Quayside's template catalog didn't load: {e}")))
}

pub fn find(id: &str) -> EngineResult<&'static Template> {
    catalog()?.templates.iter().find(|t| t.id == id).ok_or_else(|| EngineError::InvalidInput(format!("Quayside has no template named {}.", visible(id))))
}

/// Text from the webview or an agent, safe to put in a message.
pub fn visible(text: &str) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).take(60).collect();
    format!("“{cleaned}”")
}

// ───────────── Placeholders ─────────────

/// `{id}`, `{port.<id>}` and `{name}` filled in from `lookup`. `{{` and `}}` are literal braces.
pub fn render(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
            continue;
        }
        if let Some(after) = tail.strip_prefix("}}") {
            out.push('}');
            rest = after;
            continue;
        }
        if tail.starts_with('}') {
            return Err(format!("“{text}” has a }} that closes nothing."));
        }
        let end = tail.find('}').ok_or_else(|| format!("“{text}” opens a {{ that never closes."))?;
        let key = &tail[1..end];
        out.push_str(&lookup(key).ok_or_else(|| format!("“{text}” names {{{key}}}, which the template doesn't have."))?);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The placeholders `text` names.
pub fn placeholders(text: &str) -> Vec<String> {
    let found = std::cell::RefCell::new(Vec::new());
    let _ = render(text, &|key| {
        found.borrow_mut().push(key.to_string());
        Some(String::new())
    });
    found.into_inner()
}

/// The Compose variable a stack reads a value as: `QS_<ID>`.
pub fn stack_var(id: &str) -> String {
    format!("QS_{}", id.to_ascii_uppercase())
}

/// The Compose variable a stack reads a port's host port as: `QS_<ID>_PORT`.
pub fn stack_port_var(id: &str) -> String {
    format!("QS_{}_PORT", id.to_ascii_uppercase())
}

// ───────────── Where it runs ─────────────

/// This computer's architecture as images name it.
pub fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn arch_name(arch: &str) -> &str {
    match arch {
        "amd64" => "x64",
        "arm64" => "Arm",
        other => other,
    }
}

/// "x64", "x64 and Arm": the host architectures an image list covers.
pub fn platforms_text(platforms: &[String]) -> String {
    let names: Vec<&str> = ["amd64", "arm64"].into_iter().filter(|a| platforms.iter().any(|p| p == &format!("linux/{a}"))).map(arch_name).collect();
    match names.as_slice() {
        [] => "no PC Quayside runs on".into(),
        [one] => (*one).to_string(),
        _ => names.join(" and "),
    }
}

/// Whether `t` can launch on `engine` on a computer of `arch`, and why not.
pub fn support(t: &Template, engine: EngineKind, arch: &str) -> Support {
    if !t.platforms.iter().any(|p| p == &format!("linux/{arch}")) {
        return Support::Unsupported { reason: format!("{} runs on {} only, and this computer is {}.", t.name, platforms_text(&t.platforms), arch_name(arch)) };
    }
    if engine == EngineKind::Apple && t.waits_on_health() {
        return Support::Unsupported { reason: format!("{} waits for a health check, and Apple's containers don't run health checks.", t.name) };
    }
    // A template whose image comes from a registry the organization's policy leaves out can't launch.
    let allow = crate::org::allow::current();
    if let Some(refusal) = t.images().iter().find_map(|image| allow.check(Some(engine), image).err()) {
        return Support::Unsupported { reason: refusal.message };
    }
    Support::Available
}

// ───────────── What the Templates page shows ─────────────

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CatalogView {
    /// This computer's architecture: amd64 or arm64.
    pub arch: String,
    pub categories: Vec<Category>,
    pub templates: Vec<TemplateView>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TemplateView {
    pub id: String,
    pub name: String,
    pub category: String,
    pub icon: String,
    pub summary: String,
    pub description: String,
    /// `container` or `stack`.
    pub kind: &'static str,
    /// The images it runs, as people read them.
    pub images: Vec<String>,
    pub platforms: Vec<String>,
    /// "x64 and Arm".
    pub platforms_text: String,
    /// Bytes to download on this computer, before anything is already there.
    pub size: Option<u64>,
    pub memory: Option<String>,
    pub auth: bool,
    pub values: Vec<ValueView>,
    pub ports: Vec<PortView>,
    /// What keeps its data: volume ids for a container, the stack's volumes for a stack.
    pub volumes: Vec<String>,
    pub web: bool,
    pub accept: bool,
    pub licenses: Vec<License>,
    pub docs: String,
    #[serde(flatten)]
    pub support: Support,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ValueView {
    pub id: String,
    pub label: String,
    pub secret: bool,
    /// `fixed`, `generated` or `input`.
    pub kind: &'static str,
    /// A fixed value that isn't secret.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Input>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PortView {
    pub id: String,
    pub label: String,
    /// The port inside the container; `None` when it's the same as the host's.
    pub container: Option<u16>,
    pub preferred: u16,
    pub protocol: String,
}

impl TemplateView {
    pub fn of(t: &Template, engine: EngineKind, arch: &str) -> TemplateView {
        let size = match arch {
            "amd64" => t.size.amd64,
            "arm64" => t.size.arm64,
            _ => None,
        };
        let volumes = if t.is_stack() { t.stack_text().map(stack_volumes).unwrap_or_default() } else { t.volumes.iter().map(|v| v.id.clone()).collect() };
        TemplateView {
            id: t.id.clone(),
            name: t.name.clone(),
            category: t.category.clone(),
            icon: t.icon.clone(),
            summary: t.summary.clone(),
            description: t.description.clone(),
            kind: if t.is_stack() { "stack" } else { "container" },
            images: t.images().iter().map(|i| display_image(i)).collect(),
            platforms: t.platforms.clone(),
            platforms_text: platforms_text(&t.platforms),
            size,
            memory: t.memory.clone(),
            auth: t.auth,
            values: t
                .values
                .iter()
                .map(|v| ValueView {
                    id: v.id.clone(),
                    label: v.label.clone(),
                    secret: v.secret,
                    kind: if v.input.is_some() {
                        "input"
                    } else if v.generate.is_some() {
                        "generated"
                    } else {
                        "fixed"
                    },
                    value: v.value.clone().filter(|_| !v.secret),
                    input: v.input.clone(),
                })
                .collect(),
            ports: t
                .ports
                .iter()
                .map(|p| PortView {
                    id: p.id.clone(),
                    label: p.label.clone(),
                    container: p.container.fixed(),
                    preferred: p.preferred,
                    protocol: p.protocol.clone(),
                })
                .collect(),
            volumes,
            web: t.open.is_some(),
            accept: t.accept.is_some(),
            licenses: t.licenses.clone(),
            docs: t.docs.clone(),
            support: support(t, engine, arch),
        }
    }
}

/// The catalog as the Templates page shows it for `engine` on this computer.
pub fn view(engine: EngineKind) -> EngineResult<CatalogView> {
    let c = catalog()?;
    let arch = host_arch();
    Ok(CatalogView {
        arch: arch.to_string(),
        categories: c.categories.clone(),
        templates: c.templates.iter().map(|t| TemplateView::of(t, engine, arch)).collect(),
    })
}

/// The top-level volume keys a Compose file declares.
pub fn stack_volumes(text: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            inside = line.trim_end() == "volumes:";
            continue;
        }
        if inside
            && let Some(key) = line.strip_prefix("  ").and_then(|l| l.trim_end().strip_suffix(':'))
            && !key.starts_with(' ')
        {
            keys.push(key.to_string());
        }
    }
    keys
}

// ───────────── Checks the catalog has to pass ─────────────

/// Everything wrong with the catalog. Tests run this; an empty list means every template can launch.
#[cfg(test)]
pub fn problems(c: &Catalog) -> Vec<String> {
    let mut out = Vec::new();
    let ids_ok =
        |id: &str| !id.is_empty() && id.len() <= 32 && id.split('-').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    let key_ok = |k: &str| k.starts_with(|c: char| c.is_ascii_lowercase()) && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if c._version != 1 {
        out.push(format!("version is {}, and Quayside reads 1.", c._version));
    }
    let categories: BTreeSet<&str> = c.categories.iter().map(|x| x.id.as_str()).collect();
    if categories.len() != c.categories.len() {
        out.push("Two categories share an id.".into());
    }
    let mut seen = BTreeSet::new();
    for t in &c.templates {
        let at = |what: String| format!("{}: {what}", t.id);
        if !ids_ok(&t.id) {
            out.push(at("isn't a lowercase id with hyphens.".into()));
        }
        if !seen.insert(t.id.as_str()) {
            out.push(at("is listed twice.".into()));
        }
        if !categories.contains(t.category.as_str()) {
            out.push(at(format!("category {} isn't in categories.", t.category)));
        }
        if !ICONS.contains(&t.icon.as_str()) {
            out.push(at(format!("icon {} isn't one the Templates page draws.", t.icon)));
        }
        if t.platforms.is_empty() || (t.size.amd64.is_none() && t.size.arm64.is_none()) {
            out.push(at("has no platforms or size: run scripts/templates-refresh.mjs.".into()));
        }
        match (&t.image, &t.stack) {
            (Some(image), None) => {
                if !pinned(image) {
                    out.push(at(format!("{image} isn't pinned to a digest: run scripts/templates-refresh.mjs.")));
                }
            }
            (None, Some(file)) => match t.stack_text() {
                None => out.push(at(format!("stack {file} isn't in STACKS."))),
                Some(text) => out.extend(stack_problems(t, text).into_iter().map(at)),
            },
            _ => out.push(at("needs exactly one of image and stack.".into())),
        }
        if t.is_stack() && (!t.env.is_empty() || t.command.is_some() || t.hostname.is_some() || !t.volumes.is_empty() || t.health.is_some()) {
            out.push(at("is a stack, so its env, command, hostname, volumes and health check belong in its Compose file.".into()));
        }
        let mut values = BTreeSet::new();
        for v in &t.values {
            if !key_ok(&v.id) || !values.insert(v.id.as_str()) {
                out.push(at(format!("value {} needs a unique lowercase id.", v.id)));
            }
            let sources = usize::from(v.value.is_some()) + usize::from(v.generate.is_some()) + usize::from(v.input.is_some());
            if sources != 1 {
                out.push(at(format!("value {} needs exactly one of value, generate and input.", v.id)));
            }
            if matches!(v.generate, Some(Generate::Password | Generate::Secret)) && !v.secret {
                out.push(at(format!("value {} is a generated password, so mark it secret.", v.id)));
            }
        }
        let mut ports = BTreeSet::new();
        let mut preferred = BTreeSet::new();
        for p in &t.ports {
            if !key_ok(&p.id) || !ports.insert(p.id.as_str()) {
                out.push(at(format!("port {} needs a unique lowercase id.", p.id)));
            }
            if p.preferred < 1024 || !preferred.insert(p.preferred) {
                out.push(at(format!("port {} prefers {}, which is privileged or used twice.", p.id, p.preferred)));
            }
            if p.protocol != "tcp" && p.protocol != "udp" {
                out.push(at(format!("port {} has protocol {}.", p.id, p.protocol)));
            }
            if matches!(p.container, ContainerPort::Host(_)) && (t.is_stack() || !t.env.values().any(|v| v.contains(&format!("{{port.{}}}", p.id)))) {
                out.push(at(format!("port {} listens on the host's port, so its env has to pass {{port.{}}} to the container.", p.id, p.id)));
            }
        }
        let known = |key: &str| key == "name" || values.contains(key) || key.strip_prefix("port.").is_some_and(|p| ports.contains(p));
        let mut texts: Vec<(&str, &str)> = t.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        if let Some(command) = &t.command {
            texts.extend(command.iter().map(|a| ("command", a.as_str())));
        }
        if let Some(h) = &t.hostname {
            texts.push(("hostname", h));
        }
        if let Some(o) = &t.open {
            texts.push(("open", &o.path));
        }
        texts.extend(t.connections.iter().map(|x| (x.label.as_str(), x.value.as_str())));
        for (place, text) in texts {
            if let Err(e) = render(text, &|key| known(key).then(String::new)) {
                out.push(at(format!("{place}: {e}")));
            }
        }
        for k in t.env.keys() {
            if !(k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
                out.push(at(format!("env {k} isn't a variable name.")));
            }
        }
        if !ports.contains(t.ready.port.as_str()) {
            out.push(at(format!("ready names port {}, which it doesn't have.", t.ready.port)));
        }
        if let Some(o) = &t.open
            && !ports.contains(o.port.as_str())
        {
            out.push(at(format!("open names port {}, which it doesn't have.", o.port)));
        }
        let volume_ids: BTreeSet<&str> = t.volumes.iter().map(|v| v.id.as_str()).collect();
        if volume_ids.len() != t.volumes.len() || t.volumes.iter().any(|v| !key_ok(&v.id) || !v.target.starts_with('/') || v.target.contains(':')) {
            out.push(at("volumes need unique lowercase ids and full paths.".into()));
        }
        if let Some(a) = &t.accept {
            if t.licenses.is_empty() {
                out.push(at("asks for its licenses to be accepted but lists none.".into()));
            }
            if t.is_stack() == a.env.is_some() {
                out.push(at("accept.env is for a container; a stack reads QS_ACCEPT.".into()));
            }
        }
        if !t.docs.starts_with("https://") || t.licenses.iter().any(|l| !l.url.starts_with("https://")) {
            out.push(at("links must use https.".into()));
        }
        if t.connections.is_empty() {
            out.push(at("has no connections to show.".into()));
        }
    }
    out
}

/// `…:tag@sha256:` and 64 lowercase hex digits.
#[cfg(test)]
pub fn pinned(reference: &str) -> bool {
    reference.split_once("@sha256:").is_some_and(|(name, hex)| {
        name.rsplit('/').next().is_some_and(|last| last.contains(':')) && hex.len() == 64 && hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    })
}

/// The variables a stack may read, each with a value a launch could give it, for checking it parses.
#[cfg(test)]
fn sample_vars(t: &Template) -> HashMap<String, String> {
    let mut vars = HashMap::from([("QS_NAME".to_string(), "sample".to_string()), ("QS_BIND".to_string(), "127.0.0.1".to_string())]);
    if let Some(a) = &t.accept {
        vars.insert("QS_ACCEPT".into(), a.value.clone());
    }
    for v in &t.values {
        vars.insert(stack_var(&v.id), "Sample1".into());
    }
    for p in &t.ports {
        vars.insert(stack_port_var(&p.id), p.preferred.to_string());
    }
    vars
}

#[cfg(test)]
fn stack_problems(t: &Template, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let vars = sample_vars(t);
    let used: BTreeSet<String> = text
        .match_indices("${")
        .filter_map(|(at, _)| {
            let rest = &text[at + 2..];
            let end = rest.find(['}', ':', '-', '?'])?;
            Some(rest[..end].to_string())
        })
        .collect();
    let file = t.stack.as_deref().unwrap_or_default();
    for var in &used {
        if !vars.contains_key(var) {
            out.push(format!("{file} reads ${{{var}}}, which the template doesn't give it."));
        }
    }
    for v in &t.values {
        if !used.contains(&stack_var(&v.id)) && !t.connections.iter().any(|c| c.value.contains(&format!("{{{}}}", v.id))) {
            out.push(format!("value {} isn't used by its stack or its connections.", v.id));
        }
        if v.secret && !text.contains(&format!("${{{}:?", stack_var(&v.id))) {
            out.push(format!("its stack should read the secret {} as ${{{}:?…}}, so a missing one stops it.", v.id, stack_var(&v.id)));
        }
    }
    for p in &t.ports {
        if !used.contains(&stack_port_var(&p.id)) {
            out.push(format!("port {} isn't published by its stack as ${{{}}}.", p.id, stack_port_var(&p.id)));
        }
    }
    if !text.contains("${QS_BIND}:") {
        out.push("its stack doesn't publish its ports on ${QS_BIND}.".into());
    }
    for image in stack_images(text) {
        if !pinned(&image) {
            out.push(format!("{image} isn't pinned to a digest: run scripts/templates-refresh.mjs."));
        }
    }
    if let Err(e) = compose::parse(&format!("name: sample\n{text}"), Path::new("compose.yaml"), Path::new("."), &vars) {
        out.push(format!("its stack doesn't parse: {e}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static Catalog {
        catalog().unwrap()
    }

    #[test]
    fn the_catalog_has_no_problems() {
        let problems = problems(sample());
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn every_image_is_pinned_to_a_digest() {
        for t in &sample().templates {
            let images = t.images();
            assert!(!images.is_empty(), "{}", t.id);
            for image in images {
                assert!(pinned(&image), "{}: {image}", t.id);
            }
        }
        assert!(!pinned("docker.io/library/postgres:18"));
        assert!(!pinned(&format!("docker.io/library/postgres@sha256:{}", "a".repeat(64))), "a digest without its tag says nothing to people reading it");
        assert!(!pinned(&format!("localhost:5000/postgres@sha256:{}", "a".repeat(64))), "the registry's port isn't a tag");
        assert!(!pinned(&format!("docker.io/library/postgres:18@sha256:{}", "A".repeat(64))));
    }

    #[test]
    fn it_has_the_templates_the_spec_names() {
        let ids: Vec<&str> = sample().templates.iter().map(|t| t.id.as_str()).collect();
        for id in [
            "postgres",
            "mysql",
            "mariadb",
            "sqlserver",
            "mongodb",
            "valkey",
            "rabbitmq",
            "kafka",
            "nats",
            "mailpit",
            "rustfs",
            "keycloak",
            "azurite",
            "cosmosdb",
            "servicebus",
            "eventhubs",
            "localstack",
            "aspire-dashboard",
            "jaeger",
            "otel-lgtm",
            "postgres-pgadmin",
            "kafka-ui",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn checks_catch_a_template_that_cant_launch() {
        let mut c = sample().clone();
        let t = c.templates.iter_mut().find(|t| t.id == "postgres").unwrap();
        t.image = Some("docker.io/library/postgres:18".into());
        t.connections[0].value = "postgresql://{user}:{pasword}@localhost:{port.postgres}".into();
        t.ready.port = "web".into();
        t.values[1].secret = false;
        let found = problems(&c).join("\n");
        assert!(found.contains("isn't pinned"), "{found}");
        assert!(found.contains("{pasword}"), "{found}");
        assert!(found.contains("ready names port web"), "{found}");
        assert!(found.contains("mark it secret"), "{found}");
    }

    #[test]
    fn checks_catch_a_stack_that_reads_what_it_isnt_given() {
        let mut c = sample().clone();
        let t = c.templates.iter_mut().find(|t| t.id == "postgres-pgadmin").unwrap();
        t.values.retain(|v| v.id != "pgadmin_password");
        let found = problems(&c).join("\n");
        assert!(found.contains("${QS_PGADMIN_PASSWORD}"), "{found}");
    }

    #[test]
    fn renders_values_ports_and_the_name() {
        let lookup = |key: &str| match key {
            "user" => Some("app".to_string()),
            "port.db" => Some("5433".to_string()),
            "name" => Some("db-2".to_string()),
            _ => None,
        };
        assert_eq!(render("postgresql://{user}@localhost:{port.db}/{name}", &lookup).unwrap(), "postgresql://app@localhost:5433/db-2");
        assert_eq!(render("{{\"json\": true}}", &lookup).unwrap(), "{\"json\": true}");
        assert!(render("{nope}", &lookup).unwrap_err().contains("{nope}"));
        assert!(render("{user", &lookup).is_err());
        assert!(render("user}", &lookup).is_err());
        assert_eq!(placeholders("a {user} b {port.db} {{c}}"), ["user", "port.db"]);
    }

    #[test]
    fn says_where_a_template_cant_run() {
        let sql = find("sqlserver").unwrap();
        assert_eq!(support(sql, EngineKind::Docker, "amd64"), Support::Available);
        let Support::Unsupported { reason } = support(sql, EngineKind::Docker, "arm64") else { panic!("SQL Server's image is x64 only") };
        assert_eq!(reason, "SQL Server runs on x64 only, and this computer is Arm.");
        let bus = find("servicebus").unwrap();
        assert!(bus.waits_on_health());
        assert!(matches!(support(bus, EngineKind::Apple, "amd64"), Support::Unsupported { .. }));
        assert_eq!(support(find("postgres").unwrap(), EngineKind::Apple, "arm64"), Support::Available);
    }

    #[test]
    fn a_template_from_a_registry_the_policy_leaves_out_says_so() {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "allow": ["mcr.microsoft.com"] } }));
        let _windows = crate::org::allow::testing::set(None);
        assert_eq!(support(find("sqlserver").unwrap(), EngineKind::Docker, "amd64"), Support::Available, "SQL Server comes from mcr.microsoft.com");
        let Support::Unsupported { reason } = support(find("postgres").unwrap(), EngineKind::Docker, "amd64") else { panic!("Postgres comes from Docker Hub") };
        assert_eq!(reason, "Your organization doesn't allow images from docker.io (registries.allow).");
    }

    #[test]
    fn the_view_hides_secrets_and_names_stack_volumes() {
        let view = view(EngineKind::Wslc).unwrap();
        let pg = view.templates.iter().find(|t| t.id == "postgres").unwrap();
        let password = pg.values.iter().find(|v| v.id == "password").unwrap();
        assert_eq!((password.kind, password.value.as_deref(), password.secret), ("generated", None, true));
        assert_eq!(pg.values[0].value.as_deref(), Some("postgres"));
        assert_eq!(pg.images, ["postgres:18.7-alpine"]);
        let stack = view.templates.iter().find(|t| t.id == "postgres-pgadmin").unwrap();
        assert_eq!(stack.kind, "stack");
        assert_eq!(stack.volumes, ["data", "pgadmin"]);
        assert_eq!(stack.images, ["postgres:18.7-alpine", "dpage/pgadmin4:9.20.0"]);
        let token = view.templates.iter().find(|t| t.id == "localstack").unwrap().values.iter().find(|v| v.id == "token").unwrap();
        assert_eq!(token.kind, "input");
        assert_eq!(
            display_image("mcr.microsoft.com/mssql/server:2025-CU11-GDR1-ubuntu-24.04@sha256:abc"),
            "mcr.microsoft.com/mssql/server:2025-CU11-GDR1-ubuntu-24.04"
        );
    }
}
