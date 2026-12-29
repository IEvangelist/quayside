//! What adding a server means: the settings it asks for, where its process comes from, what its
//! sandbox may reach, and the command that starts it. Everything here is worked out from the
//! registry's entry and the values you give, before anything runs, so the review shows exactly
//! what will happen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::catalog::{Argument, CatalogServer, Input, Package, Remote, clean, known_hosts};
use crate::engine::error::{EngineError, EngineResult};

/// Node for npm packages and uv for PyPI ones; both pulled by the engine, outside the sandbox.
pub const NODE_IMAGE: &str = "docker.io/library/node:24-alpine";
pub const UV_IMAGE: &str = "ghcr.io/astral-sh/uv:python3.13-bookworm-slim";
/// Where a shared folder appears in a server's sandbox.
pub const FOLDERS: &str = "/mcp/folders";
/// The most settings one server takes.
const MAX_SETTINGS: usize = 32;
/// The most characters one value may hold.
const MAX_VALUE: usize = 4_096;

/// Where a server's process comes from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Source {
    /// An npm package, run with `npx` in Node's image.
    Npm {
        package: String,
        version: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registry: Option<String>,
    },
    /// A PyPI package, run with `uvx` in uv's image.
    Pypi { package: String, version: String },
    /// An image whose own entrypoint is the server.
    Oci { image: String },
    /// A server elsewhere, reached over Streamable HTTP.
    Remote { url: String },
    /// A way Quayside can't run, kept so the catalog can name it: its registry type and identifier.
    Other { what: String },
}

impl Source {
    pub fn is_remote(&self) -> bool {
        matches!(self, Source::Remote { .. })
    }

    /// The image its sandbox runs, for a server on this computer.
    pub fn image(&self) -> Option<String> {
        match self {
            Source::Npm { .. } => Some(NODE_IMAGE.into()),
            Source::Pypi { .. } => Some(UV_IMAGE.into()),
            Source::Oci { image } => Some(image.clone()),
            Source::Remote { .. } | Source::Other { .. } => None,
        }
    }

    /// In a few words, for the catalog and the server's page: `npm @scope/name 1.2.3`.
    pub fn label(&self) -> String {
        match self {
            Source::Npm { package, version, .. } => format!("npm {package} {version}"),
            Source::Pypi { package, version } => format!("PyPI {package} {version}"),
            Source::Oci { image } => format!("image {image}"),
            Source::Remote { url } => url.clone(),
            Source::Other { what } => what.clone(),
        }
    }
}

/// What a setting fills in.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Target {
    /// An environment variable, whole or from a template whose variables are settings of their own.
    Env {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<String>,
    },
    /// A header sent to a remote server, whole or from a template.
    Header {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<String>,
    },
    /// One of a template's variables; `of` is the key of the setting whose template uses it.
    Var { of: String, name: String },
    /// A package argument: a flag with its value, or a value alone.
    Arg {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flag: Option<String>,
        #[serde(default)]
        repeated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<String>,
    },
    /// A part of a remote's URL.
    Url { name: String },
}

/// One thing a server takes. Most come from you; `fixed` ones come from its entry as they are.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    /// Unique within the server: `env:NAME`, `header:Name`, `var:<of>:<name>`, `arg:<n>` or `url:<name>`.
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub required: bool,
    /// Kept in the credential store, never in Quayside's files, logs or the call log.
    #[serde(default)]
    pub secret: bool,
    /// A folder on this computer, shared with the server's sandbox.
    #[serde(default)]
    pub folder: bool,
    /// Its value is the entry's own (`default`), not one you give.
    #[serde(default)]
    pub fixed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    pub target: Target,
}

impl Setting {
    /// Whether you give this setting a value: not fixed, and not a template filled from its variables.
    pub fn asked(&self) -> bool {
        !self.fixed
            && !matches!(&self.target, Target::Env { template: Some(_), .. } | Target::Header { template: Some(_), .. } | Target::Arg { template: Some(_), .. })
    }
}

/// A way to run a server, as the catalog offers it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Way {
    /// Its index among the entry's packages then remotes, which adding names.
    pub index: usize,
    pub source: Source,
    pub settings: Vec<Setting>,
    /// Hosts its sandbox reaches from the start; empty for a remote server.
    pub hosts: Vec<String>,
    /// What its entry asks for that Quayside leaves out, each said in a sentence.
    pub ignored: Vec<String>,
    /// Why Quayside can't run it this way, when it can't.
    pub unsupported: Option<String>,
}

/// Every way a catalog entry offers to run the server: its packages, then its remotes.
pub fn ways(server: &CatalogServer) -> Vec<Way> {
    let mut out: Vec<Way> = Vec::new();
    for p in &server.packages {
        let index = out.len();
        out.push(match package_way(server, p) {
            Ok(way) => Way { index, ..way },
            Err(why) => Way { index, source: rough_source(p), settings: Vec::new(), hosts: Vec::new(), ignored: Vec::new(), unsupported: Some(why) },
        });
    }
    for r in &server.remotes {
        let index = out.len();
        out.push(match remote_way(r) {
            Ok((source, settings)) => Way { index, source, settings, hosts: Vec::new(), ignored: Vec::new(), unsupported: None },
            Err(why) => Way {
                index,
                source: Source::Remote { url: r.url.clone() },
                settings: Vec::new(),
                hosts: Vec::new(),
                ignored: Vec::new(),
                unsupported: Some(why),
            },
        });
    }
    out
}

/// What an unsupported package is, so the catalog can still name it.
fn rough_source(p: &Package) -> Source {
    match p.registry_type.as_str() {
        "npm" => Source::Npm { package: p.identifier.clone(), version: p.version.clone().unwrap_or_default(), registry: None },
        "pypi" => Source::Pypi { package: p.identifier.clone(), version: p.version.clone().unwrap_or_default() },
        "oci" => Source::Oci { image: oci_reference(p) },
        other => Source::Other { what: format!("{} {}", clean(other, 20), clean(&p.identifier, 120)) },
    }
}

fn oci_reference(p: &Package) -> String {
    match &p.version {
        Some(v) if !p.identifier.contains(':') && !p.identifier.contains('@') && !v.is_empty() => format!("{}:{v}", p.identifier),
        _ => p.identifier.clone(),
    }
}

/// An npm package name: an optional `@scope/`, then the characters npm allows.
fn npm_name_ok(name: &str) -> bool {
    let (scope, pkg) = match name.strip_prefix('@') {
        Some(rest) => match rest.split_once('/') {
            Some(parts) => parts,
            None => return false,
        },
        None => ("", name),
    };
    let part = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-._~".contains(c)) && !s.starts_with(['.', '_']);
    name.len() <= 214 && (scope.is_empty() || part(scope)) && part(pkg)
}

/// A PyPI project name.
fn pypi_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// A package version: what npm and PyPI versions use, nothing `npx` or `uvx` would read as more.
fn version_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 80 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c)) && v.starts_with(|c: char| c.is_ascii_alphanumeric())
}

fn host_of(url: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).ok()?;
    url.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase())
}

fn push_host(hosts: &mut Vec<String>, host: Option<String>) {
    if let Some(host) = host.filter(|h| !h.is_empty() && !h.contains(['{', '}']))
        && !hosts.contains(&host)
    {
        hosts.push(host);
    }
}

fn package_way(server: &CatalogServer, p: &Package) -> Result<Way, String> {
    if p.transport != "stdio" {
        return Err(format!(
            "This package serves MCP over {} on a port of its own, which Quayside doesn't run yet. Choose a way that uses standard input and output, or its remote.",
            clean(&p.transport, 40)
        ));
    }
    let mut hosts = Vec::new();
    let source = match p.registry_type.as_str() {
        "npm" => {
            let version = p.version.clone().unwrap_or_default();
            if !npm_name_ok(&p.identifier) || !version_ok(&version) {
                return Err(format!("{} {version} isn't an npm package and version Quayside can run.", clean(&p.identifier, 120)));
            }
            let registry = p.registry_base_url.clone().filter(|r| host_of(r).as_deref() != Some("registry.npmjs.org"));
            push_host(&mut hosts, Some(registry.as_deref().and_then(host_of).unwrap_or_else(|| "registry.npmjs.org".into())));
            Source::Npm { package: p.identifier.clone(), version, registry }
        }
        "pypi" => {
            let version = p.version.clone().unwrap_or_default();
            if !pypi_name_ok(&p.identifier) || !version_ok(&version) {
                return Err(format!("{} {version} isn't a PyPI package and version Quayside can run.", clean(&p.identifier, 120)));
            }
            hosts.extend(["pypi.org".to_string(), "files.pythonhosted.org".to_string()]);
            Source::Pypi { package: p.identifier.clone(), version }
        }
        "oci" => {
            let image = oci_reference(p);
            crate::mcp::tools::image_reference(&image).map_err(|_| format!("{} isn't an image reference Quayside can pull.", clean(&image, 120)))?;
            Source::Oci { image }
        }
        "nuget" => return Err("This is a NuGet package, which needs .NET's dnx; Quayside runs npm, PyPI and image packages so far.".into()),
        "mcpb" => return Err("This is an MCP bundle (.mcpb), which Quayside doesn't unpack yet. Choose another way to run it.".into()),
        other => return Err(format!("Quayside doesn't run {} packages.", clean(other, 40))),
    };
    for remote in &server.remotes {
        push_host(&mut hosts, host_of(&remote.url));
    }
    for host in known_hosts(&server.name) {
        push_host(&mut hosts, Some((*host).to_string()));
    }
    let mut settings = Vec::new();
    let mut ignored = Vec::new();
    for e in &p.env {
        env_setting(&mut settings, &e.name, e)?;
    }
    for (i, a) in p.runtime_args.iter().enumerate() {
        runtime_arg(&mut settings, &mut ignored, &source, i, a)?;
    }
    for (i, a) in p.package_args.iter().enumerate() {
        package_arg(&mut settings, i, a)?;
    }
    if settings.len() > MAX_SETTINGS {
        return Err(format!("This server takes {} settings; Quayside takes up to {MAX_SETTINGS}.", settings.len()));
    }
    Ok(Way { index: 0, source, settings, hosts, ignored, unsupported: None })
}

fn env_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Names a gateway server can't set, because Quayside sets them for its sandbox.
fn reserved_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "ALL_PROXY", "NODE_USE_ENV_PROXY", crate::sandbox::KEY_ENV].contains(&upper.as_str())
}

/// The variables a template names, in order: `Bearer {api_key}` names `api_key`.
pub fn template_vars(template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else { break };
        let name = &after[..close];
        if !name.is_empty() && name.len() <= 80 && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
        rest = &after[close + 1..];
    }
    out
}

/// A setting for each variable a template names. A variable is secret when it says so, or when the
/// whole value is.
fn var_settings(settings: &mut Vec<Setting>, of: &str, template: &str, input: &Input) {
    // `token`, alone, doesn't say what it's for: `token for GITHUB_PERSONAL_ACCESS_TOKEN` does.
    let owner = of.split_once(':').map_or(of, |(_, name)| name);
    for var in template_vars(template) {
        let v = input.variables.get(&var).cloned().unwrap_or_default();
        settings.push(Setting {
            key: format!("var:{of}:{var}"),
            label: format!("{var} for {owner}"),
            description: if v.description.is_empty() { input.description.clone() } else { v.description.clone() },
            required: v.required || input.required,
            secret: v.secret || input.secret,
            folder: v.format.as_deref() == Some("filepath"),
            fixed: false,
            default: v.default.clone(),
            choices: v.choices.clone(),
            target: Target::Var { of: of.to_string(), name: var },
        });
    }
}

fn env_setting(settings: &mut Vec<Setting>, name: &str, e: &Input) -> Result<(), String> {
    if !env_name_ok(name) {
        return Err(format!("This server asks for an environment variable named {}, which Quayside can't set.", clean(name, 60)));
    }
    if reserved_env(name) {
        return Err(format!("This server wants to set {name}, which Quayside sets for its sandbox."));
    }
    let key = format!("env:{name}");
    if settings.iter().any(|s| s.key == key) {
        return Ok(());
    }
    let base = Setting {
        key: key.clone(),
        label: name.to_string(),
        description: e.description.clone(),
        required: e.required,
        secret: e.secret,
        folder: false,
        fixed: false,
        default: None,
        choices: Vec::new(),
        target: Target::Env { name: name.to_string(), template: None },
    };
    match e.value.as_deref() {
        Some(template) if !template_vars(template).is_empty() => {
            let secret = e.secret || template_vars(template).iter().any(|v| e.variables.get(v).is_some_and(|i| i.secret));
            settings.push(Setting { secret, target: Target::Env { name: name.to_string(), template: Some(template.to_string()) }, ..base });
            var_settings(settings, &key, template, &Input { secret, ..e.clone() });
        }
        Some(fixed) => settings.push(Setting { fixed: true, required: false, default: Some(fixed.to_string()), ..base }),
        None => settings.push(Setting { folder: e.format.as_deref() == Some("filepath"), default: e.default.clone(), choices: e.choices.clone(), ..base }),
    }
    Ok(())
}

/// A runtime argument: for an image, `-e NAME=value` becomes an environment setting. Quayside passes
/// nothing else to the engine, and says so.
fn runtime_arg(settings: &mut Vec<Setting>, ignored: &mut Vec<String>, source: &Source, i: usize, a: &Argument) -> Result<(), String> {
    let flag = a.name.as_deref().unwrap_or_default();
    if matches!(source, Source::Oci { .. }) && matches!(flag, "-e" | "--env") {
        let value = a.input.value.clone().unwrap_or_default();
        let (name, rest) = value.split_once('=').unwrap_or((value.as_str(), ""));
        let env = Input { value: Some(rest.to_string()).filter(|r| !r.is_empty()), ..a.input.clone() };
        return env_setting(settings, name, &env);
    }
    let shown = [a.name.clone().unwrap_or_default(), a.input.value.clone().unwrap_or_default()].join(" ").trim().to_string();
    let shown = if shown.is_empty() { format!("Runtime argument {}", i + 1) } else { clean(&shown, 120) };
    ignored.push(match flag {
        "-p" | "--publish" => format!("{shown}: Quayside doesn't publish a server's ports. It talks to the server over its standard input and output."),
        "-v" | "--volume" | "--mount" => format!("{shown}: folders reach a server only when you share them here."),
        _ => format!("{shown}: Quayside starts the server's sandbox with its own settings and doesn't pass on runtime arguments."),
    });
    Ok(())
}

fn package_arg(settings: &mut Vec<Setting>, i: usize, a: &Argument) -> Result<(), String> {
    let flag = if a.kind == "named" { a.name.clone() } else { None };
    if let Some(f) = &flag
        && (!f.starts_with('-') || f.len() > 80 || f.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return Err(format!("This server takes an argument named {}, which Quayside can't pass.", clean(f, 60)));
    }
    let label = a.value_hint.clone().or_else(|| flag.clone()).unwrap_or_else(|| format!("Argument {}", i + 1));
    if a.input.secret || a.input.variables.values().any(|v| v.secret) {
        return Err(format!(
            "This server takes a secret ({label}) as an argument, where other programs on this computer could read it, so Quayside doesn't run it this way."
        ));
    }
    let key = format!("arg:{i}");
    let base = Setting {
        key: key.clone(),
        label,
        description: a.input.description.clone(),
        required: a.input.required,
        secret: false,
        folder: a.input.format.as_deref() == Some("filepath"),
        fixed: false,
        default: a.input.default.clone(),
        choices: a.input.choices.clone(),
        target: Target::Arg { flag: flag.clone(), repeated: a.repeated, template: None },
    };
    match a.input.value.as_deref() {
        Some(template) if !template_vars(template).is_empty() => {
            settings.push(Setting { folder: false, target: Target::Arg { flag, repeated: false, template: Some(template.to_string()) }, ..base });
            var_settings(settings, &key, template, &a.input);
        }
        Some(fixed) => settings.push(Setting { fixed: true, required: false, folder: false, default: Some(fixed.to_string()), ..base }),
        None => settings.push(base),
    }
    Ok(())
}

fn remote_way(r: &Remote) -> Result<(Source, Vec<Setting>), String> {
    if r.kind != "streamable-http" {
        return Err(format!(
            "This remote uses MCP's older {} transport, which Quayside doesn't speak. Choose its Streamable HTTP endpoint or a package.",
            clean(&r.kind, 40)
        ));
    }
    let url = reqwest::Url::parse(&r.url.replace(['{', '}'], "")).map_err(|_| format!("{} isn't a URL Quayside can reach.", clean(&r.url, 120)))?;
    if url.scheme() != "https" && !super::loopback_url(&url) {
        return Err("This remote isn't on HTTPS, so Quayside doesn't send it anything.".into());
    }
    let mut settings = Vec::new();
    for var in template_vars(&r.url) {
        let v = r.variables.get(&var).cloned().unwrap_or_default();
        if v.secret {
            return Err("This remote takes a secret in its URL, where proxies and logs could read it, so Quayside doesn't connect to it.".into());
        }
        settings.push(Setting {
            key: format!("url:{var}"),
            label: var.clone(),
            description: v.description.clone(),
            required: true,
            secret: false,
            folder: false,
            fixed: false,
            default: v.default.clone(),
            choices: v.choices.clone(),
            target: Target::Url { name: var },
        });
    }
    for h in &r.headers {
        let name = h.name.trim();
        if name.is_empty() || name.len() > 100 || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
            return Err(format!("This remote asks for a header named {}, which Quayside can't send.", clean(name, 60)));
        }
        let key = format!("header:{name}");
        let base = Setting {
            key: key.clone(),
            label: name.to_string(),
            description: h.description.clone(),
            required: h.required,
            secret: h.secret,
            folder: false,
            fixed: false,
            default: h.default.clone(),
            choices: h.choices.clone(),
            target: Target::Header { name: name.to_string(), template: None },
        };
        match h.value.as_deref() {
            Some(template) if !template_vars(template).is_empty() => {
                let secret = h.secret || template_vars(template).iter().any(|v| h.variables.get(v).is_some_and(|i| i.secret));
                settings.push(Setting {
                    secret,
                    default: None,
                    target: Target::Header { name: name.to_string(), template: Some(template.to_string()) },
                    ..base
                });
                var_settings(&mut settings, &key, template, &Input { secret, ..h.clone() });
            }
            Some(fixed) => settings.push(Setting { fixed: true, required: false, default: Some(fixed.to_string()), ..base }),
            None => settings.push(base),
        }
    }
    if settings.len() > MAX_SETTINGS {
        return Err(format!("This remote takes {} settings; Quayside takes up to {MAX_SETTINGS}.", settings.len()));
    }
    Ok((Source::Remote { url: r.url.clone() }, settings))
}

/// A value for one setting, checked: one line (a repeated argument takes one per line), bounded,
/// one of its choices when it has some, and a folder that exists for a folder.
pub fn checked_value(setting: &Setting, value: &str, is_dir: &dyn Fn(&str) -> bool) -> EngineResult<String> {
    if !setting.asked() {
        return Err(EngineError::InvalidInput(format!("{} comes from the server's entry and can't be changed.", setting.label)));
    }
    if value.len() > MAX_VALUE {
        return Err(EngineError::InvalidInput(format!("{} is longer than Quayside keeps.", setting.label)));
    }
    let repeated = matches!(setting.target, Target::Arg { repeated: true, .. });
    let lines: Vec<&str> = if repeated { value.lines().map(str::trim).filter(|l| !l.is_empty()).collect() } else { vec![value.trim()] };
    for line in &lines {
        if line.chars().any(char::is_control) {
            return Err(EngineError::InvalidInput(format!(
                "{} takes {}, without control characters.",
                setting.label,
                if repeated { "one value per line" } else { "one line" }
            )));
        }
        if setting.folder && !line.is_empty() {
            let path = std::path::Path::new(line);
            if !path.is_absolute() || path.components().any(|c| c == std::path::Component::ParentDir) {
                return Err(EngineError::InvalidInput(format!("{} is a full path to a folder on this computer.", setting.label)));
            }
            if !is_dir(line) {
                return Err(EngineError::InvalidInput(format!("There's no folder at {line}.")));
            }
        }
        if !setting.choices.is_empty() && !line.is_empty() && !setting.choices.iter().any(|c| c == line) {
            return Err(EngineError::InvalidInput(format!("{} is one of {}.", setting.label, setting.choices.join(", "))));
        }
    }
    Ok(lines.join("\n"))
}

/// The value a setting has: yours, then its default (or the entry's fixed value).
pub fn value_of<'a>(setting: &'a Setting, values: &'a BTreeMap<String, String>) -> Option<&'a str> {
    let yours = if setting.fixed { None } else { values.get(&setting.key).map(String::as_str).filter(|v| !v.is_empty()) };
    yours.or(setting.default.as_deref().filter(|d| !d.is_empty()))
}

/// Fills a template's variables from their settings, with `secret` for the secret ones.
pub fn fill(template: &str, of: &str, settings: &[Setting], values: &BTreeMap<String, String>, secret: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = template.to_string();
    for var in template_vars(template) {
        let key = format!("var:{of}:{var}");
        let value = match settings.iter().find(|s| s.key == key) {
            Some(s) if s.secret => secret(&s.key).unwrap_or_default(),
            Some(s) => value_of(s, values).map(str::to_string).unwrap_or_default(),
            None => String::new(),
        };
        out = out.replace(&format!("{{{var}}}"), &value);
    }
    out
}

/// A short, unique name for a server's toolset, from its registry name: `server-everything`
/// becomes `everything`, `github-mcp-server` becomes `github`. Never one of Quayside's own toolsets.
pub fn short_name(registry_name: &str, taken: &[String]) -> String {
    let last = registry_name.rsplit('/').next().unwrap_or(registry_name).to_ascii_lowercase();
    let mut name: String = last.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    for prefix in ["mcp-server-", "server-", "mcp-"] {
        if let Some(rest) = name.strip_prefix(prefix).filter(|r| !r.is_empty()) {
            name = rest.to_string();
        }
    }
    for suffix in ["-mcp-server", "-server-mcp", "-mcp", "-server"] {
        if let Some(rest) = name.strip_suffix(suffix).filter(|r| !r.is_empty()) {
            name = rest.to_string();
        }
    }
    let joined = name.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let mut name: String = joined.chars().take(24).collect::<String>().trim_matches('-').to_string();
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        name = format!("mcp-{name}").trim_matches('-').to_string();
    }
    if reserved_name(&name) {
        name = format!("{name}-mcp");
    }
    let mut unique = name.clone();
    let mut n = 2;
    while taken.iter().any(|t| t == &unique) {
        unique = format!("{name}-{n}");
        n += 1;
    }
    unique
}

fn reserved_name(name: &str) -> bool {
    crate::mcp::tools::toolset(name).is_some() || name == "gateway" || name == crate::mcp::tools::LOAD_TOOLSET
}

/// A toolset name you give a server: lowercase letters, digits and hyphens, starting with a letter.
pub fn name_ok(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.ends_with('-')
        && !reserved_name(name)
}

/// The command that starts a server in its sandbox: an entrypoint when Quayside replaces the
/// image's, and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub entrypoint: Option<String>,
    pub args: Vec<String>,
}

/// Where a shared folder appears in the sandbox: `/mcp/folders/<n>-<name>`.
pub fn folder_target(index: usize, host: &str) -> String {
    let base = host.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("folder");
    let safe: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).take(40).collect();
    let safe = safe.trim_matches(['-', '.']);
    format!("{FOLDERS}/{}-{}", index + 1, if safe.is_empty() { "folder" } else { safe })
}

/// The folders a server's settings share, in order, each host path once, with where each appears.
pub fn folders(settings: &[Setting], values: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for s in settings.iter().filter(|s| s.folder) {
        for host in value_of(s, values).unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()) {
            if !out.iter().any(|(h, _)| h == host) {
                let target = folder_target(out.len(), host);
                out.push((host.to_string(), target));
            }
        }
    }
    out
}

/// A setting's value as the sandbox sees it: shared folders by where they appear inside it.
fn inside(setting: &Setting, value: &str, shared: &[(String, String)]) -> String {
    if !setting.folder {
        return value.to_string();
    }
    value
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter_map(|l| shared.iter().find(|(h, _)| h == l).map(|(_, t)| t.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The package's command line, for a server that runs on this computer.
pub fn command(source: &Source, settings: &[Setting], values: &BTreeMap<String, String>) -> Option<Command> {
    let shared = folders(settings, values);
    let mut args: Vec<String> = Vec::new();
    for s in settings {
        let Target::Arg { flag, repeated, template } = &s.target else { continue };
        let raw = match template {
            Some(t) => fill(t, &s.key, settings, values, &|_| None),
            None => value_of(s, values).map(str::to_string).unwrap_or_default(),
        };
        let value = inside(s, &raw, &shared);
        let items: Vec<String> = if *repeated {
            value.lines().map(str::to_string).filter(|l| !l.is_empty()).collect()
        } else {
            Some(value).filter(|v| !v.is_empty()).into_iter().collect()
        };
        for item in items {
            if let Some(flag) = flag {
                args.push(flag.clone());
            }
            args.push(item);
        }
    }
    match source {
        Source::Npm { package, version, registry } => {
            let mut full = vec!["-y".to_string()];
            if let Some(registry) = registry {
                full.extend(["--registry".to_string(), registry.clone()]);
            }
            full.push(format!("{package}@{version}"));
            full.extend(args);
            Some(Command { entrypoint: Some("npx".into()), args: full })
        }
        Source::Pypi { package, version } => {
            let mut full = vec![format!("{package}=={version}")];
            full.extend(args);
            Some(Command { entrypoint: Some("uvx".into()), args: full })
        }
        Source::Oci { .. } => Some(Command { entrypoint: None, args }),
        Source::Remote { .. } | Source::Other { .. } => None,
    }
}

/// Ordinary environment variables a local server gets, `(name, value)`. Secret ones go by name
/// alone (`secret_env`): their values are read from the credential store when its container is made.
pub fn environment(settings: &[Setting], values: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let shared = folders(settings, values);
    let mut out = Vec::new();
    for s in settings.iter().filter(|s| !s.secret) {
        let Target::Env { name, template } = &s.target else { continue };
        let value = match template {
            Some(t) => fill(t, &s.key, settings, values, &|_| None),
            None => value_of(s, values).map(|v| inside(s, v, &shared)).unwrap_or_default(),
        };
        if !value.is_empty() {
            out.push((name.clone(), value));
        }
    }
    out
}

/// The secret environment variables a local server gets, by name.
pub fn secret_env(settings: &[Setting]) -> Vec<String> {
    settings
        .iter()
        .filter(|s| s.secret)
        .filter_map(|s| match &s.target {
            Target::Env { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// The URL a remote server is reached at, with its parts filled in. A part can't change the host.
pub fn remote_url(url: &str, settings: &[Setting], values: &BTreeMap<String, String>) -> EngineResult<reqwest::Url> {
    let mut out = url.to_string();
    for var in template_vars(url) {
        let value = settings.iter().find(|s| s.key == format!("url:{var}")).and_then(|s| value_of(s, values)).unwrap_or_default();
        if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
            return Err(EngineError::InvalidInput(format!("Give {var}, with letters, digits, - or _ only.")));
        }
        out = out.replace(&format!("{{{var}}}"), value);
    }
    let parsed = reqwest::Url::parse(&out).map_err(|_| EngineError::InvalidInput(format!("{} isn't a URL.", clean(&out, 200))))?;
    if parsed.scheme() != "https" && !super::loopback_url(&parsed) {
        return Err(EngineError::InvalidInput("Quayside reaches remote servers over HTTPS only.".into()));
    }
    Ok(parsed)
}

/// The settings you give that a server still needs before it can start, by label.
pub fn missing(settings: &[Setting], values: &BTreeMap<String, String>, secret_saved: &dyn Fn(&str) -> bool) -> Vec<String> {
    settings
        .iter()
        .filter(|s| s.asked() && s.required)
        .filter(|s| if s.secret { !secret_saved(&s.key) } else { value_of(s, values).is_none() })
        .map(|s| s.label.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::catalog::{parse_page, tests::fixture};

    fn server(file: &str, name: &str) -> CatalogServer {
        parse_page(&fixture(file)).unwrap().servers.into_iter().find(|s| s.name == name).unwrap()
    }

    #[test]
    fn an_npm_server_runs_with_npx_and_reaches_its_registry() {
        let everything = server("reference.json", "io.github.modelcontextprotocol/server-everything");
        let way = &ways(&everything)[0];
        assert_eq!(way.unsupported, None);
        assert_eq!(way.source, Source::Npm { package: "@modelcontextprotocol/server-everything".into(), version: "2.5.1".into(), registry: None });
        assert_eq!(way.hosts, ["registry.npmjs.org"]);
        let cmd = command(&way.source, &way.settings, &BTreeMap::new()).unwrap();
        assert_eq!(cmd.entrypoint.as_deref(), Some("npx"));
        assert_eq!(cmd.args, ["-y", "@modelcontextprotocol/server-everything@2.5.1"]);
        assert_eq!(way.source.image().as_deref(), Some(NODE_IMAGE));
    }

    #[test]
    fn a_pypi_server_runs_with_uvx() {
        let fetch = server("reference.json", "io.github.modelcontextprotocol/server-fetch");
        let way = &ways(&fetch)[0];
        assert_eq!(way.hosts, ["pypi.org", "files.pythonhosted.org"]);
        let cmd = command(&way.source, &way.settings, &BTreeMap::new()).unwrap();
        assert_eq!((cmd.entrypoint.as_deref(), cmd.args.as_slice()), (Some("uvx"), ["mcp-server-fetch==2026.12.25".to_string()].as_slice()));
    }

    #[test]
    fn folders_are_shared_where_the_server_looks_for_them() {
        let filesystem = server("reference.json", "io.github.modelcontextprotocol/server-filesystem");
        let way = &ways(&filesystem)[0];
        let folder = &way.settings[0];
        assert!(folder.folder && folder.required && matches!(folder.target, Target::Arg { repeated: true, .. }));
        let values = BTreeMap::from([(folder.key.clone(), "C:\\Users\\dev\\notes\nC:\\Users\\dev\\My Docs".to_string())]);
        assert_eq!(
            folders(&way.settings, &values),
            [
                ("C:\\Users\\dev\\notes".to_string(), "/mcp/folders/1-notes".to_string()),
                ("C:\\Users\\dev\\My Docs".to_string(), "/mcp/folders/2-My-Docs".to_string())
            ]
        );
        let cmd = command(&way.source, &way.settings, &values).unwrap();
        assert_eq!(cmd.args[2..], ["/mcp/folders/1-notes", "/mcp/folders/2-My-Docs"]);
        assert_eq!(missing(&way.settings, &BTreeMap::new(), &|_| false), std::slice::from_ref(&folder.label));
        assert!(missing(&way.settings, &values, &|_| false).is_empty());
        let is_dir = |p: &str| p.ends_with("notes");
        // A full path where the test runs: a drive on Windows, the root elsewhere.
        let (notes, nowhere) = if cfg!(windows) { ("C:\\Users\\dev\\notes", "C:\\nowhere") } else { ("/home/dev/notes", "/nowhere") };
        assert_eq!(checked_value(folder, &format!(" {notes} \n\n"), &is_dir).unwrap(), notes);
        assert!(checked_value(folder, "notes", &is_dir).is_err(), "a full path");
        assert!(checked_value(folder, nowhere, &is_dir).unwrap_err().to_string().contains("no folder"));
    }

    #[test]
    fn an_image_keeps_its_entrypoint_and_takes_env_from_its_runtime_arguments() {
        let github = server("github.json", "io.github.github/github-mcp-server");
        let all = ways(&github);
        let oci = &all[0];
        assert_eq!(oci.source, Source::Oci { image: "ghcr.io/github/github-mcp-server:2.4.2".into() });
        let token = oci.settings.iter().find(|s| s.key == "env:GITHUB_PERSONAL_ACCESS_TOKEN").unwrap();
        assert!(token.secret && !token.asked(), "a template with a secret variable is a secret, filled from its variable");
        let var = oci.settings.iter().find(|s| s.key == "var:env:GITHUB_PERSONAL_ACCESS_TOKEN:token").unwrap();
        assert!(var.secret && var.asked());
        let port = oci.settings.iter().find(|s| s.key == "env:GITHUB_OAUTH_CALLBACK_PORT").unwrap();
        assert!(port.fixed && !port.asked() && port.default.as_deref() == Some("8085"));
        assert!(oci.ignored.iter().any(|i| i.starts_with("-p 127.0.0.1:8085:8085") && i.contains("ports")), "{:?}", oci.ignored);
        assert!(oci.hosts.contains(&"api.github.com".to_string()) && oci.hosts.contains(&"api.githubcopilot.com".to_string()), "{:?}", oci.hosts);
        assert_eq!(command(&oci.source, &oci.settings, &BTreeMap::new()).unwrap(), Command { entrypoint: None, args: vec![] });
        assert_eq!(environment(&oci.settings, &BTreeMap::new()), [("GITHUB_OAUTH_CALLBACK_PORT".to_string(), "8085".to_string())]);
        assert_eq!(secret_env(&oci.settings), ["GITHUB_PERSONAL_ACCESS_TOKEN"], "secrets go by name only");
        assert!(missing(&oci.settings, &BTreeMap::new(), &|_| false).is_empty(), "the token is optional: it can sign in instead");
        let remote = &all[1];
        assert_eq!(remote.source, Source::Remote { url: "https://api.githubcopilot.com/mcp/".into() });
        assert!(remote.settings.iter().any(|s| s.key == "header:Authorization" && s.secret && s.asked()));
    }

    #[test]
    fn templated_headers_and_urls_ask_for_their_variables() {
        let brave = server("brave.json", "ai.smithery/brave");
        let remote = &ways(&brave)[0];
        let keys: Vec<&str> = remote.settings.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["header:Authorization", "var:header:Authorization:smithery_api_key"]);
        let secret = |key: &str| (key == "var:header:Authorization:smithery_api_key").then(|| "abc".to_string());
        assert_eq!(fill("Bearer {smithery_api_key}", "header:Authorization", &remote.settings, &BTreeMap::new(), &secret), "Bearer abc");
        assert_eq!(missing(&remote.settings, &BTreeMap::new(), &|_| false), ["smithery_api_key for Authorization"]);
        let cloud = server("playwright-page.json", "com.microsoft/playwright-cloud-browsers");
        let way = &ways(&cloud)[0];
        assert!(way.settings.iter().any(|s| s.key == "url:region"), "{:?}", way.settings);
        let values = BTreeMap::from([("url:region".to_string(), "eastus".to_string()), ("url:workspaceId".to_string(), "w1".to_string())]);
        let url = remote_url(&cloud.remotes[0].url, &way.settings, &values).unwrap();
        assert_eq!(url.as_str(), "https://eastus.mcp.playwright.microsoft.com/playwrightworkspaces/w1/mcp");
        let bad = BTreeMap::from([("url:region".to_string(), "evil.com/x?".to_string()), ("url:workspaceId".to_string(), "w1".to_string())]);
        assert!(remote_url(&cloud.remotes[0].url, &way.settings, &bad).is_err(), "a part can't change the host");
    }

    #[test]
    fn what_quayside_cant_run_says_why() {
        let way = |p: Package| ways(&CatalogServer { packages: vec![p], ..Default::default() }).remove(0);
        let npm = |version: &str, transport: &str| Package {
            registry_type: "npm".into(),
            identifier: "x".into(),
            version: Some(version.into()),
            transport: transport.into(),
            ..Default::default()
        };
        let nuget = way(Package { registry_type: "nuget".into(), identifier: "X".into(), transport: "stdio".into(), ..Default::default() });
        assert!(nuget.unsupported.as_deref().unwrap().contains("NuGet"));
        assert_eq!(nuget.source, Source::Other { what: "nuget X".into() });
        assert!(way(npm("1.0.0", "streamable-http")).unsupported.as_deref().unwrap().contains("port of its own"));
        assert!(way(npm("1.0.0 && rm -rf /", "stdio")).unsupported.is_some(), "a version is a version");
        let proxy = Package { env: vec![Input { name: "HTTPS_PROXY".into(), ..Default::default() }], ..npm("1.0.0", "stdio") };
        assert!(way(proxy).unsupported.as_deref().unwrap().contains("HTTPS_PROXY"));
        let secret_arg = Package {
            package_args: vec![Argument {
                kind: "named".into(),
                name: Some("--token".into()),
                input: Input { secret: true, ..Default::default() },
                ..Default::default()
            }],
            ..npm("1.0.0", "stdio")
        };
        assert!(way(secret_arg).unsupported.as_deref().unwrap().contains("as an argument"));
        let remote = |kind: &str, url: &str| {
            ways(&CatalogServer { remotes: vec![Remote { kind: kind.into(), url: url.into(), ..Default::default() }], ..Default::default() }).remove(0)
        };
        assert!(remote("sse", "https://example.com/sse").unsupported.as_deref().unwrap().contains("older sse transport"));
        assert!(remote("streamable-http", "http://example.com/mcp").unsupported.as_deref().unwrap().contains("HTTPS"));
        assert_eq!(remote("streamable-http", "http://127.0.0.1:8123/mcp").unsupported, None, "a server on this computer may use plain HTTP");
    }

    #[test]
    fn fixed_and_templated_arguments() {
        let p = Package {
            registry_type: "npm".into(),
            identifier: "dissentry".into(),
            version: Some("0.10.7".into()),
            transport: "stdio".into(),
            package_args: vec![
                Argument { kind: "positional".into(), input: Input { value: Some("mcp".into()), required: true, ..Default::default() }, ..Default::default() },
                Argument {
                    kind: "named".into(),
                    name: Some("--region".into()),
                    input: Input { value: Some("{region}".into()), ..Default::default() },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let way = ways(&CatalogServer { packages: vec![p], ..Default::default() }).remove(0);
        let values = BTreeMap::from([("var:arg:1:region".to_string(), "eu".to_string())]);
        assert_eq!(command(&way.source, &way.settings, &values).unwrap().args, ["-y", "dissentry@0.10.7", "mcp", "--region", "eu"]);
        assert!(checked_value(&way.settings[0], "other", &|_| true).is_err(), "a fixed value stays the entry's");
    }

    #[test]
    fn toolset_names_are_short_unique_and_never_quaysides() {
        assert_eq!(short_name("io.github.modelcontextprotocol/server-everything", &[]), "everything");
        assert_eq!(short_name("io.github.github/github-mcp-server", &[]), "github");
        assert_eq!(short_name("io.github.microsoft/playwright-mcp", &[]), "playwright");
        assert_eq!(short_name("io.github.brave/brave-search-mcp-server", &[]), "brave-search");
        assert_eq!(short_name("io.github.x/images", &[]), "images-mcp", "images is Quayside's own toolset");
        assert_eq!(short_name("io.github.x/github", &["github".into()]), "github-2");
        assert_eq!(short_name("io.github.x/123", &[]), "mcp-123");
        assert!(name_ok("brave-search") && !name_ok("Brave") && !name_ok("apps") && !name_ok("a.b") && !name_ok("x-") && !name_ok("gateway"));
    }
}
