//! The assistant's hands: Quayside's MCP tools, registered on each assist session so the model can
//! look further than the facts it was given, and act once the user approves.
//!
//! Every call runs the same code as an MCP agent's (`mcp::tools`), through a host that asks inside
//! the assist panel instead of a dialog: the approval card shows exactly what will happen, and the
//! call waits for Approve or Deny. Reads run at once. Results are redacted again with the assists'
//! own rules before the model sees them, and each question gets a fixed number of tool calls.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

use copilot_sdk::{
    tool::ToolHandler,
    types::{DeferMode, Tool, ToolInvocation, ToolResult, ToolResultExpanded},
};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{AssistEvent, redact, usage};
use crate::{
    apps::AppOp,
    engine::{Backend, error::EngineResult, model::EngineKind},
    locks::LockExt,
    mcp::{
        confirm::{Book, Decision, Grants, MoreTimeError, Prompt, RespondError},
        tools::{self, AppStage, Consent, Ctx, Effect, Host, JobEvent},
    },
    telemetry::{self, Call, CallKind, Outcome},
};

/// Tool calls one question may make; then the model is told to answer with what it found.
pub const MAX_STEPS: u32 = 24;
/// The most of one tool result the model reads.
const MAX_RESULT: usize = 32 << 10;
/// The most of one tool result the panel keeps as a step's evidence.
const MAX_EVIDENCE: usize = 4 << 10;
/// Who asks, in the call log and the Activity panel.
pub const CLIENT: &str = "Quayside AI";
/// What the model reads when a background diagnosis tries anything but a read.
pub const BACKGROUND_REFUSAL: &str = "Nothing ran: this is a background diagnosis, so you can only read, and nobody is there to approve a change. Finish with what you found, and give the fix as exact steps (the tool and its arguments, or the command) for the user to approve later.";

/// Whether a background diagnosis refuses a tool: anything that isn't a read, and opening a page
/// in a window nobody is looking at.
fn refused_in_background(name: &str) -> bool {
    name == "show_in_quayside" || tools::spec(name).is_none_or(|s| s.effect != Effect::Read)
}

pub type Emit = Arc<dyn Fn(AssistEvent) + Send + Sync>;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Running,
    Done,
    Failed,
    Denied,
    /// The approval card waited 2 minutes without an answer.
    Unanswered,
}

/// One tool call, as the panel's timeline shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub id: u64,
    pub tool: String,
    /// What it does or did, in words: "Read the last 100 lines of logs from api".
    pub title: String,
    pub status: StepStatus,
    /// read, change or destroy, as the MCP catalog classifies it.
    pub effect: &'static str,
    /// What the model read, redacted and cut short.
    pub evidence: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// The approval cards a conversation has open, and where its events go this turn.
#[derive(Default)]
pub struct Approvals {
    book: Book,
    emit: Mutex<Option<Emit>>,
}

impl Approvals {
    fn send(&self, event: AssistEvent) {
        let emit = self.emit.lock_safe().clone();
        if let Some(emit) = emit {
            emit(event);
        }
    }

    /// The user's Approve or Deny on a card.
    pub fn decide(&self, prompt: u64, approve: bool) -> Result<(), RespondError> {
        let result = self.book.respond(prompt, if approve { Decision::Allow } else { Decision::Deny }, now_ms());
        self.send(AssistEvent::ApprovalClosed { prompt_id: prompt });
        result
    }

    /// More Time on a card: its step waits 2 more minutes for Approve or Deny.
    pub fn more_time(&self, prompt: u64) -> Result<Prompt, MoreTimeError> {
        self.book.more_time(prompt, now_ms())
    }

    /// Closes every open card: the turn ended, was stopped, or the panel closed. The calls waiting
    /// on them are told no, so nothing runs without an answer.
    pub fn withdraw_all(&self) {
        for id in self.book.withdraw_all() {
            self.send(AssistEvent::ApprovalClosed { prompt_id: id });
        }
    }
}

/// The app, with confirmations going to the assist panel.
struct AgentHost {
    base: Arc<dyn Host>,
    approvals: Arc<Approvals>,
    read_only: Arc<AtomicBool>,
}

impl Host for AgentHost {
    fn active(&self) -> Option<EngineKind> {
        self.base.active()
    }

    fn backend(&self) -> EngineResult<Backend> {
        self.base.backend()
    }

    fn data_dir(&self) -> std::path::PathBuf {
        self.base.data_dir()
    }

    fn layer_cache(&self) -> Option<std::path::PathBuf> {
        self.base.layer_cache()
    }

    fn start_job(&self, id: &str) -> EngineResult<CancellationToken> {
        self.base.start_job(id)
    }

    fn finish_job(&self, id: &str) {
        self.base.finish_job(id);
    }

    fn job_live(&self, id: &str) -> bool {
        self.base.job_live(id)
    }

    fn job(&self, event: JobEvent) {
        self.base.job(event);
    }

    /// `session` is the step asking, so the card sits under it.
    /// A background diagnosis has no panel, so a read that would ask (an unfamiliar registry) is
    /// told no at once instead of opening a card.
    fn ask(&self, session: u64, prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
        if self.read_only.load(Ordering::SeqCst) {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Decision::Deny);
            return (prompt, rx);
        }
        let (prompt, answer) = self.approvals.book.open(session, prompt, now_ms());
        self.approvals.send(AssistEvent::Approval { step: session, prompt: prompt.clone() });
        (prompt, answer)
    }

    fn expires(&self, id: u64) -> Option<u64> {
        self.approvals.book.expires(id)
    }

    fn withdraw(&self, id: u64) {
        if self.approvals.book.withdraw(id) {
            self.approvals.send(AssistEvent::ApprovalClosed { prompt_id: id });
        }
    }

    fn app_action(&self, engine: EngineKind, op: &AppOp, stage: AppStage) {
        self.base.app_action(engine, op, stage);
    }

    fn show(&self, route: &str) {
        self.base.show(route);
    }

    fn docker_reach(&self) -> crate::devcontainers::tool::Reach {
        self.base.docker_reach()
    }
}

/// Counts a tool call as running while it lives, so the answer's clocks wait for it.
struct Busy(Arc<AtomicUsize>);

impl Busy {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Busy(count.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs one conversation's tool calls.
pub struct Runner {
    host: Arc<dyn Host>,
    approvals: Arc<Approvals>,
    grants: Arc<Mutex<Grants>>,
    /// Calls this turn, for the step budget.
    steps: AtomicU32,
    next: AtomicU64,
    busy: Arc<AtomicUsize>,
    /// Values hidden from tool results this turn.
    hidden: AtomicUsize,
    /// What the model calls this turn used, as the provider reported it.
    usage: Mutex<usage::Tally>,
    /// A background diagnosis: only reads run, and nothing asks.
    read_only: Arc<AtomicBool>,
    /// Evals answer tool calls from a script instead of an engine.
    #[cfg(test)]
    script: Option<Script>,
}

/// A scripted answer to one tool call: the text the tool would return, and whether it succeeded.
#[cfg(test)]
pub type Script = Arc<dyn Fn(&str, &Value) -> (String, bool) + Send + Sync>;

impl Runner {
    pub fn new(base: Arc<dyn Host>) -> Arc<Self> {
        let approvals = Arc::new(Approvals::default());
        let read_only = Arc::new(AtomicBool::new(false));
        Arc::new(Runner {
            host: Arc::new(AgentHost { base, approvals: approvals.clone(), read_only: read_only.clone() }),
            approvals,
            grants: Arc::default(),
            steps: AtomicU32::new(0),
            next: AtomicU64::new(0),
            busy: Arc::default(),
            hidden: AtomicUsize::new(0),
            usage: Mutex::default(),
            read_only,
            #[cfg(test)]
            script: None,
        })
    }

    /// A runner for a background diagnosis: reads run, anything else is refused at once with
    /// BACKGROUND_REFUSAL, and no approval card ever opens.
    pub fn read_only(base: Arc<dyn Host>) -> Arc<Self> {
        let runner = Self::new(base);
        runner.read_only.store(true, Ordering::SeqCst);
        runner
    }

    /// A runner whose tools answer from `script`, for evals.
    #[cfg(test)]
    pub fn scripted(base: Arc<dyn Host>, script: Script) -> Arc<Self> {
        let mut runner = Arc::into_inner(Self::new(base)).expect("a new runner has one owner");
        runner.script = Some(script);
        Arc::new(runner)
    }

    pub fn approvals(&self) -> Arc<Approvals> {
        self.approvals.clone()
    }

    /// A new question: a fresh step budget, and events going to this turn's panel.
    pub fn begin_turn(&self, emit: Emit) {
        self.steps.store(0, Ordering::SeqCst);
        self.hidden.store(0, Ordering::SeqCst);
        *self.usage.lock_safe() = usage::Tally::default();
        *self.approvals.emit.lock_safe() = Some(emit);
    }

    /// The turn is over: open cards close (their calls are denied) and events stop.
    pub fn end_turn(&self) {
        self.approvals.withdraw_all();
        *self.approvals.emit.lock_safe() = None;
    }

    /// Whether a tool call is running or waiting for the user.
    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0
    }

    pub fn steps(&self) -> u32 {
        self.steps.load(Ordering::SeqCst).min(MAX_STEPS)
    }

    pub fn hidden(&self) -> usize {
        self.hidden.load(Ordering::SeqCst)
    }

    /// Counts one model call's `assistant.usage` event.
    pub fn count_usage(&self, data: &Value) {
        self.usage.lock_safe().add(data);
    }

    pub fn usage(&self) -> Option<usage::Usage> {
        self.usage.lock_safe().usage()
    }

    /// Every Quayside tool that's offered now, for the session to offer the model. A Labs feature's
    /// tools wait until it's on.
    pub fn tools(self: &Arc<Self>) -> Vec<Tool> {
        tools::SPECS
            .iter()
            .filter(|s| tools::open(s.name))
            .map(|s| {
                let mut tool = Tool::new(s.name)
                    .with_description(s.description)
                    .with_parameters(tools::input_schema(s.name))
                    // Quayside's tools ask the user themselves; the runtime's own permission prompt would be refused.
                    .with_skip_permission(true)
                    .with_idempotent(s.effect == Effect::Read)
                    .with_handler(Arc::new(Handler { runner: self.clone(), name: s.name }));
                // The core tools stay loaded; the rest wait for tool search where the provider has it.
                tool.defer = Some(if tools::CORE_TOOLS.contains(&s.name) { DeferMode::Never } else { DeferMode::Auto });
                tool
            })
            .collect()
    }

    /// Runs one call: the timeline row, the approval card when it asks, the call itself, and the
    /// result redacted for the model. Returns the text the model reads and whether it succeeded.
    pub async fn call(&self, name: &str, args: Value) -> (String, bool) {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let n = self.steps.fetch_add(1, Ordering::SeqCst) + 1;
        if n > MAX_STEPS {
            if n == MAX_STEPS + 1 {
                self.approvals.send(AssistEvent::Limit { text: format!("Used all {MAX_STEPS} steps for this question, so it's answering with what it found.") });
            }
            return (
                format!("Quayside allows {MAX_STEPS} tool calls for one question and they're used up, so this one didn't run. Answer now from what you found, and say what you'd check next."),
                false,
            );
        }
        let effect = match tools::spec(name).map(|s| s.effect) {
            Some(Effect::Change) => "change",
            Some(Effect::Destroy) => "destroy",
            _ => "read",
        };
        let (doing, done) = describe(name, &args);
        let mut step = Step { id, tool: name.to_string(), title: doing, status: StepStatus::Running, effect, evidence: None };
        self.approvals.send(AssistEvent::Step { step: step.clone() });
        if self.read_only.load(Ordering::SeqCst) && refused_in_background(name) {
            let refusal: Result<String, String> = Err(BACKGROUND_REFUSAL.into());
            record(name, shown_args(&args), &telemetry::Scope::begin(), &refusal, Some(Consent::ReadOnly));
            step.status = StepStatus::Denied;
            step.evidence = Some(BACKGROUND_REFUSAL.into());
            self.approvals.send(AssistEvent::Step { step });
            return (BACKGROUND_REFUSAL.into(), false);
        }
        let _busy = Busy::new(&self.busy);

        let shown = shown_args(&args);
        let object = match args {
            Value::Object(map) => Some(map),
            Value::Null => None,
            _ => {
                step.status = StepStatus::Failed;
                self.approvals.send(AssistEvent::Step { step });
                return ("The arguments should be a JSON object.".into(), false);
            }
        };
        let ctx = Ctx { host: self.host.clone(), session: id, client: CLIENT.into(), grants: self.grants.clone(), progress: Arc::new(|_| Box::pin(async {})), bound: None };
        let scope = telemetry::Scope::begin();
        #[cfg(test)]
        let outcome = match &self.script {
            Some(script) => {
                let (text, ok) = script(name, &Value::Object(object.clone().unwrap_or_default()));
                tools::Outcome { result: if ok { Ok(text) } else { Err(text) }, consent: None }
            }
            None => scope.run(tools::call(&ctx, name, object)).await,
        };
        #[cfg(not(test))]
        let outcome = scope.run(tools::call(&ctx, name, object)).await;
        record(name, shown, &scope, &outcome.result, outcome.consent);

        let ok = outcome.result.is_ok();
        let raw = match outcome.result {
            Ok(text) | Err(text) => text,
        };
        let (text, hidden) = for_model(name, &raw);
        self.hidden.fetch_add(hidden, Ordering::SeqCst);
        step.status = match (ok, outcome.consent) {
            (true, _) => StepStatus::Done,
            (false, Some(Consent::Denied)) => StepStatus::Denied,
            (false, Some(Consent::TimedOut)) => StepStatus::Unanswered,
            _ => StepStatus::Failed,
        };
        if ok {
            step.title = done;
        }
        step.evidence = Some(clip(&text, MAX_EVIDENCE, "(The rest went to the model too.)"));
        self.approvals.send(AssistEvent::Step { step });
        (text, ok)
    }
}

struct Handler {
    runner: Arc<Runner>,
    name: &'static str,
}

#[async_trait::async_trait]
impl ToolHandler for Handler {
    async fn call(&self, invocation: ToolInvocation) -> Result<ToolResult, copilot_sdk::Error> {
        let (text, ok) = self.runner.call(self.name, invocation.arguments).await;
        let result = ToolResultExpanded::new(text, if ok { "success" } else { "failure" }).with_skip_large_output_processing(true);
        Ok(ToolResult::Expanded(result))
    }
}

fn clip(text: &str, max: usize, note: &str) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…\n{note}", &text[..end])
}

/// A tool result as the model reads it: the MCP masking already applied, then the assists' own
/// redaction (the same as the facts), cut to size. File contents keep their paths as written, so
/// an edit copied from them still matches.
pub fn for_model(tool: &str, text: &str) -> (String, usize) {
    let r = if tool == "read_app_file" { redact::redact_with_home(text, None) } else { redact::redact(text) };
    (clip(&r.text, MAX_RESULT, "(Cut short. Ask for less, such as a smaller tail or one container.)"), r.count)
}

/// Arguments as the call log shows them: masked and short.
fn shown_args(args: &Value) -> String {
    let mut value = args.clone();
    crate::mcp::redact::json(&mut value);
    clip(&value.to_string(), 300, "")
}

/// Each call in the Diagnostics call log, as Quayside's own work.
fn record(name: &str, args: String, scope: &telemetry::Scope, result: &Result<String, String>, consent: Option<Consent>) {
    let outcome = match (result, consent) {
        (Ok(_), _) => Outcome::Ok,
        (Err(_), Some(Consent::Denied | Consent::ReadOnly)) => Outcome::Rejected,
        (Err(_), Some(Consent::TimedOut)) => Outcome::TimedOut,
        (Err(_), _) => Outcome::Error,
    };
    scope.record(Call {
        id: 0,
        at: scope.started.0,
        kind: CallKind::Ipc,
        operation: format!("AI · {name}"),
        detail: format!("{CLIENT} · {name} {args}"),
        duration_ms: scope.started.1.elapsed().as_millis() as u64,
        outcome,
        status: consent.map(|c| c.label().to_string()),
        error: result.as_ref().err().map(|e| e.chars().take(300).collect()),
        output: result.as_ref().err().filter(|e| e.chars().count() > 300).and_then(|e| telemetry::output_text(e)),
        trace: None,
        background: false,
    });
}

/// What a call does while it runs, and what it did once it's done, in plain words.
pub fn describe(name: &str, args: &Value) -> (String, String) {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(|v| v.chars().take(80).collect::<String>());
    let app = arg("app").unwrap_or_else(|| "the app".into());
    let container = arg("container").unwrap_or_else(|| "the container".into());
    let service = arg("service").unwrap_or_else(|| "the service".into());
    let path = arg("path").unwrap_or_else(|| "a file".into());
    let image = arg("image").or_else(|| arg("reference")).unwrap_or_else(|| "the image".into());
    let scope = arg("container").or_else(|| arg("app"));
    let pair = |doing: String, done: String| (doing, done);
    let verb = |ing: &str, ed: &str, what: &str| pair(format!("{ing} {what}"), format!("{ed} {what}"));
    match name {
        "get_engines" => verb("Checking", "Checked", "the engines"),
        "get_insights" => verb("Reading", "Read", "what Quayside noticed"),
        "get_events" => verb("Reading", "Read", "what happened lately"),
        "get_timeline" => verb("Reading", "Read", &scope.as_deref().map_or("what changed lately".into(), |s| format!("what changed on {s}"))),
        "show_in_quayside" => pair("Opening a page".into(), "Opened a page in Quayside".into()),
        "exec_in_container" => pair(format!("Starting a command in {container}"), format!("Ran a command in {container}")),
        "run_container" => pair(format!("Starting a container from {image}"), format!("Started a container from {image}")),
        "open_app" => pair("Opening an app".into(), "Opened an app".into()),
        "propose_container_files" | "write_container_files" => {
            let folder = arg("folder").map(|f| f.rsplit(['\\', '/']).find(|p| !p.is_empty()).unwrap_or(&f).to_string()).unwrap_or_else(|| "the folder".into());
            if name == "propose_container_files" {
                pair(format!("Reading {folder} to containerize it"), format!("Drafted container files for {folder}"))
            } else {
                pair(format!("Writing container files in {folder}"), format!("Wrote container files in {folder}"))
            }
        }
        "list_sandboxes" => verb("Listing", "Listed", "sandboxes"),
        "get_sandbox" | "start_sandbox" | "stop_sandbox" | "exec_in_sandbox" | "expose_port" | "get_flight_record" => {
            let sandbox = arg("sandbox").unwrap_or_else(|| "the sandbox".into());
            match name {
                "get_sandbox" => pair(format!("Reading {sandbox}"), format!("Read {sandbox}")),
                "start_sandbox" => pair(format!("Starting {sandbox}"), format!("Started {sandbox}")),
                "stop_sandbox" => pair(format!("Stopping {sandbox}"), format!("Stopped {sandbox}")),
                "expose_port" => {
                    let port = args.get("port").and_then(Value::as_u64).map_or_else(|| "a port".to_string(), |p| format!("port {p}"));
                    pair(format!("Opening {port} of {sandbox}"), format!("Opened {port} of {sandbox}"))
                }
                "get_flight_record" => pair(format!("Reading what happened in {sandbox}"), format!("Read what happened in {sandbox}")),
                _ => pair(format!("Starting a command in {sandbox}"), format!("Ran a command in {sandbox}")),
            }
        }
        "list_templates" => verb("Listing", "Listed", "templates"),
        "launch_template" => {
            let what = arg("name").or_else(|| arg("template")).unwrap_or_else(|| "a template".into());
            pair(format!("Launching {what}"), format!("Launched {what}"))
        }
        "list_remote_engines" => verb("Listing", "Listed", "remote engines"),
        "list_models" => verb("Listing", "Listed", "the model servers on this computer"),
        "pull_model" => {
            let model = arg("model").unwrap_or_else(|| "a model".into());
            let into = match arg("server").as_deref() {
                Some("model-runner") => " into Docker Model Runner",
                Some("ollama") => " into Ollama",
                _ => "",
            };
            verb("Pulling", "Pulled", &format!("{model}{into}"))
        }
        "test_remote_engine" => {
            let engine = arg("engine").unwrap_or_else(|| "a remote engine".into());
            verb("Testing", "Tested", &format!("the connection to {engine}"))
        }
        "glance_engines" => verb("Reading", "Read", "every engine"),
        "find_on_engines" => {
            let text = arg("text").unwrap_or_else(|| "a name".into());
            verb("Looking for", "Looked for", &format!("{text} on every engine"))
        }
        "get_resource_saver" => verb("Checking", "Checked", "when the engine rests"),
        "rest_engine" => verb("Resting", "Rested", "the engine"),
        "list_machines" => verb("Listing", "Listed", "Linux machines"),
        "machine_action" => {
            let machine = arg("machine").unwrap_or_else(|| "a machine".into());
            match arg("action").as_deref() {
                Some("start") => verb("Starting", "Started", &machine),
                Some("stop") => verb("Stopping", "Stopped", &machine),
                _ => verb("Taking a snapshot of", "Took a snapshot of", &machine),
            }
        }
        "list_containers" => match arg("app") {
            Some(a) => verb("Listing", "Listed", &format!("{a}'s containers")),
            None => verb("Listing", "Listed", "containers"),
        },
        "list_images" => verb("Listing", "Listed", "images"),
        "list_volumes" => verb("Listing", "Listed", "volumes"),
        "list_networks" => verb("Listing", "Listed", "networks"),
        "list_endpoints" => match args.get("port").and_then(Value::as_u64) {
            Some(port) => verb("Checking", "Checked", &format!("port {port}")),
            None => verb("Listing", "Listed", "published ports"),
        },
        "inspect" => {
            let kind = arg("kind").unwrap_or_else(|| "object".into());
            let id = arg("id").unwrap_or_default();
            verb("Inspecting", "Inspected", format!("{kind} {id}").trim_end())
        }
        "get_logs" => {
            let from = scope.unwrap_or_else(|| "a container".into());
            let tail = args.get("tail").and_then(Value::as_u64).unwrap_or(100);
            pair(format!("Reading logs from {from}"), format!("Read the last {tail} lines of logs from {from}"))
        }
        "query_logs" => {
            let from = scope.unwrap_or_else(|| "a container".into());
            let query = arg("query").map_or_else(String::new, |q| format!(" for {q}"));
            pair(format!("Searching logs from {from}{query}"), format!("Searched logs from {from}{query}"))
        }
        "get_log_alerts" => verb("Reading", "Read", "the log alert rules"),
        "get_wsl_storage" => verb("Measuring", "Measured", "WSL's disks and memory"),
        "get_energy" => verb("Estimating", "Estimated", "the power engines and containers use"),
        "list_mcp_servers" => verb("Listing", "Listed", "the MCP servers in Quayside's gateway"),
        "search_mcp_registry" => match arg("query") {
            Some(q) => verb("Searching", "Searched", &format!("the MCP Registry for {q}")),
            None => verb("Searching", "Searched", "the MCP Registry"),
        },
        "check_image_allowed" => verb("Checking", "Checked", &format!("whether your organization allows {image}")),
        "list_test_sessions" => match arg("session") {
            Some(s) => verb("Reading", "Read", &format!("the test run {s}")),
            None => verb("Listing", "Listed", "test runs"),
        },
        "release_test_session" => verb("Releasing", "Released", &arg("session").map_or("a kept test run".into(), |s| format!("the test run {s}"))),
        "list_local_domains" => verb("Listing", "Listed", "the names that open containers"),
        "get_windows_engine" => verb("Checking", "Checked", "Windows containers' setup on this PC"),
        "check_windows_image" => {
            let image = arg("image").unwrap_or_else(|| "an image".into());
            verb("Checking", "Checked", &format!("whether {image} runs on this PC"))
        }
        "list_apps" => verb("Listing", "Listed", "apps"),
        "get_app" => pair(format!("Looking at {app}"), format!("Looked at {app}'s services and how they connect")),
        "get_app_notes" => verb("Reading", "Read", &format!("the notes saved about {app}")),
        "add_app_note" => pair(format!("Saving a note about {app}"), format!("Saved a note about {app}")),
        "get_preflight" => pair(format!("Checking {app}'s compose file"), format!("Checked {app}'s compose file against this PC")),
        "get_portability" => {
            // An engine's id, or a remote engine's name.
            let on = match arg("engine") {
                Some(e) => serde_json::from_value::<crate::engine::model::EngineKind>(Value::String(e.clone())).map_or(e, |k| k.display_name().to_string()),
                None => "each engine".into(),
            };
            verb("Checking", "Checked", &format!("how {} runs on {on}", scope.unwrap_or_else(|| "the app".into())))
        }
        "get_network_findings" => match scope {
            Some(s) => verb("Checking", "Checked", &format!("the network around {s}")),
            None => verb("Checking", "Checked", "the network"),
        },
        "get_proxy_status" => verb("Checking", "Checked", "the proxy, certificates and mirrors"),
        "list_scan_reports" => verb("Listing", "Listed", "scan reports"),
        "get_scan_report" => verb("Reading", "Read", &format!("the scan of {image}")),
        "get_container_stats" => match scope {
            Some(s) => verb("Measuring", "Measured", &format!("CPU and memory of {s}")),
            None => verb("Measuring", "Measured", "CPU and memory of running containers"),
        },
        "get_gpus" => verb("Checking", "Checked", "the GPUs"),
        "list_usb_devices" => verb("Listing", "Listed", "USB devices"),
        "attach_usb_device" | "detach_usb_device" => {
            let bus = arg("bus_id").map_or_else(|| "a USB device".into(), |b| format!("the USB device at {b}"));
            if name == "attach_usb_device" {
                pair(format!("Attaching {bus} to WSL"), format!("Attached {bus} to WSL"))
            } else {
                pair(format!("Detaching {bus} from WSL"), format!("Detached {bus} from WSL"))
            }
        }
        "list_builds" => verb("Listing", "Listed", "recent builds"),
        "get_build" => pair("Reading a build".into(), "Read a build's steps and log".into()),
        "list_app_files" => match arg("build") {
            Some(_) => verb("Listing", "Listed", "the build's files"),
            None => verb("Listing", "Listed", &format!("{app}'s files")),
        },
        "read_app_file" => verb("Reading", "Read", &path),
        "edit_app_file" => verb("Changing", "Changed", &path),
        "undo_app_file_edit" => verb("Undoing the change to", "Undid the change to", &path),
        "get_disk_usage" => pair("Measuring disk use".into(), "Measured disk use and what uses it".into()),
        "get_image_history" => verb("Reading", "Read", &format!("the layers of {image}")),
        "image_efficiency" => pair(format!("Checking how efficiently {image} is built"), format!("Checked how efficiently {image} is built")),
        "check_dockerfile" => verb("Checking", "Checked", &path),
        "get_image_readiness" => pair(format!("Checking whether {image} is ready to publish"), format!("Checked whether {image} is ready to publish")),
        "get_registry_manifest" => verb("Reading", "Read", &format!("{image} from its registry")),
        "get_image_packages" => verb("Reading", "Read", &format!("the packages in {image}")),
        "compare_images" => {
            let other = arg("other").unwrap_or_else(|| "another image".into());
            verb("Comparing", "Compared", &format!("{image} with {other}"))
        }
        "remove_image" => verb("Removing", "Removed", &image),
        "remove_volume" => {
            let volume = arg("volume").unwrap_or_else(|| "the volume".into());
            verb("Removing", "Removed", &format!("the volume {volume}"))
        }
        "list_save_points" => match arg("volume") {
            Some(v) => verb("Listing", "Listed", &format!("save points of {v}")),
            None => verb("Listing", "Listed", "save points"),
        },
        "take_save_point" => {
            let what = arg("volume").or_else(|| arg("app").map(|a| format!("{a}'s volumes"))).unwrap_or_else(|| "a volume".into());
            pair(format!("Taking a save point of {what}"), format!("Took a save point of {what}"))
        }
        "restore_save_point" => verb("Restoring", "Restored", "a save point"),
        "list_dev_containers" => verb("Listing", "Listed", "dev containers"),
        "rebuild_dev_container" => {
            let what = arg("dev_container")
                .map(|d| d.rsplit(['\\', '/']).find(|p| !p.is_empty()).unwrap_or(&d).to_string())
                .unwrap_or_else(|| "the dev container".into());
            verb("Rebuilding", "Rebuilt", &what)
        }
        "prune_build_cache" => verb("Clearing", "Cleared", "the build cache"),
        "rebuild_image" => pair("Building the image again".into(), "Built the image again".into()),
        "list_bake_targets" => verb("Reading", "Read", "the Bake file's targets"),
        "bake_targets" => {
            let targets: Vec<&str> =
                args.get("targets").and_then(Value::as_array).map(|t| t.iter().filter_map(Value::as_str).take(4).collect()).unwrap_or_default();
            let what = if targets.is_empty() { "the default group".to_string() } else { targets.join(", ") };
            verb("Baking", "Baked", &what)
        }
        "start_container" => verb("Starting", "Started", &container),
        "stop_container" => verb("Stopping", "Stopped", &container),
        "restart_container" => verb("Restarting", "Restarted", &container),
        "remove_container" => verb("Removing", "Removed", &container),
        "rename_container" => {
            let name = arg("name").unwrap_or_else(|| "a new name".into());
            pair(format!("Renaming {container} to {name}"), format!("Renamed {container} to {name}"))
        }
        "commit_container" => pair(format!("Saving {container} as the image {image}"), format!("Saved {container} as the image {image}")),
        "list_pods" => verb("Listing", "Listed", "pods"),
        "list_secrets" => verb("Listing", "Listed", "secrets"),
        "generate_kube" => pair("Writing Kubernetes YAML".into(), "Wrote Kubernetes YAML".into()),
        "play_kube" => pair("Playing Kubernetes YAML".into(), "Played Kubernetes YAML".into()),
        "pod_action" => {
            let pod = arg("pod").unwrap_or_else(|| "a pod".into());
            match arg("action").as_deref() {
                Some("start") => verb("Starting", "Started", &format!("the pod {pod}")),
                Some("stop") => verb("Stopping", "Stopped", &format!("the pod {pod}")),
                _ => verb("Restarting", "Restarted", &format!("the pod {pod}")),
            }
        }
        "pull_image" => verb("Pulling", "Pulled", &image),
        // A path rather than an app: the stack of the git worktree it's in.
        "start_app" | "get_stack" => {
            let worktree = args.get(if name == "start_app" { "app" } else { "path" }).and_then(Value::as_str).filter(|p| p.contains(['\\', '/'])).map(|p| {
                let mut parts = p.rsplit(['\\', '/']).filter(|s| !s.is_empty());
                let last = parts.next().unwrap_or(p);
                let folder = if last.ends_with(".yaml") || last.ends_with(".yml") { parts.next().unwrap_or(last) } else { last };
                folder.chars().take(80).collect::<String>()
            });
            match (name, worktree) {
                ("start_app", None) => verb("Starting", "Started", &app),
                ("start_app", Some(w)) => verb("Starting", "Started", &format!("the stack for {w}")),
                (_, w) => verb("Looking up", "Looked up", &format!("the stack for {}", w.as_deref().unwrap_or("the worktree"))),
            }
        }
        "apply_app_changes" => verb("Applying changes to", "Applied changes to", &app),
        "stop_app" => verb("Stopping", "Stopped", &app),
        "restart_app" => verb("Restarting", "Restarted", &app),
        "remove_app" => verb("Removing", "Removed", &app),
        "restart_service" => verb("Restarting", "Restarted", &format!("{service} in {app}")),
        "scale_workload" => {
            let workload = arg("workload").unwrap_or_else(|| "a workload".into());
            let replicas = args.get("replicas").and_then(Value::as_u64).map(|r| format!(" to {r}")).unwrap_or_default();
            verb("Scaling", "Scaled", &format!("{workload} in {app}{replicas}"))
        }
        "rebuild_service" => verb("Rebuilding", "Rebuilt", &format!("{service} in {app}")),
        "run_network_trace" => {
            let (from, to) = (arg("from").unwrap_or_else(|| "a container".into()), arg("to").unwrap_or_else(|| "its target".into()));
            pair(format!("Tracing a request from {from} to {to}"), format!("Ran a trace from {from} to {to}"))
        }
        "run_network_doctor" => {
            let from = arg("from").unwrap_or_else(|| "a new container".into());
            let to = arg("to").unwrap_or_else(|| crate::netdiag::doctor::checks::DEFAULT_TARGET.into());
            pair(format!("Checking the way out from {from} to {to}"), format!("Checked the way out from {from} to {to}"))
        }
        "create_network" => {
            let network = arg("name").unwrap_or_else(|| "a network".into());
            verb("Creating", "Created", &format!("the network {network}"))
        }
        "scan_image" => verb("Scanning", "Scanned", &image),
        "helm_list" => match arg("namespace") {
            Some(ns) => verb("Listing", "Listed", &format!("Helm releases in {ns}")),
            None => verb("Listing", "Listed", "Helm releases"),
        },
        "helm_history" | "helm_upgrade" | "helm_rollback" => {
            let release = arg("release").unwrap_or_else(|| "the release".into());
            match name {
                "helm_history" => verb("Reading", "Read", &format!("the history of {release}")),
                "helm_upgrade" => {
                    let to = arg("version").map(|v| format!(" to {v}")).unwrap_or_default();
                    verb("Upgrading", "Upgraded", &format!("{release}{to}"))
                }
                _ => {
                    let to = args.get("revision").and_then(Value::as_u64).map(|r| format!(" to revision {r}")).unwrap_or_default();
                    verb("Rolling back", "Rolled back", &format!("{release}{to}"))
                }
            }
        }
        "get_metrics" => match arg("namespace") {
            Some(ns) => verb("Measuring", "Measured", &format!("CPU and memory of pods in {ns}")),
            None => verb("Measuring", "Measured", "CPU and memory of the cluster's nodes and pods"),
        },
        "check_image_updates" => match args.get("images").and_then(Value::as_array).map(Vec::len) {
            Some(1) => verb("Checking", "Checked", &format!("{} for an update", args["images"][0].as_str().unwrap_or("the image"))),
            Some(n) if n > 1 => verb("Checking", "Checked", &format!("{n} images for updates")),
            _ => verb("Checking", "Checked", "images for updates"),
        },
        "get_image_update" => verb("Reading", "Read", &format!("what updating {image} changes")),
        "update_image" => verb("Updating", "Updated", &image),
        "convert_to_kubernetes" => verb("Converting", "Converted", &format!("{app} to Kubernetes objects")),
        "deploy_to_kubernetes" => verb("Deploying", "Deployed", "an app to Kubernetes"),
        other => pair(format!("Running {other}"), format!("Ran {other}")),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;

    /// The app minus the window: an engine whose CLI doesn't exist.
    #[derive(Default)]
    struct FakeHost {
        jobs: Mutex<Vec<JobEvent>>,
    }

    impl Host for FakeHost {
        fn active(&self) -> Option<EngineKind> {
            Some(EngineKind::Wslc)
        }
        fn backend(&self) -> EngineResult<Backend> {
            Ok(Backend { kind: EngineKind::Wslc, exe: std::env::temp_dir().join("quayside-no-such-engine").join("wslc.exe"), prefix: Vec::new() })
        }
        fn data_dir(&self) -> std::path::PathBuf {
            std::env::temp_dir().join("quayside-agent-test")
        }
        fn start_job(&self, _id: &str) -> EngineResult<CancellationToken> {
            Ok(CancellationToken::new())
        }
        fn finish_job(&self, _id: &str) {}
        fn job_live(&self, _id: &str) -> bool {
            false
        }
        fn job(&self, event: JobEvent) {
            self.jobs.lock_safe().push(event);
        }
        fn ask(&self, _session: u64, _prompt: Prompt) -> (Prompt, oneshot::Receiver<Decision>) {
            unreachable!("the assistant asks in its panel, never through the MCP dialog")
        }
        fn withdraw(&self, _id: u64) {}
        /// The strictest saved policy for MCP agents: the assistant still asks, and nothing is refused.
        fn policy(&self, _scope: &str) -> crate::mcp::policy::Level {
            crate::mcp::policy::Level::ReadOnly
        }
        fn app_action(&self, _engine: EngineKind, _op: &AppOp, _stage: AppStage) {}
    }

    fn runner() -> (Arc<Runner>, Arc<FakeHost>, mpsc::UnboundedReceiver<AssistEvent>) {
        let host = Arc::new(FakeHost::default());
        let runner = Runner::new(host.clone());
        let (tx, rx) = mpsc::unbounded_channel();
        runner.begin_turn(Arc::new(move |e| {
            let _ = tx.send(e);
        }));
        (runner, host, rx)
    }

    /// Waits for the approval card a call opens.
    async fn card(events: &mut mpsc::UnboundedReceiver<AssistEvent>) -> (u64, Prompt) {
        loop {
            match tokio::time::timeout(Duration::from_secs(10), events.recv()).await.expect("a card appears").unwrap() {
                AssistEvent::Approval { step, prompt } => return (step, prompt),
                _ => continue,
            }
        }
    }

    fn last_step(events: &mut mpsc::UnboundedReceiver<AssistEvent>) -> Step {
        let mut last = None;
        while let Ok(e) = events.try_recv() {
            if let AssistEvent::Step { step } = e {
                last = Some(step);
            }
        }
        last.expect("a step")
    }

    #[test]
    fn every_quayside_tool_is_offered_with_its_handler_and_schema() {
        let (runner, _, _) = runner();
        let offered = runner.tools();
        // A Labs feature's tools are offered only while it's on, so this counts what's open now.
        let open: Vec<_> = tools::SPECS.iter().filter(|s| tools::open(s.name)).collect();
        assert_eq!(offered.len(), open.len());
        for (tool, spec) in offered.iter().zip(&open) {
            assert_eq!(tool.name, spec.name);
            assert!(tool.handler().is_some(), "{} runs in Quayside", spec.name);
            assert!(tool.skip_permission, "{} asks the user itself", spec.name);
            assert_eq!(tool.defer, Some(if tools::CORE_TOOLS.contains(&spec.name) { DeferMode::Never } else { DeferMode::Auto }), "{}", spec.name);
            assert_eq!(tool.idempotent, spec.effect == Effect::Read, "{}", spec.name);
            assert_eq!(tool.parameters.get("additionalProperties"), Some(&json!(false)), "{}", spec.name);
        }
        let plan = super::super::provider::plan(&super::super::AiSettings { provider: super::super::ProviderKind::Copilot, ..Default::default() }, None, None).unwrap();
        let o = super::super::provider::session_options(&plan, "sys", std::path::PathBuf::from("home"), offered);
        let mut names: Vec<&str> = open.iter().map(|s| s.name).collect();
        names.push("tool_search_tool");
        assert_eq!(
            o.tools.available_tools.as_ref().map(|v| v.iter().map(String::as_str).collect::<Vec<_>>()),
            Some(names),
            "only Quayside's tools and tool search"
        );
        assert_eq!(o.tools.definitions.as_ref().map(Vec::len), Some(open.len()));
        assert_eq!(o.tools.search.as_ref().and_then(|s| s.enabled), Some(true), "Copilot defers all but the core tools");

        let local = super::super::AiSettings { provider: super::super::ProviderKind::Local, local_model: "m".into(), ..Default::default() };
        let plan = super::super::provider::plan(&local, None, None).unwrap();
        let o = super::super::provider::session_options(&plan, "sys", std::path::PathBuf::from("home"), runner.tools());
        assert_eq!(o.tools.search.as_ref().and_then(|s| s.enabled), Some(false), "other providers keep every tool loaded");
        assert!(o.tools.definitions.unwrap().iter().all(|t| t.defer == Some(DeferMode::Never)));
        assert!(!o.tools.available_tools.unwrap().iter().any(|t| t == "tool_search_tool"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn every_tool_in_the_catalog_has_a_handler() {
        let (runner, _, _events) = runner();
        for spec in tools::SPECS {
            // A fresh budget each time; unknown arguments stop every real tool before it does anything.
            runner.begin_turn(Arc::new(|_: AssistEvent| {}));
            let (text, ok) = runner.call(spec.name, json!({ "not_an_argument": true })).await;
            // A Labs feature that's off refuses first, whatever the arguments: turn it on in Labs, or,
            // on a system it doesn't run on, why it can't.
            let expected = match tools::feature_of(spec.name).filter(|_| !tools::open(spec.name)) {
                Some(feature) => crate::features::refusal(feature),
                None => "aren't valid".to_string(),
            };
            assert!(!ok && text.contains(&expected), "{}: {text}", spec.name);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reads_run_at_once_without_a_card() {
        let (runner, _, mut events) = runner();
        let (text, ok) = runner.call("list_scan_reports", json!({})).await;
        assert!(ok, "{text}");
        let step = last_step(&mut events);
        assert_eq!((step.status, step.effect, step.title.as_str()), (StepStatus::Done, "read", "Listed scan reports"));
        assert!(step.evidence.is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn background_diagnoses_only_read_and_never_open_a_card() {
        let ran = Arc::new(Mutex::new(Vec::<String>::new()));
        let script: Script = Arc::new({
            let ran = ran.clone();
            move |name, _| {
                ran.lock_safe().push(name.to_string());
                ("[]".into(), true)
            }
        });
        let runner = Runner::scripted(Arc::new(FakeHost::default()), script);
        runner.read_only.store(true, Ordering::SeqCst);
        let (tx, mut events) = mpsc::unbounded_channel();
        runner.begin_turn(Arc::new(move |e| {
            let _ = tx.send(e);
        }));

        let (text, ok) = runner.call("restart_container", json!({ "container": "api" })).await;
        assert!(!ok && text == BACKGROUND_REFUSAL, "{text}");
        let refused = last_step(&mut events);
        assert_eq!((refused.status, refused.effect), (StepStatus::Denied, "change"));
        assert!(!runner.call("show_in_quayside", json!({ "page": "ai" })).await.1, "no page opens in a window nobody is looking at");
        assert!(ran.lock_safe().is_empty(), "nothing ran");
        assert!(!runner.busy());

        let (_, ok) = runner.call("list_containers", json!({})).await;
        assert!(ok);
        assert_eq!(*ran.lock_safe(), ["list_containers"], "reads still run");
        assert_eq!(last_step(&mut events).status, StepStatus::Done);

        let prompt = Prompt {
            id: 0,
            client: CLIENT.into(),
            tool: "get_registry_manifest".into(),
            title: "Read from registry.example?".into(),
            detail: String::new(),
            destructive: false,
            engine: EngineKind::Wslc,
            expires_ms: u64::MAX,
            more_time_left: 0,
            diff: None,
            files: Vec::new(),
            host: Vec::new(),
            server: None,
        };
        let (_, answer) = runner.host.ask(1, prompt);
        assert_eq!(answer.await.ok(), Some(Decision::Deny), "a read that would ask is told no at once");
        while let Ok(e) = events.try_recv() {
            assert!(!matches!(e, AssistEvent::Approval { .. }), "no card opened");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn actions_wait_for_approve_in_the_panel() {
        let (runner, host, mut events) = runner();
        let call = tokio::spawn({
            let runner = runner.clone();
            async move { runner.call("pull_image", json!({ "reference": "alpine:3.20" })).await }
        });
        let (step, prompt) = card(&mut events).await;
        assert_eq!(prompt.title, "Pull alpine:3.20?");
        assert!(prompt.detail.contains("WSL Containers") && prompt.client == CLIENT);
        assert!(runner.busy(), "the answer's clocks wait while the card is open");
        assert!(host.jobs.lock_safe().is_empty(), "nothing runs before Approve");
        runner.approvals().decide(prompt.id, true).unwrap();
        let (text, ok) = call.await.unwrap();
        assert!(!ok, "approved, then the missing engine CLI fails it: {text}");
        assert!(matches!(host.jobs.lock_safe().first(), Some(JobEvent::Started { client, .. }) if client == CLIENT), "it ran as an Activity job");
        let done = last_step(&mut events);
        assert_eq!((done.id, done.status, done.effect), (step, StepStatus::Failed, "change"));
        assert!(!runner.busy());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deny_tells_the_model_no_and_nothing_runs() {
        let (runner, host, mut events) = runner();
        let call = tokio::spawn({
            let runner = runner.clone();
            async move { runner.call("pull_image", json!({ "reference": "nginx:1.27" })).await }
        });
        let (_, prompt) = card(&mut events).await;
        runner.approvals().decide(prompt.id, false).unwrap();
        let (text, ok) = call.await.unwrap();
        assert!(!ok && text.contains("declined"), "{text}");
        assert_eq!(last_step(&mut events).status, StepStatus::Denied);
        assert!(host.jobs.lock_safe().is_empty(), "nothing ran");
        assert_eq!(runner.approvals().decide(prompt.id, true), Err(RespondError::Unknown), "answered once only");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_withdraws_open_cards_and_denies_their_calls() {
        let (runner, host, mut events) = runner();
        let call = tokio::spawn({
            let runner = runner.clone();
            async move { runner.call("pull_image", json!({ "reference": "redis:7" })).await }
        });
        let (_, prompt) = card(&mut events).await;
        runner.end_turn();
        let (text, ok) = call.await.unwrap();
        assert!(!ok && text.contains("declined"), "{text}");
        assert!(host.jobs.lock_safe().is_empty());
        assert_eq!(runner.approvals().decide(prompt.id, true), Err(RespondError::Unknown), "a withdrawn card can't be approved later");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_question_gets_a_step_budget() {
        let (runner, _, mut events) = runner();
        for _ in 0..MAX_STEPS {
            runner.call("list_scan_reports", json!({})).await;
        }
        let (text, ok) = runner.call("list_scan_reports", json!({})).await;
        assert!(!ok && text.contains("Answer now"), "{text}");
        let mut limits = 0;
        while let Ok(e) = events.try_recv() {
            limits += usize::from(matches!(e, AssistEvent::Limit { .. }));
        }
        assert_eq!(limits, 1);
        assert_eq!(runner.steps(), MAX_STEPS);
        runner.begin_turn(Arc::new(|_| {}));
        assert!(runner.call("list_scan_reports", json!({})).await.1, "a follow-up starts a fresh budget");
    }

    #[test]
    fn tool_results_are_redacted_for_the_model_and_cut_to_size() {
        let (text, hidden) = for_model("get_logs", r#"{"lines":["auth with ghp_abcdefghijklmnopqrstuvwxyz0123 ok","DB_PASSWORD=hunter2"]}"#);
        assert!(!text.contains("ghp_abc") && !text.contains("hunter2"), "{text}");
        assert_eq!(hidden, 2);
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
        if home.len() > 3 {
            let path = format!("{home}\\src\\shop\\compose.yaml");
            assert!(!for_model("list_apps", &path).0.contains(&home), "paths name no user");
            assert!(for_model("read_app_file", &path).0.contains(&home), "file text stays as written so edits match");
        }
        let (long, _) = for_model("get_logs", &"x".repeat(MAX_RESULT * 2));
        assert!(long.len() < MAX_RESULT + 200 && long.ends_with("one container.)"));
    }

    #[test]
    fn steps_read_as_plain_words() {
        assert_eq!(describe("get_logs", &json!({ "container": "api", "tail": 200 })).1, "Read the last 200 lines of logs from api");
        assert_eq!(describe("query_logs", &json!({ "app": "shop", "query": "level>=error" })).1, "Searched logs from shop for level>=error");
        assert_eq!(describe("run_network_trace", &json!({ "from": "web", "to": "db" })).1, "Ran a trace from web to db");
        assert_eq!(describe("edit_app_file", &json!({ "app": "shop", "path": "compose.yaml" })), ("Changing compose.yaml".into(), "Changed compose.yaml".into()));
        assert_eq!(describe("rebuild_service", &json!({ "app": "shop", "service": "api" })).0, "Rebuilding api in shop");
        assert_eq!(describe("remove_volume", &json!({ "volume": "pgdata" })).1, "Removed the volume pgdata");
        assert_eq!(describe("get_image_history", &json!({ "image": "shop-api:1.2" })).1, "Read the layers of shop-api:1.2");
        assert_eq!(describe("list_app_files", &json!({ "build": "b-1" })).1, "Listed the build's files");
        assert_eq!(describe("list_endpoints", &json!({ "port": 5432 })).1, "Checked port 5432");
        assert_eq!(describe("launch_template", &json!({ "template": "postgres", "name": "orders-db" })).1, "Launched orders-db");
        assert_eq!(describe("propose_container_files", &json!({ "folder": "C:\\src\\shop\\" })).1, "Drafted container files for shop");
        assert_eq!(describe("create_network", &json!({ "name": "payments" })).0, "Creating the network payments");
        assert_eq!(describe("helm_rollback", &json!({ "release": "redis", "namespace": "shop", "revision": 2 })).1, "Rolled back redis to revision 2");
        assert_eq!(describe("check_image_updates", &json!({ "images": ["postgres:17"] })).1, "Checked postgres:17 for an update");
        assert_eq!(describe("update_image", &json!({ "image": "postgres:17" })).0, "Updating postgres:17");
        assert_eq!(describe("get_portability", &json!({ "app": "shop", "engine": "wslc" })).1, "Checked how shop runs on WSL Containers");
        assert_eq!(
            describe("get_portability", &json!({ "app": "shop", "engine": "build-box" })).1,
            "Checked how shop runs on build-box",
            "a remote engine by its name"
        );
        assert_eq!(describe("convert_to_kubernetes", &json!({ "app": "shop", "context": "quayside" })).1, "Converted shop to Kubernetes objects");
        assert_eq!(describe("pull_model", &json!({ "model": "llama3.2:1b", "server": "ollama" })).1, "Pulled llama3.2:1b into Ollama");
        assert_eq!(describe("expose_port", &json!({ "sandbox": "claude-shop", "port": 5173 })).1, "Opened port 5173 of claude-shop");
        assert_eq!(describe("get_flight_record", &json!({ "sandbox": "claude-shop" })).1, "Read what happened in claude-shop");
        assert_eq!(describe("find_on_engines", &json!({ "text": "postgres" })).1, "Looked for postgres on every engine");
        assert_eq!(describe("start_app", &json!({ "app": "shop" })).1, "Started shop");
        assert_eq!(describe("start_app", &json!({ "app": "C:\\src\\shop-wt\\feature-cart\\compose.yaml" })).1, "Started the stack for feature-cart");
        assert_eq!(describe("get_stack", &json!({ "path": "/home/dev/shop-wt/feature-cart/" })).0, "Looking up the stack for feature-cart");
        assert_eq!(
            describe("attach_usb_device", &json!({ "bus_id": "2-1" })),
            ("Attaching the USB device at 2-1 to WSL".into(), "Attached the USB device at 2-1 to WSL".into())
        );
        assert_eq!(describe("search_mcp_registry", &json!({ "query": "postgres" })).1, "Searched the MCP Registry for postgres");
        for spec in tools::SPECS {
            let (doing, done) = describe(spec.name, &json!({}));
            assert!(!doing.starts_with("Running ") && !done.is_empty(), "{} has words", spec.name);
        }
    }
}
