//! Saved trust policies for MCP agents: per engine, Kubernetes context or sandbox, whether changes
//! ask first (the default), run without asking, or are refused. Deleting always asks, and so do
//! calls that reach this computer past their container and reads that ask (a registry no local
//! image comes from): a policy never waives those. Quayside's own assistant doesn't use policies;
//! it asks as always.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{confirm, tools::Effect};
use crate::engine::model::EngineKind;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    #[default]
    Ask,
    /// Changes run without a dialog; deleting still asks.
    AllowChanges,
    /// Changes and deletions are refused without asking.
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Ask,
    Allow,
    Refuse,
}

/// What a policy does to an action that would otherwise ask.
pub fn decide(level: Level, effect: Effect) -> Verdict {
    match (level, effect) {
        (_, Effect::Read) | (Level::Ask, _) | (Level::AllowChanges, Effect::Destroy) => Verdict::Ask,
        (Level::AllowChanges, Effect::Change) => Verdict::Allow,
        (Level::ReadOnly, _) => Verdict::Refuse,
    }
}

/// `decide` for one call. A call that reaches this computer past its container
/// (`confirm::Prompt::host`) asks under Allow changes, as deleting does; read only still refuses it.
pub fn decide_call(level: Level, effect: Effect, reaches_host: bool) -> Verdict {
    match decide(level, effect) {
        Verdict::Allow if reaches_host => Verdict::Ask,
        verdict => verdict,
    }
}

/// What you set for one of an MCP server's tools in the gateway (scope `mcp:<server>`): left out of
/// agents' lists and refused, asked about on every call, or run without asking. A tool you haven't
/// set asks first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolLevel {
    Off,
    #[default]
    Ask,
    Allow,
}

/// What a gateway tool's level does to a call. Another publisher's tool can't be trusted to say
/// what it does, so its own hints (read-only, destructive) never change this.
pub fn decide_tool(level: ToolLevel) -> Verdict {
    match level {
        ToolLevel::Off => Verdict::Refuse,
        ToolLevel::Ask => Verdict::Ask,
        ToolLevel::Allow => Verdict::Allow,
    }
}

/// What the agent reads when it calls a gateway tool that's off.
pub fn tool_refusal(tool: &str) -> String {
    format!(
        "The user turned {tool} off in Quayside, so it wasn't run and nothing was sent to its server. Don't try again or look for another way to do this; tell the user, who can turn it on in MCP servers on Quayside's AI page."
    )
}

/// What a policy is for, as the AI page names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Target {
    Engine { engine: EngineKind },
    Kube { context: String },
    /// One sandbox, by its id, whatever engine or VM runs it.
    Sandbox { id: String },
}

impl Target {
    pub fn scope(&self) -> Option<String> {
        match self {
            Target::Engine { engine } => Some(confirm::engine_scope(*engine)),
            Target::Kube { context } if !context.trim().is_empty() && context.len() <= 512 && !context.chars().any(char::is_control) => {
                Some(confirm::kube_scope(context))
            }
            Target::Kube { .. } => None,
            Target::Sandbox { id } if (1..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric()) => Some(confirm::sandbox_scope(id)),
            Target::Sandbox { .. } => None,
        }
    }

    fn from_scope(scope: &str) -> Option<Target> {
        if let Some(context) = scope.strip_prefix("k8s:") {
            return Some(Target::Kube { context: context.to_string() });
        }
        if let Some(id) = scope.strip_prefix("sandbox:") {
            return Some(Target::Sandbox { id: id.to_string() });
        }
        EngineKind::ALL.into_iter().find(|k| scope == confirm::engine_scope(*k)).map(|engine| Target::Engine { engine })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub target: Target,
    pub level: Level,
}

/// The saved levels, by grant scope (`engine:<kind>`, `k8s:<context>` or `sandbox:<id>`). Scopes left at Ask aren't stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Policies(BTreeMap<String, Level>);

impl Policies {
    pub fn level(&self, scope: &str) -> Level {
        self.0.get(scope).copied().unwrap_or_default()
    }

    /// The level the user saved for a scope, if they saved one.
    pub fn saved(&self, scope: &str) -> Option<Level> {
        self.0.get(scope).copied()
    }

    pub fn set(&mut self, scope: &str, level: Level) {
        if level == Level::Ask {
            self.0.remove(scope);
        } else {
            self.0.insert(scope.to_string(), level);
        }
    }

    /// `set`, except that Ask First is kept when an organization's default would otherwise apply.
    pub fn set_over(&mut self, scope: &str, level: Level, organization: Option<Level>) {
        if level == Level::Ask && organization.is_some_and(|o| o != Level::Ask) {
            self.0.insert(scope.to_string(), level);
        } else {
            self.set(scope, level);
        }
    }

    /// Every saved policy that isn't Ask first.
    pub fn entries(&self) -> Vec<Entry> {
        self.0.iter().filter_map(|(scope, level)| Target::from_scope(scope).map(|target| Entry { target, level: *level })).collect()
    }
}

/// What the agent reads when a read-only policy refuses its call.
pub fn refusal(target: &str) -> String {
    format!(
        "The user set {target} to read only for agents in Quayside, so this was refused and nothing was done. Don't try again or look for another way to make this change; tell the user, who can change it on Quayside's AI page."
    )
}

/// The level an organization's managed settings (`mcp.defaultPolicy`) give a scope the user
/// hasn't set: one level for engines, one for Kubernetes contexts and one for sandboxes.
pub fn organization_default(managed: &crate::policy::Policy, scope: &str) -> Option<Level> {
    let kind = if scope.starts_with("k8s:") {
        "kube"
    } else if scope.starts_with("sandbox:") {
        "sandbox"
    } else {
        "engine"
    };
    match managed.mcp_default(kind)? {
        "allowChanges" => Some(Level::AllowChanges),
        "readOnly" => Some(Level::ReadOnly),
        _ => Some(Level::Ask),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_against_each_effect() {
        use Effect::*;
        assert_eq!(decide(Level::Ask, Change), Verdict::Ask);
        assert_eq!(decide(Level::Ask, Destroy), Verdict::Ask);
        assert_eq!(decide(Level::AllowChanges, Change), Verdict::Allow);
        assert_eq!(decide(Level::AllowChanges, Destroy), Verdict::Ask, "deleting always asks");
        assert_eq!(decide(Level::ReadOnly, Change), Verdict::Refuse);
        assert_eq!(decide(Level::ReadOnly, Destroy), Verdict::Refuse);
        for level in [Level::Ask, Level::AllowChanges, Level::ReadOnly] {
            assert_eq!(decide(level, Read), Verdict::Ask, "a read that asks (data leaving the PC) keeps asking");
        }
    }

    #[test]
    fn a_call_that_reaches_this_computer_asks_even_when_changes_are_allowed() {
        use Effect::*;
        assert_eq!(decide_call(Level::AllowChanges, Change, true), Verdict::Ask);
        assert_eq!(decide_call(Level::AllowChanges, Change, false), Verdict::Allow);
        assert_eq!(decide_call(Level::ReadOnly, Change, true), Verdict::Refuse, "read only still refuses it");
        assert_eq!(decide_call(Level::Ask, Change, true), Verdict::Ask);
    }

    #[test]
    fn a_gateway_tool_is_off_asks_or_runs() {
        assert_eq!(decide_tool(ToolLevel::Off), Verdict::Refuse);
        assert_eq!(decide_tool(ToolLevel::Ask), Verdict::Ask);
        assert_eq!(decide_tool(ToolLevel::Allow), Verdict::Allow);
        assert_eq!(ToolLevel::default(), ToolLevel::Ask, "a tool you haven't set asks first");
        assert_eq!(serde_json::to_value([ToolLevel::Off, ToolLevel::Ask, ToolLevel::Allow]).unwrap(), serde_json::json!(["off", "ask", "allow"]));
        assert!(tool_refusal("github.delete_repo").contains("turned github.delete_repo off"));
    }

    #[test]
    fn an_organization_default_fills_scopes_the_user_left_alone() {
        let managed =
            crate::policy::from_value("policy.json", serde_json::json!({ "mcp": { "defaultPolicy": { "kube": "readOnly", "engine": "allowChanges" } } }));
        assert_eq!(organization_default(&managed, "k8s:prod"), Some(Level::ReadOnly));
        assert_eq!(organization_default(&managed, &confirm::engine_scope(EngineKind::Docker)), Some(Level::AllowChanges));
        assert_eq!(organization_default(&managed, "sandbox:abc123"), None);
        assert_eq!(organization_default(&crate::policy::Policy::default(), "k8s:prod"), None);
        let mut saved = Policies::default();
        saved.set("k8s:prod", Level::AllowChanges);
        assert_eq!(saved.saved("k8s:prod"), Some(Level::AllowChanges), "the user's own choice comes first");
        assert_eq!(saved.saved("k8s:dev"), None);
        saved.set_over("k8s:prod", Level::Ask, organization_default(&managed, "k8s:prod"));
        assert_eq!(saved.saved("k8s:prod"), Some(Level::Ask), "Ask First is kept over a default that isn't");
        saved.set_over("engine:Podman", Level::Ask, None);
        assert_eq!(saved.saved("engine:Podman"), None, "without one, Ask First still isn't stored");
    }

    #[test]
    fn levels_are_per_scope_and_ask_is_not_stored() {
        let wslc = confirm::engine_scope(EngineKind::Wslc);
        let mut policies = Policies::default();
        policies.set(&wslc, Level::AllowChanges);
        policies.set("k8s:prod", Level::ReadOnly);
        assert_eq!(policies.level(&wslc), Level::AllowChanges);
        assert_eq!(policies.level(&confirm::engine_scope(EngineKind::Docker)), Level::Ask);
        assert_eq!(policies.level("k8s:prod"), Level::ReadOnly);
        assert_eq!(policies.level("k8s:dev"), Level::Ask);
        assert_eq!(
            policies.entries(),
            vec![
                Entry { target: Target::Engine { engine: EngineKind::Wslc }, level: Level::AllowChanges },
                Entry { target: Target::Kube { context: "prod".into() }, level: Level::ReadOnly },
            ]
        );
        policies.set(&wslc, Level::Ask);
        assert_eq!(serde_json::to_value(&policies).unwrap(), serde_json::json!({ "k8s:prod": "readOnly" }));
        let back: Policies = serde_json::from_value(serde_json::json!({ "engine:Docker": "allowChanges" })).unwrap();
        assert_eq!(back.level("engine:Docker"), Level::AllowChanges);
    }

    #[test]
    fn the_page_names_engines_and_clusters() {
        let engine: Target = serde_json::from_value(serde_json::json!({ "kind": "engine", "engine": "podman" })).unwrap();
        assert_eq!(engine.scope().as_deref(), Some("engine:Podman"));
        let kube: Target = serde_json::from_value(serde_json::json!({ "kind": "kube", "context": "kind-dev" })).unwrap();
        assert_eq!(kube.scope().as_deref(), Some("k8s:kind-dev"));
        assert_eq!(Target::Kube { context: " ".into() }.scope(), None);
        assert_eq!(Target::Kube { context: "a\nb".into() }.scope(), None);
        assert!(serde_json::from_value::<Target>(serde_json::json!({ "kind": "registry", "context": "ghcr.io" })).is_err(), "registry reads always ask");
    }

    #[test]
    fn a_sandbox_has_a_policy_of_its_own() {
        let target: Target = serde_json::from_value(serde_json::json!({ "kind": "sandbox", "id": "1a2b3c4d" })).unwrap();
        assert_eq!(target.scope().as_deref(), Some("sandbox:1a2b3c4d"));
        assert_eq!(Target::Sandbox { id: "../x".into() }.scope(), None);
        assert_eq!(Target::Sandbox { id: String::new() }.scope(), None);
        let mut policies = Policies::default();
        policies.set("sandbox:1a2b3c4d", Level::AllowChanges);
        assert_eq!(policies.level("engine:Docker"), Level::Ask, "allowing changes in a sandbox allows none on its engine");
        assert_eq!(policies.entries(), vec![Entry { target, level: Level::AllowChanges }]);
    }
}
