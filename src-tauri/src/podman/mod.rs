//! Podman's own features (docs/specs/w2-podman-extras.md): pods, Kubernetes YAML, Quadlet units,
//! secrets, and checkpoint and restore with CRIU. No other engine has them, so each says why
//! through `capabilities`, and the window, agents and the command line read that one answer.
//!
//! - `pods`: list, inspect, start, stop, restart, pause and remove; and a new pod made from
//!   containers, which Podman can't move into a pod: each is copied in under its own name, and the
//!   original is kept, stopped and renamed, until you remove it.
//! - `kube`: a plan of what a Kubernetes YAML file creates, read before anything runs, then
//!   `podman kube play`; and `podman kube generate` for a container or pod.
//! - `quadlet`: `.container` units that systemd runs, rootless in `~/.config/containers/systemd`
//!   or rootful in `/etc/containers/systemd` (Quayside's machines are rootful), on Linux and inside
//!   a Podman machine with systemd.
//! - `secrets`: list, create and remove. A secret's value goes to `podman secret create` on stdin
//!   once and is never logged, stored, traced or shown again.
//! - `checkpoint`: checkpoint and restore with CRIU, which needs rootful Podman on Linux.

pub mod checkpoint;
pub mod commands;
pub mod kube;
pub mod pods;
pub mod quadlet;
pub mod secrets;

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;

use serde_json::Value;

use crate::engine::{
    error::{EngineError, EngineResult},
    model::*,
};

pub const PODS: &str = "pods";
pub const KUBE_PLAY: &str = "kube.play";
pub const KUBE_GENERATE: &str = "kube.generate";
pub const QUADLET: &str = "quadlet";
pub const SECRETS: &str = "secrets";
pub const CHECKPOINT: &str = "containers.checkpoint";

/// Podman runs containers itself on Linux; elsewhere it runs them in a machine (a VM).
pub const NATIVE: bool = cfg!(target_os = "linux");

pub const CHECKPOINT_ROOTLESS: &str = "Rootless Podman can't checkpoint containers: CRIU needs root. Run Podman as root to checkpoint and restore containers.";
pub const CHECKPOINT_NO_CRIU: &str = "Checkpoint and restore need CRIU, which isn't installed. Install the criu package, then check again.";
const CHECKPOINT_MACHINE: &str =
    "Checkpoint and restore need rootful Podman on Linux with CRIU. A Podman machine doesn't include CRIU, so Quayside can't checkpoint containers here.";

fn unsupported(reason: String) -> Support {
    Support::Unsupported { reason }
}

pub fn pods_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman => Support::Available,
        other => unsupported(format!("{} has no pods. Group containers in a Compose app, or switch to Podman for pods.", other.display_name())),
    }
}

pub fn kube_play_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman => Support::Available,
        other => unsupported(format!("{} can't run Kubernetes YAML. Switch to Podman, which can.", other.display_name())),
    }
}

pub fn kube_generate_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman => Support::Available,
        other => unsupported(format!("{} can't write Kubernetes YAML for a container. Switch to Podman, which can.", other.display_name())),
    }
}

/// Quadlet needs systemd as well, which only a check of the computer or the machine can tell
/// (`quadlet::status`); this is the engine's half of the answer.
pub fn quadlet_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman => Support::Available,
        other => unsupported(format!("Quadlet runs Podman containers as systemd services, and {} isn't Podman.", other.display_name())),
    }
}

pub fn secrets_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman => Support::Available,
        EngineKind::Docker => {
            unsupported("Docker Engine keeps secrets for Swarm services only, not for the containers you run. Podman keeps them for any container.".into())
        }
        other => unsupported(format!("{} has no secrets. Podman keeps them for any container.", other.display_name())),
    }
}

pub fn checkpoint_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Podman if NATIVE => Support::Available,
        EngineKind::Podman => unsupported(CHECKPOINT_MACHINE.into()),
        other => unsupported(format!("Checkpoint and restore need rootful Podman on Linux with CRIU, and {} isn't Podman.", other.display_name())),
    }
}

/// This feature's entries in `engine::capabilities`.
pub fn capabilities(kind: EngineKind) -> Vec<Capability> {
    vec![
        Capability { feature: PODS, support: pods_support(kind) },
        Capability { feature: KUBE_PLAY, support: kube_play_support(kind) },
        Capability { feature: KUBE_GENERATE, support: kube_generate_support(kind) },
        Capability { feature: QUADLET, support: quadlet_support(kind) },
        Capability { feature: SECRETS, support: secrets_support(kind) },
        Capability { feature: CHECKPOINT, support: checkpoint_support(kind) },
    ]
}

/// What `podman info` says this Podman can't do: CRIU needs root, and has to be installed.
pub fn notes(info: &Value) -> Vec<Capability> {
    notes_with(info, criu_installed)
}

pub(crate) fn notes_with(info: &Value, criu: impl Fn() -> bool) -> Vec<Capability> {
    if !NATIVE {
        return Vec::new();
    }
    match info.pointer("/host/security/rootless").and_then(Value::as_bool) {
        Some(true) => vec![Capability { feature: CHECKPOINT, support: unsupported(CHECKPOINT_ROOTLESS.into()) }],
        Some(false) if !criu() => vec![Capability { feature: CHECKPOINT, support: unsupported(CHECKPOINT_NO_CRIU.into()) }],
        _ => Vec::new(),
    }
}

fn criu_installed() -> bool {
    crate::engine::cli::find_executable("criu", &["/usr/sbin/criu", "/usr/local/sbin/criu", "/sbin/criu"]).is_some()
}

/// Refuses an action the engine can't do, with its reason.
pub(crate) fn require(support: Support) -> EngineResult<()> {
    match support {
        Support::Available => Ok(()),
        Support::Unsupported { reason } => Err(EngineError::Unsupported(reason)),
    }
}

/// A pod, secret or unit name as Podman takes it: a letter or number first, then letters, numbers,
/// `_`, `.` and `-`.
pub fn object_name(value: &str, what: &str) -> EngineResult<String> {
    let name = value.trim();
    if name.is_empty() {
        return Err(EngineError::InvalidInput(format!("Enter a name for the {what}.")));
    }
    let first = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    if !first || !name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        return Err(EngineError::InvalidInput(format!("Start the {what}'s name with a letter or number, then use letters, numbers, _ . and - only.")));
    }
    if name.len() > 128 {
        return Err(EngineError::InvalidInput(format!("Keep the {what}'s name to 128 characters or fewer.")));
    }
    Ok(name.to_string())
}

/// A text field of a JSON object, trimmed, when it has one.
pub(crate) fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The first object of an `inspect` that may be an array of one (Podman 5 always gives an array).
pub(crate) fn first(value: Value) -> Value {
    match value {
        Value::Array(mut items) if !items.is_empty() => items.remove(0),
        other => other,
    }
}
