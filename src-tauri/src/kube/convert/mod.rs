//! Compose to Kubernetes (website/content/docs/compose-to-kubernetes.md): an app's compose file
//! made into Kubernetes objects, with each place where Compose and Kubernetes mean different
//! things spelled out in a parity report, each with a lamp, a sentence and, where there's more than
//! one sensible answer, a choice.
//!
//! - `build` turns a Compose project into objects: Deployments (StatefulSets for services that keep
//!   a volume of their own, Jobs for one-shot tasks), Services, PersistentVolumeClaims, ConfigMaps
//!   (configs, env files and copied bind mounts), Secrets, init containers (services something
//!   waits on to finish, and waits for dependencies), sidecars (`network_mode: service:`), probes
//!   from health checks, resources from limits, replicas, and NetworkPolicies for Compose networks.
//! - `folder` lays the objects out as a Kustomize folder, with a README of what changes.
//! - `plan` checks them against a cluster with a server-side dry run and shows the diff, object by
//!   object, before `deploy` applies exactly what was shown. Nothing reaches a cluster without a
//!   plan, from the window, the command line or an agent.
//! - `commands` reads the compose file and what it names (through `mounts::may_touch`, never from a
//!   network share), asks the engine what ports images expose, and serves the window.
//!
//! The conversion itself reads nothing and runs nothing, so the golden tests and the demo use it as
//! it is.

mod build;
pub mod commands;
pub mod folder;
#[cfg(test)]
mod live;
mod names;
pub mod plan;
mod probe;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{appmodel::Role, engine::compose::Project};

pub use names::{and, label};

/// What the window, the command line or an agent chose for one conversion.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Choices {
    /// The namespace the objects go in; the app's name when unset.
    pub namespace: Option<String>,
    /// The parity report's choices: an item's id to the id of the option picked.
    pub picks: BTreeMap<String, String>,
    /// Where built images go when they're pushed, like `ghcr.io/you`.
    pub registry: Option<String>,
}

/// The cluster the objects are for, when there is one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub context: Option<String>,
    /// Quayside's own cluster, which takes images straight from the engine.
    pub own: bool,
}

/// What the conversion knows beyond the parsed project.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// Ports images say they listen on (`EXPOSE`), by image reference, for services that declare none.
    pub exposed: BTreeMap<String, Vec<(u16, String)>>,
    /// Each service as the compose file writes it, for showing beside its objects.
    pub written: BTreeMap<String, String>,
    /// The profiles each service names, skipped ones included.
    pub profiles: BTreeMap<String, Vec<String>>,
    /// Profiles turned on for this conversion only, by the report's choices.
    pub included: Vec<String>,
}

/// What a file the compose file names turned out to be.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    File(Vec<u8>),
    /// A folder's files, by name, when it has no folders of its own.
    Folder(Vec<(String, Vec<u8>)>),
    Missing,
    /// Too big, nested, on a network share or otherwise not something to copy, with why.
    Refused(String),
}

/// Reads what the compose file names: configs, secrets, env files and bind mounts.
pub trait Files: Sync {
    fn read(&self, path: &str) -> Read;
}

/// How a parity item reads: its lamp's tone and word.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    /// Something to look at before deploying: it may not work, or not as it does in Compose.
    Check,
    /// The meaning changes in a known way.
    Changed,
    /// Kubernetes has no equivalent, so it's left out.
    LeftOut,
    /// It carries over as it is.
    Kept,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Check => "Check",
            Verdict::Changed => "Changes",
            Verdict::LeftOut => "Left out",
            Verdict::Kept => "Kept",
        }
    }
}

/// One answer to a parity item.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Opt {
    pub id: String,
    pub label: String,
    /// What picking it does, when the label doesn't say.
    pub hint: Option<String>,
    /// Why it can't be picked here, when it can't.
    pub unavailable: Option<String>,
}

/// One place where Compose and Kubernetes mean different things.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// Stable across runs: `start-order`, `bind:web:/etc/nginx/conf.d/default.conf`.
    pub id: String,
    /// The Compose feature, as the docs name it: Start order, Bind mounts…
    pub feature: &'static str,
    pub verdict: Verdict,
    pub title: String,
    /// What changes and why, in plain sentences.
    pub detail: String,
    pub services: Vec<String>,
    /// Empty when there's nothing to choose.
    pub options: Vec<Opt>,
    pub chosen: Option<String>,
}

/// An object, as it's applied and as it's shown.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Object {
    pub kind: String,
    pub api_version: String,
    pub name: String,
    /// The file in the Kustomize folder it's written to.
    pub file: String,
    /// The Compose services it comes from.
    pub services: Vec<String>,
    /// As YAML, with a Secret's values shown as their size.
    pub yaml: String,
    /// The object itself, Secret values and all. Never sent to the window.
    #[serde(skip)]
    pub value: oneyaml::Value,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRef {
    pub kind: String,
    pub name: String,
}

/// A Compose service and what it became.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServiceView {
    pub name: String,
    /// Its name in the cluster, when that differs.
    pub k8s_name: String,
    pub role: Role,
    /// The workloads it runs in: its own, or the ones an init container or sidecar joins.
    pub runs_in: Vec<String>,
    pub image: String,
    pub build: bool,
    /// The service as the compose file writes it.
    pub written: Option<String>,
    pub objects: Vec<ObjectRef>,
    /// Why it isn't in the manifests, when it isn't.
    pub left_out: Option<String>,
    /// The parity items about it.
    pub items: Vec<String>,
}

/// An image the cluster needs from this PC, and how it gets there.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageNeed {
    pub service: String,
    /// The engine's name for it.
    pub local: String,
    /// The name the manifests use.
    pub image: String,
    pub how: ImageHow,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ImageHow {
    /// Copied into Quayside's cluster from the engine.
    Import,
    /// Tagged and pushed to a registry the cluster pulls from.
    Push,
    /// Left to the cluster to pull as it's named.
    AsIs,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub objects: usize,
    pub check: usize,
    pub changed: usize,
    pub left_out: usize,
    pub kept: usize,
}

/// A file of the Kustomize folder.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    /// Relative to the folder, with `/`.
    pub path: String,
    pub objects: Vec<ObjectRef>,
    /// It holds Secret values, so `.gitignore` keeps it out of git.
    pub secret: bool,
    /// What's written. Never sent to the window: Secrets are in it.
    #[serde(skip)]
    pub text: String,
}

/// An app as Kubernetes objects, with what changes on the way.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Conversion {
    pub app: String,
    pub namespace: String,
    /// The compose file it came from.
    pub file: String,
    pub context: Option<String>,
    pub services: Vec<ServiceView>,
    /// Things to check first, then what changes, what's left out and what carries over.
    pub report: Vec<Item>,
    /// In the order they're applied.
    pub objects: Vec<Object>,
    pub files: Vec<FileView>,
    pub images: Vec<ImageNeed>,
    pub summary: Summary,
}

/// The namespace the objects go in: the one chosen, or the app's name as a label.
pub fn namespace_for(project: &Project, choices: &Choices) -> Result<String, String> {
    match choices.namespace.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(ns) => check_namespace(ns).map(|_| ns.to_string()),
        None => Ok(label(&project.name)),
    }
}

/// A namespace name: a DNS label of lowercase letters, digits and `-`.
pub fn check_namespace(ns: &str) -> Result<(), String> {
    let ok = !ns.is_empty()
        && ns.len() <= 63
        && ns.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && ns.starts_with(|c: char| c.is_ascii_alphanumeric())
        && ns.ends_with(|c: char| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(format!("{} isn't a namespace name: use up to 63 lowercase letters, digits and dashes, starting and ending with a letter or digit.", shown(ns)))
    }
}

/// Text from the outside, safe to put in a message.
pub(crate) fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// Converts a Compose project. It never fails on what the file asks for: what Kubernetes can't do
/// is in the report. Only a namespace that isn't a name is refused.
pub fn convert(project: &Project, files: &dyn Files, facts: &Facts, target: &Target, choices: &Choices) -> Result<Conversion, String> {
    let namespace = namespace_for(project, choices)?;
    Ok(build::Converter::new(project, files, facts, target, choices, namespace).run())
}
