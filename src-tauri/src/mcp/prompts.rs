//! Prompts: Quayside's assists as slash commands in an agent's chat (`/quayside.diagnose_app` in VS
//! Code, `/` in the Copilot CLI). Each one gathers the same facts the in-app assist starts from and
//! pairs them with that assist's instructions, so the agent starts where Quayside's own panel would.
//! Also completions for their arguments and the resource templates' placeholders.

use rmcp::model::{Prompt, PromptArgument, PromptMessage, Role};

use super::tools::{self, Host};
use crate::{
    ai::{
        self,
        context::{self, Built, InsightFacts},
    },
    engine::error::{EngineError, EngineResult},
};

pub struct PromptSpec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Name, description, required.
    pub arguments: &'static [(&'static str, &'static str, bool)],
    /// The toolsets its instructions use, listed when an agent fetches it.
    pub toolsets: &'static [&'static str],
}

const CONTAINER: (&str, &str, bool) = ("container", "The container's name or ID.", true);
const APP: (&str, &str, bool) = ("app", "The app's name, or a Kubernetes app's id (k8s/<namespace>/<name>).", true);

pub const PROMPTS: &[PromptSpec] = &[
    PromptSpec {
        name: "triage",
        title: "What Needs Attention",
        description: "Goes through what Quayside's own checks noticed on the active engine, most serious first, and fixes what it can with your approval.",
        arguments: &[],
        toolsets: &["apps", "images", "builds", "network", "system"],
    },
    PromptSpec {
        name: "diagnose_container",
        title: "Diagnose Container",
        description: "Finds out why a container stopped, keeps restarting or fails its health check, starting from its state, health checks and last log lines.",
        arguments: &[CONTAINER],
        toolsets: &["apps", "network", "system"],
    },
    PromptSpec {
        name: "diagnose_app",
        title: "Diagnose App",
        description: "Finds out why an app (Compose or Kubernetes) isn't fully running, starting from its services, the struggling containers' last lines and its checks.",
        arguments: &[APP],
        toolsets: &["apps", "network", "system"],
    },
    PromptSpec {
        name: "fix_insight",
        title: "Fix Insight",
        description: "Confirms one of Quayside's insights still holds, finds the cause and fixes it. get_insights lists their ids.",
        arguments: &[("insight", "The insight's id, as get_insights shows it.", true)],
        toolsets: &["apps", "images", "builds", "network", "system"],
    },
    PromptSpec {
        name: "harden_app",
        title: "Harden App",
        description: "Makes a Compose app sturdier: health checks, restart policies, depends_on conditions, limits, pinned images, secrets and read-only mounts, as edits you approve.",
        arguments: &[("app", "The Compose app's name.", true)],
        toolsets: &["apps", "images"],
    },
    PromptSpec {
        name: "free_space",
        title: "Free Up Space",
        description: "Finds what's safe to delete on the active engine, with the evidence for each, and removes what you approve one at a time.",
        arguments: &[],
        toolsets: &["images", "builds", "system"],
    },
    PromptSpec {
        name: "why_slow",
        title: "Why Is It Slow?",
        description: "Compares a running container's CPU and memory with its limits, reads its logs, and recommends or makes the change, then measures again.",
        arguments: &[CONTAINER],
        toolsets: &["apps", "system"],
    },
    PromptSpec {
        name: "optimize_dockerfile",
        title: "Optimize Dockerfile",
        description: "Makes an image Quayside built smaller and faster to rebuild: edits to its Dockerfile and .dockerignore, a rebuild, and the size before and after.",
        arguments: &[("build", "The build's id, as list_builds shows it.", true)],
        toolsets: &["apps", "images", "builds"],
    },
];

const TRIAGE: &str = "These are what Quayside's own checks noticed on this engine, most serious first; no AI was involved in finding them. \
Work through the problems, then the warnings: confirm each still holds with the read tools, find the cause, and fix what a tool can, one change at a time. \
For anything a tool can't fix, give the exact steps. Mention info items only in a closing line unless the user asks about them. \
If nothing needs attention, say so in one sentence.";

pub fn spec(name: &str) -> Option<&'static PromptSpec> {
    PROMPTS.iter().find(|p| p.name == name)
}

/// Every prompt, as `prompts/list` returns them.
pub fn catalog() -> Vec<Prompt> {
    PROMPTS
        .iter()
        .map(|p| {
            let arguments = p.arguments.iter().map(|(name, description, required)| PromptArgument::new(*name).with_description(*description).with_required(*required)).collect::<Vec<_>>();
            Prompt::new(p.name, Some(p.description), (!arguments.is_empty()).then_some(arguments)).with_title(p.title)
        })
        .collect()
}

fn argument(args: &serde_json::Map<String, serde_json::Value>, name: &str, what: &str) -> EngineResult<String> {
    let value = args.get(name).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty());
    let value = value.ok_or_else(|| EngineError::InvalidInput(format!("Give the {what}.")))?;
    tools::checked_operand(value, what)
}

/// The prompt's one message: the assist's instructions for an outside agent, then the facts.
fn message(built: &Built) -> PromptMessage {
    let instructions = context::agent_instructions(built.kind);
    PromptMessage::new_text(Role::User, format!("{instructions}\n\n---\n\n{}", built.prompt))
}

/// Gathers a prompt's facts on the active engine. Errors say what to give or check.
pub async fn get(host: &dyn Host, name: &str, args: Option<serde_json::Map<String, serde_json::Value>>) -> EngineResult<(String, PromptMessage)> {
    let Some(spec) = spec(name) else {
        return Err(EngineError::InvalidInput(format!("Quayside has no prompt named {name}.")));
    };
    let args = args.unwrap_or_default();
    if let Some(extra) = args.keys().find(|k| !spec.arguments.iter().any(|(n, ..)| n == k)) {
        return Err(EngineError::InvalidInput(format!("{name} has no argument {extra}.")));
    }
    let data_dir = host.data_dir();
    let built = match name {
        "triage" => {
            let backend = host.backend()?;
            let list = crate::insights::current(&backend, &data_dir).await?;
            return Ok((spec.description.into(), triage(backend.kind, &list)));
        }
        "diagnose_container" => {
            let backend = host.backend()?;
            let id = argument(&args, "container", "container")?;
            ai::container_built(backend.kind, &backend, &data_dir, &id, None, None).await?
        }
        "diagnose_app" => {
            let app = argument(&args, "app", "app")?;
            if app.starts_with("k8s/") {
                ai::kube_app_built(&data_dir, &app).await?
            } else {
                let backend = host.backend()?;
                ai::app_built(backend.kind, &backend, &data_dir, &app, None).await?
            }
        }
        "fix_insight" => {
            let backend = host.backend()?;
            let id = argument(&args, "insight", "insight id")?;
            let list = crate::insights::current(&backend, &data_dir).await?;
            let found = list.into_iter().find(|i| i.id == id).ok_or_else(|| {
                EngineError::InvalidInput(format!("Quayside doesn't see the insight {id} now; it may have cleared. get_insights lists the current ones."))
            })?;
            let facts: InsightFacts = serde_json::to_value(&found).ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            ai::insight_built(backend.kind, Some(&backend), &data_dir, &facts).await
        }
        "harden_app" => {
            let backend = host.backend()?;
            let app = argument(&args, "app", "app")?;
            ai::harden_built(backend.kind, &backend, &data_dir, &app).await?
        }
        "free_space" => {
            let backend = host.backend()?;
            ai::space_built(backend.kind, &backend).await?
        }
        "why_slow" => {
            let backend = host.backend()?;
            let id = argument(&args, "container", "container")?;
            ai::performance_built(backend.kind, &backend, &data_dir, &id).await?
        }
        "optimize_dockerfile" => {
            let backend = host.backend()?;
            let build = argument(&args, "build", "build id")?;
            let running = |job: &str| host.job_live(job);
            ai::dockerfile_built(backend.kind, &backend, &data_dir, &running, &build).await?
        }
        _ => return Err(EngineError::InvalidInput(format!("Quayside has no prompt named {name}."))),
    };
    Ok((spec.description.into(), message(&built)))
}

/// The triage prompt: the insights as a short list, redacted like every other fact.
fn triage(engine: crate::engine::model::EngineKind, list: &[crate::insights::Insight]) -> PromptMessage {
    let mut facts = format!("Engine: {}\n", engine.display_name());
    if list.is_empty() {
        facts.push_str("Quayside's checks found nothing that needs attention.\n");
    }
    for i in list.iter().take(30) {
        let severity = serde_json::to_value(i.severity).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        facts.push_str(&format!("\n- [{severity}] {} (id {})\n  {}\n  Recommended: {}\n", i.title, i.id, i.detail, i.recommendation));
        for e in i.evidence.iter().take(5) {
            facts.push_str(&format!("  · {e}\n"));
        }
    }
    let facts = ai::redact::redact(&facts).text;
    let instructions = format!("{}\n\n{TRIAGE}", context::AGENT_COMMON);
    PromptMessage::new_text(Role::User, format!("{instructions}\n\n---\n\n{facts}"))
}

/// The most completions one answer carries, as the protocol allows.
const MAX_COMPLETIONS: usize = 100;

/// Values for a prompt argument or a resource template placeholder, from what's on the engine now,
/// those starting with what's typed first, then those containing it.
pub async fn complete(host: &dyn Host, argument: &str, typed: &str) -> Vec<String> {
    let mut all: Vec<String> = match argument {
        "container" => match host.backend() {
            Ok(b) => b.containers().await.map(|list| list.into_iter().map(|c| c.name).collect()).unwrap_or_default(),
            Err(_) => Vec::new(),
        },
        "app" => match host.backend() {
            Ok(b) => match crate::apps::containers(&b).await {
                Ok(containers) => crate::apps::summarize(&containers, &host.data_dir(), b.kind).into_iter().map(|a| a.name).collect(),
                Err(_) => Vec::new(),
            },
            Err(_) => Vec::new(),
        },
        "image" => match host.backend() {
            Ok(b) => b
                .images()
                .await
                .map(|list| {
                    list.into_iter()
                        .filter_map(|i| match (i.repository.filter(|r| r != "<none>"), i.tag.filter(|t| t != "<none>")) {
                            (Some(r), Some(t)) => Some(format!("{r}:{t}")),
                            (Some(r), None) => Some(r),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        },
        "build" => match host.backend() {
            Ok(b) => crate::builds::list(&host.data_dir(), Some(b.kind), |id| host.job_live(id)).into_iter().map(|r| r.id).collect(),
            Err(_) => Vec::new(),
        },
        "insight" => match host.backend() {
            Ok(b) => crate::insights::current(&b, &host.data_dir()).await.map(|list| list.into_iter().map(|i| i.id).collect()).unwrap_or_default(),
            Err(_) => Vec::new(),
        },
        _ => Vec::new(),
    };
    rank(&mut all, typed);
    all
}

/// Keeps the values that start with or contain `typed` (ignoring case), starts first, at most 100.
fn rank(values: &mut Vec<String>, typed: &str) {
    let typed = typed.trim().to_lowercase();
    values.sort();
    values.dedup();
    values.retain(|v| v.to_lowercase().contains(&typed));
    values.sort_by_key(|v| !v.to_lowercase().starts_with(&typed));
    values.truncate(MAX_COMPLETIONS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::context::AssistKind;

    #[test]
    fn every_prompt_has_an_instruction_set_and_documented_arguments() {
        let listed = catalog();
        assert_eq!(listed.len(), PROMPTS.len());
        for p in PROMPTS {
            assert!(p.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'), "{} reads well as a slash command", p.name);
            assert!(p.arguments.iter().all(|(_, d, _)| !d.is_empty()));
        }
        // The prompts reuse the assists' own instructions, rewritten for an outside agent.
        let text = context::agent_instructions(AssistKind::Harden);
        assert!(text.contains("Quayside's own window") && text.contains("healthcheck"));
        assert!(!text.contains("Quayside shows them"), "the in-app panel's wording stays out");
    }

    #[test]
    fn completions_put_prefix_matches_first_and_cap_the_list() {
        let mut v: Vec<String> = ["shop-db", "api", "shop-api", "web", "shop-api"].map(String::from).to_vec();
        rank(&mut v, "Shop");
        assert_eq!(v, ["shop-api", "shop-db"]);
        let mut v = vec!["web-1".to_string(), "api-web".into(), "db".into()];
        rank(&mut v, "web");
        assert_eq!(v, ["web-1", "api-web"]);
        let mut many: Vec<String> = (0..300).map(|i| format!("c{i:03}")).collect();
        rank(&mut many, "");
        assert_eq!(many.len(), MAX_COMPLETIONS);
    }

    #[test]
    fn triage_lists_insights_with_ids_and_masks_secrets() {
        let insight = crate::insights::Insight {
            id: "crashed:abc".into(),
            kind: crate::insights::InsightKind::Crashed,
            severity: crate::insights::Severity::Problem,
            subject: crate::insights::Subject { kind: crate::insights::SubjectKind::Container, id: "abc".into(), name: "api".into() },
            title: "api crashed".into(),
            detail: "Exited with code 1.".into(),
            recommendation: "Read its logs.".into(),
            evidence: vec!["DATABASE_URL=postgres://app:hunter2@db/shop".into()],
            action: None,
        };
        let msg = serde_json::to_string(&triage(crate::engine::model::EngineKind::Docker, &[insight])).unwrap();
        assert!(msg.contains("[problem] api crashed (id crashed:abc)"));
        assert!(!msg.contains("hunter2"));
        let empty = serde_json::to_string(&triage(crate::engine::model::EngineKind::Docker, &[])).unwrap();
        assert!(empty.contains("found nothing that needs attention"));
    }
}
