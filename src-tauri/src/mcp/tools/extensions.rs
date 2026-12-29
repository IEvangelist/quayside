//! Tools Quayside extensions give agents (website/content/docs/extension-api.md). An installed,
//! enabled extension that was granted `mcp:tools` has a toolset named after its id; each tool is
//! `ext_<id>_<tool>`, and runs in the extension's page, which Quayside's window loads for the call.
//! Tools that change something ask first, as Quayside's own do.

use std::sync::Arc;

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde_json::{Value, json};

use super::{Consent, Ctx, Effect, Stop, ToolFuture, ask_tool, boxed, render, visible};
use crate::extensions::quayside::{
    manifest::{self, Manifest, Problem},
    registry::{self, Installed},
};

pub const PREFIX: &str = "ext_";
/// What one toolset may add to an agent's tools/list, as `mcp::tests` holds Quayside's own to.
pub const BUDGET: usize = 10_000;

/// `ext_<id>_<tool>`. Ids have no underscores, so the name splits back exactly.
pub fn name(id: &str, tool: &str) -> String {
    format!("{PREFIX}{id}_{tool}")
}

/// The extension and tool a name is for.
pub fn split(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix(PREFIX)?.split_once('_')
}

/// Whether a tool name is an extension's, whatever it refers to.
pub fn owns(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// One extension's toolset.
#[derive(Clone, Debug)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub manifest: Manifest,
}

impl Offer {
    pub fn tools(&self) -> Vec<Tool> {
        tools_for(&self.manifest)
    }
}

fn annotations(t: &manifest::Tool, title: &str, open_world: bool) -> ToolAnnotations {
    let read = t.effect == manifest::Effect::Read;
    let base = ToolAnnotations::with_title(title).read_only(read).open_world(open_world);
    if read { base } else { base.destructive(t.effect == manifest::Effect::Destroy) }
}

/// An extension's tool as tools/list gives it: its name in Quayside's namespace, the extension's
/// name on its title, and a description that says when it asks first.
pub fn tool_for(m: &Manifest, t: &manifest::Tool) -> Tool {
    let title = format!("{}: {}", m.name, t.title);
    let description = match t.effect {
        manifest::Effect::Read => t.description.clone(),
        _ => format!("{} Asks the user first.", t.description.trim_end()),
    };
    let schema = match &t.input {
        Value::Object(map) => map.clone(),
        _ => JsonObject::new(),
    };
    let open_world = m.hosts().next().is_some();
    Tool::new(name(&m.id, &t.name), description, Arc::new(schema)).with_title(title.clone()).with_annotations(annotations(t, &title, open_world))
}

pub fn tools_for(m: &Manifest) -> Vec<Tool> {
    m.contributes.tools.iter().map(|t| tool_for(m, t)).collect()
}

/// What an extension's toolset adds to an agent's tools/list, in bytes.
pub fn bytes(m: &Manifest) -> usize {
    if m.contributes.tools.is_empty() {
        return 0;
    }
    serde_json::to_string(&tools_for(m)).map(|s| s.len()).unwrap_or(0)
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Refuses tools that would take more of an agent's context than one toolset may.
pub fn budget(m: &Manifest) -> Option<Problem> {
    let used = bytes(m);
    (used > BUDGET).then(|| Problem {
        path: "contributes.tools".into(),
        message: format!(
            "These tools take {} bytes of an agent's context, {} over the {} bytes one toolset may use. Shorten their descriptions or input schemas.",
            thousands(used),
            thousands(used - BUDGET),
            thousands(BUDGET)
        ),
    })
}

fn offer(e: &Installed) -> Option<Offer> {
    if !e.enabled || !e.has(manifest::MCP_TOOLS) || e.manifest.contributes.tools.is_empty() {
        return None;
    }
    let m = &e.manifest;
    let titles: Vec<&str> = m.contributes.tools.iter().map(|t| t.title.as_str()).collect();
    let summary = format!("the {} extension, from {}: {}", m.name, m.publisher, titles.join(", ").to_lowercase());
    Some(Offer { id: m.id.clone(), name: m.name.clone(), summary, manifest: m.clone() })
}

/// The toolsets of installed, enabled extensions, while Quayside extensions are on.
pub fn offered() -> Vec<Offer> {
    if !crate::extensions::quayside::enabled() {
        return Vec::new();
    }
    let Some(data_dir) = crate::extensions::quayside::data_dir() else { return Vec::new() };
    offered_in(&registry::read(&data_dir).extensions)
}

pub fn offered_in(extensions: &[Installed]) -> Vec<Offer> {
    extensions.iter().filter_map(offer).collect()
}

/// Checks arguments against a tool's input schema: an object, its required properties there, no
/// others when it's strict, and each value of the type its property names.
pub fn check_args(schema: &Value, args: &Value) -> Result<(), String> {
    let Value::Object(given) = args else { return Err("The arguments must be an object.".into()) };
    let props = schema.get("properties").and_then(Value::as_object);
    for name in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if !given.contains_key(name) {
            return Err(format!("{name} is required."));
        }
    }
    let strict = schema.get("additionalProperties") != Some(&Value::Bool(true));
    for (key, value) in given {
        let Some(prop) = props.and_then(|p| p.get(key)) else {
            if strict {
                return Err(format!("This tool has no argument {}.", visible(key)));
            }
            continue;
        };
        let types: Vec<&str> = match prop.get("type") {
            Some(Value::String(t)) => vec![t.as_str()],
            Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
            _ => continue,
        };
        let fits = |t: &str| match t {
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            "null" => value.is_null(),
            _ => true,
        };
        if !types.iter().any(|t| fits(t)) {
            return Err(format!("{key} must be {}.", types.join(" or ")));
        }
        if let Some(options) = prop.get("enum").and_then(Value::as_array)
            && !options.contains(value)
        {
            return Err(format!("{key} must be one of {}.", options.iter().map(|o| o.to_string()).collect::<Vec<_>>().join(", ")));
        }
    }
    Ok(())
}

/// The arguments as the user reads them in the approval: `container web, port 8080`.
fn shown(args: &Value) -> String {
    let mut value = args.clone();
    super::redact::json(&mut value);
    let parts: Vec<String> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| {
            let text = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let text: String = text.chars().take(200).collect();
            format!("{k} {text}")
        })
        .collect();
    if parts.is_empty() { "no arguments".into() } else { parts.join(", ") }
}

/// What an agent's call to an extension's tool runs: found among the offered toolsets, its
/// arguments checked, asked first unless it only reads, then run in the extension's page.
pub(super) fn dispatch<'a>(ctx: &'a Ctx, name: &'a str, args: Value, consent: &'a mut Option<Consent>) -> ToolFuture<'a> {
    boxed(move || async move {
        if !crate::extensions::quayside::enabled() {
            return Err(Stop::Invalid(crate::features::refusal(crate::features::FeatureId::QuaysideExtensions)));
        }
        run(ctx, &offered(), name, args, consent).await
    })
}

/// `dispatch`, among `offers`.
async fn run(ctx: &Ctx, offers: &[Offer], name: &str, args: Value, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let (id, tool) = split(name).ok_or_else(|| Stop::Invalid(format!("Quayside has no tool named {}.", visible(name))))?;
    let offer = offers.iter().find(|o| o.id == id).ok_or_else(|| {
        Stop::Invalid(format!("No installed, enabled extension named {} gives agents tools. The user can check under Extensions in Quayside.", visible(id)))
    })?;
    let spec = offer
        .manifest
        .contributes
        .tools
        .iter()
        .find(|t| t.name == tool)
        .ok_or_else(|| Stop::Invalid(format!("{} has no tool named {}.", offer.name, visible(tool))))?;
    check_args(&spec.input, &args).map_err(|e| Stop::Invalid(format!("The arguments aren't valid: {e}")))?;
    let effect = match spec.effect {
        manifest::Effect::Read => Effect::Read,
        manifest::Effect::Change => Effect::Change,
        manifest::Effect::Destroy => Effect::Destroy,
    };
    if effect != Effect::Read {
        let engine = ctx.host.active().unwrap_or(crate::engine::model::EngineKind::HERE[0]);
        let title = format!("{}: {}?", offer.name, spec.title);
        let detail = format!(
            "{} asks the {} extension, from {}, to run its {} tool with {}. It runs in the extension's page, which can do only what you allowed it when you installed it.",
            ctx.client,
            offer.name,
            offer.manifest.publisher,
            spec.title,
            shown(&args)
        );
        ask_tool(ctx, name, effect, engine, &super::confirm::extension_scope(id), title, detail, None, Vec::new(), Vec::new(), consent).await?;
    }
    let call = ToolCall { extension: offer.id.clone(), tool: spec.name.clone(), args, client: ctx.client.clone() };
    let value = ctx.host.extension_tool(call).await.map_err(Stop::Invalid)?;
    Ok(render(json!({ "extension": offer.name, "result": value })))
}

/// One call to an extension's tool, for the window to run in the extension's page.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub extension: String,
    pub tool: String,
    pub args: Value,
    /// The agent that called it.
    pub client: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(tools: Value) -> Manifest {
        manifest::parse_with(
            &json!({ "manifestVersion": 1, "id": "port-notes", "name": "Port Notes", "version": "1.0.0", "publisher": "Quayside tests",
                "ui": { "entry": "index.html" }, "permissions": ["mcp:tools", "network:fetch:api.github.com"], "contributes": { "tools": tools } })
            .to_string(),
            &|_| false,
            &|_| None,
        )
        .unwrap()
    }

    #[test]
    fn tools_are_named_in_their_extensions_namespace() {
        assert_eq!(name("port-notes", "add_note"), "ext_port-notes_add_note");
        assert_eq!(split("ext_port-notes_add_note"), Some(("port-notes", "add_note")));
        assert_eq!(split("list_containers"), None);
        let m = manifest(json!([{ "name": "add_note", "title": "Add Note", "description": "Adds a note.", "effect": "change" }]));
        let tool = serde_json::to_value(tool_for(&m, &m.contributes.tools[0])).unwrap();
        assert_eq!(tool["name"], "ext_port-notes_add_note");
        assert_eq!(tool["title"], "Port Notes: Add Note");
        assert_eq!(tool["description"], "Adds a note. Asks the user first.");
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["openWorldHint"], true, "it can fetch from a host");
        assert!(tool["name"].as_str().unwrap().len() <= 64);
    }

    #[test]
    fn the_budget_says_by_how_much() {
        let small = manifest(json!([{ "name": "a", "title": "A", "description": "Reads.", "effect": "read" }]));
        assert!(budget(&small).is_none() && bytes(&small) < 400);
        assert_eq!(thousands(10_000), "10,000");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn only_enabled_extensions_granted_tools_offer_a_toolset() {
        let registry: registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let offers = offered_in(&registry.extensions);
        assert_eq!(offers.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["hello"], "log-lens has no tools and is off");
        assert_eq!(offers[0].tools()[0].name, "ext_hello_count_containers");
        assert!(offers[0].summary.starts_with("the Hello extension, from Quayside samples: count containers"));
        let mut off = registry.extensions.clone();
        off[0].enabled = false;
        assert!(offered_in(&off).is_empty(), "a disabled extension's tools aren't listed");
        off[0].enabled = true;
        off[0].granted.retain(|p| p != "mcp:tools");
        assert!(offered_in(&off).is_empty(), "nor are tools it wasn't granted");
    }

    #[test]
    fn arguments_follow_the_schema() {
        let schema = json!({ "type": "object", "properties": { "port": { "type": "integer" }, "kind": { "type": "string", "enum": ["tcp", "udp"] } }, "required": ["port"], "additionalProperties": false });
        assert!(check_args(&schema, &json!({ "port": 8080 })).is_ok());
        assert!(check_args(&schema, &json!({ "port": 8080, "kind": "udp" })).is_ok());
        assert_eq!(check_args(&schema, &json!({})).unwrap_err(), "port is required.");
        assert_eq!(check_args(&schema, &json!({ "port": "80" })).unwrap_err(), "port must be integer.");
        assert_eq!(check_args(&schema, &json!({ "port": 80, "kind": "icmp" })).unwrap_err(), "kind must be one of \"tcp\", \"udp\".");
        assert_eq!(check_args(&schema, &json!({ "port": 80, "extra": 1 })).unwrap_err(), "This tool has no argument extra.");
        assert!(check_args(&json!({ "type": "object", "additionalProperties": true }), &json!({ "extra": 1 })).is_ok());
        assert!(check_args(&schema, &json!([1])).is_err());
    }

    #[test]
    fn approvals_show_arguments_with_secrets_masked() {
        assert_eq!(shown(&json!({ "container": "web", "port": 8080 })), "container web, port 8080");
        assert!(shown(&json!({ "token": "ghp_abcdefghijklmnop" })).contains("••••"));
        assert_eq!(shown(&json!({})), "no arguments");
    }

    #[test]
    fn an_extensions_toolset_loads_by_its_id() {
        use super::super::{ExtLoaded, LOAD_TOOLSET, listed_catalog_ext, loaded_reply_with, toolset_args_ext};
        let registry: registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let offers = offered_in(&registry.extensions);
        let all = |_: &str| true;
        let names = |tools: Vec<Tool>| tools.into_iter().map(|t| t.name.to_string()).collect::<Vec<_>>();

        let fresh = listed_catalog_ext(&[], &ExtLoaded::default(), &all, &offers, &[]);
        let load = fresh.iter().find(|t| t.name == LOAD_TOOLSET).unwrap();
        let schema = serde_json::to_value(&load.input_schema).unwrap();
        assert!(schema["properties"]["toolsets"]["items"]["enum"].as_array().unwrap().contains(&json!("hello")));
        assert!(load.description.as_deref().unwrap().contains("hello: the Hello extension, from Quayside samples: count containers"));
        assert!(!names(fresh).contains(&"ext_hello_count_containers".to_string()), "listed once loaded");

        let (sets, ext) = toolset_args_ext(json!({ "toolsets": ["hello", "images"] }).as_object(), &all, &offers).unwrap();
        assert_eq!((sets.len(), ext[0].id.as_str()), (1, "hello"));
        let loaded = ExtLoaded { all: false, ids: vec!["hello".into()] };
        assert!(names(listed_catalog_ext(&[], &loaded, &all, &offers, &[])).contains(&"ext_hello_count_containers".to_string()));
        let reply: Value = serde_json::from_str(&loaded_reply_with(&[], &ext)).unwrap();
        assert_eq!((reply["loaded"].clone(), reply["tools"][0]["name"].clone()), (json!(["hello"]), json!("ext_hello_count_containers")));
        let unknown = toolset_args_ext(json!({ "toolsets": ["nope"] }).as_object(), &all, &offers).map(|_| ()).unwrap_err();
        assert!(unknown.contains("no toolset named nope") && unknown.contains("hello"), "{unknown}");
    }

    /// The app, as far as an extension's tool reaches it: the user answers at once, and the page
    /// answers every call with two running containers.
    struct Page {
        book: super::super::confirm::Book,
        answer: std::sync::Mutex<super::super::confirm::Decision>,
        prompts: std::sync::Mutex<Vec<super::super::confirm::Prompt>>,
        calls: std::sync::Mutex<Vec<ToolCall>>,
    }

    impl super::super::Host for Page {
        fn active(&self) -> Option<crate::engine::model::EngineKind> {
            Some(crate::engine::model::EngineKind::Docker)
        }
        fn backend(&self) -> crate::engine::error::EngineResult<crate::engine::Backend> {
            Err(crate::engine::error::EngineError::NoEngine)
        }
        fn data_dir(&self) -> std::path::PathBuf {
            std::env::temp_dir()
        }
        fn start_job(&self, _id: &str) -> crate::engine::error::EngineResult<tokio_util::sync::CancellationToken> {
            Ok(tokio_util::sync::CancellationToken::new())
        }
        fn finish_job(&self, _id: &str) {}
        fn job_live(&self, _id: &str) -> bool {
            false
        }
        fn job(&self, _event: super::super::JobEvent) {}
        fn ask(
            &self,
            session: u64,
            prompt: super::super::confirm::Prompt,
        ) -> (super::super::confirm::Prompt, tokio::sync::oneshot::Receiver<super::super::confirm::Decision>) {
            use crate::locks::LockExt;
            let (prompt, answer) = self.book.open(session, prompt, 0);
            self.prompts.lock_safe().push(prompt.clone());
            self.book.respond(prompt.id, *self.answer.lock_safe(), 1).unwrap();
            (prompt, answer)
        }
        fn withdraw(&self, id: u64) {
            self.book.withdraw(id);
        }
        fn app_action(&self, _engine: crate::engine::model::EngineKind, _op: &crate::apps::AppOp, _stage: super::super::AppStage) {}
        fn extension_tool(&self, call: ToolCall) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + '_>> {
            use crate::locks::LockExt;
            self.calls.lock_safe().push(call);
            Box::pin(std::future::ready(Ok(json!({ "running": 2 }))))
        }
    }

    #[tokio::test]
    async fn read_tools_run_at_once_and_changing_ones_ask_first() {
        use crate::locks::LockExt;
        let page = std::sync::Arc::new(Page {
            book: Default::default(),
            answer: std::sync::Mutex::new(super::super::confirm::Decision::Deny),
            prompts: Default::default(),
            calls: Default::default(),
        });
        let ctx = Ctx {
            host: page.clone(),
            session: 1,
            client: "Test Agent".into(),
            grants: Default::default(),
            progress: std::sync::Arc::new(|_| Box::pin(async {})),
            bound: None,
        };
        let registry: registry::Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let mut hello = registry.get("hello").unwrap().clone();
        hello.manifest.contributes.tools.push(manifest::Tool {
            name: "restart_all".into(),
            title: "Restart All".into(),
            description: "Restarts every running container.".into(),
            effect: manifest::Effect::Change,
            input: json!({ "type": "object", "properties": { "wait": { "type": "boolean" } }, "additionalProperties": false }),
        });
        let offers = offered_in(&[hello]);
        let mut consent = None;

        let read = run(&ctx, &offers, "ext_hello_count_containers", json!({}), &mut consent).await.map_err(Stop::message).unwrap();
        assert_eq!(read, r#"{"extension":"Hello","result":{"running":2}}"#);
        assert!(page.prompts.lock_safe().is_empty() && consent.is_none(), "a read tool doesn't ask");
        assert_eq!(page.calls.lock_safe()[0].client, "Test Agent");

        let denied = run(&ctx, &offers, "ext_hello_restart_all", json!({ "wait": true }), &mut consent).await.map_err(Stop::message).unwrap_err();
        assert!(denied.contains("declined"), "{denied}");
        let prompt = page.prompts.lock_safe()[0].clone();
        assert_eq!(prompt.title, "Hello: Restart All?");
        assert!(
            prompt.detail.starts_with("Test Agent asks the Hello extension, from Quayside samples, to run its Restart All tool with wait true."),
            "{}",
            prompt.detail
        );
        assert_eq!(page.calls.lock_safe().len(), 1, "nothing runs once it's declined");

        *page.answer.lock_safe() = super::super::confirm::Decision::Allow;
        assert!(run(&ctx, &offers, "ext_hello_restart_all", json!({}), &mut consent).await.is_ok());
        assert_eq!(page.calls.lock_safe().len(), 2);

        let bad = run(&ctx, &offers, "ext_hello_restart_all", json!({ "wait": "yes" }), &mut consent).await.map_err(Stop::message).unwrap_err();
        assert!(bad.contains("wait must be boolean"), "{bad}");
        let missing = run(&ctx, &offers, "ext_hello_nothing", json!({}), &mut consent).await.map_err(Stop::message).unwrap_err();
        assert_eq!(missing, "Hello has no tool named nothing.");
        let other = run(&ctx, &offers, "ext_log-lens_count", json!({}), &mut consent).await.map_err(Stop::message).unwrap_err();
        assert!(other.starts_with("No installed, enabled extension named log-lens gives agents tools."), "{other}");
    }
}
