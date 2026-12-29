//! Runs an agent's call to an extension's tool in the extension's page. The window keeps a hidden
//! frame of the page for its tools and palette commands; the call goes to it as an event, and the
//! page's answer comes back through the bridge as `tools.result`, which only that extension can give.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

use super::bridge::CallError;
use crate::{locks::LockExt, mcp::tools::extensions::ToolCall};

/// Sent to the window with a call for an extension's page to run.
pub const EVENT_TOOL: &str = "qext://tool";
/// How long a page has to answer: loading it, then running the tool.
pub const TIMEOUT: Duration = Duration::from_secs(60);
/// The most an answer may hold.
const MAX_ANSWER: usize = 256 << 10;

type Answer = Result<Value, String>;
/// Calls waiting for an answer, by id: the extension each went to, and where its answer goes.
type Pending = HashMap<String, (String, oneshot::Sender<Answer>)>;

static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Default::default);

/// Waits for a call's answer, forgetting it when nobody answers in time.
pub async fn wait(call: &str, answer: oneshot::Receiver<Answer>, timeout: Duration, extension: &str) -> Answer {
    match tokio::time::timeout(timeout, answer).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(format!("The {extension} extension's page closed before it answered.")),
        Err(_) => {
            PENDING.lock_safe().remove(call);
            Err(format!(
                "The {extension} extension didn't answer within {} seconds. Quayside's window runs its tools; check that Quayside is open.",
                timeout.as_secs()
            ))
        }
    }
}

/// Opens a call: an id for it, and where its answer arrives.
pub fn open(extension: &str) -> (String, oneshot::Receiver<Answer>) {
    let call = format!("{:016x}", crate::telemetry::random_u64());
    let (tx, rx) = oneshot::channel();
    PENDING.lock_safe().insert(call.clone(), (extension.to_string(), tx));
    (call, rx)
}

pub async fn run(app: &AppHandle, call: ToolCall) -> Answer {
    let (id, answer) = open(&call.extension);
    let event = json!({ "call": id, "extension": call.extension, "tool": call.tool, "args": call.args, "client": call.client });
    if let Err(e) = app.emit(EVENT_TOOL, event) {
        PENDING.lock_safe().remove(&id);
        return Err(format!("Quayside couldn't reach its window: {e}"));
    }
    wait(&id, answer, TIMEOUT, &call.extension).await
}

/// The page's answer to a call. Only the extension the call went to can answer it.
pub fn resolve(extension: &str, call: &str, result: Answer) -> Result<(), CallError> {
    let mut pending = PENDING.lock_safe();
    match pending.get(call) {
        Some((owner, _)) if owner == extension => {}
        Some(_) => return Err(CallError::new("origin", "That tool call went to another extension.")),
        None => return Err(CallError::invalid_call()),
    }
    let Some((_, tx)) = pending.remove(call) else { return Err(CallError::invalid_call()) };
    let result = result.and_then(|value| {
        let size = value.to_string().len();
        if size > MAX_ANSWER {
            Err(format!("The extension answered with {} KB; the most an answer may be is {} KB.", size >> 10, MAX_ANSWER >> 10))
        } else {
            Ok(value)
        }
    });
    let _ = tx.send(result);
    Ok(())
}

impl CallError {
    fn invalid_call() -> Self {
        CallError::new("invalid", "No tool call is waiting with that id: it may have timed out.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_extension_a_call_went_to_can_answer_it() {
        let (call, answer) = open("hello");
        assert_eq!(resolve("log-lens", &call, Ok(json!(1))).unwrap_err().code, "origin");
        resolve("hello", &call, Ok(json!({ "running": 3 }))).unwrap();
        assert_eq!(wait(&call, answer, Duration::from_secs(1), "Hello").await.unwrap(), json!({ "running": 3 }));
        assert_eq!(resolve("hello", &call, Ok(json!(1))).unwrap_err().code, "invalid", "a call is answered once");
    }

    #[tokio::test]
    async fn a_call_nobody_answers_times_out_and_is_forgotten() {
        let (call, answer) = open("hello");
        let error = wait(&call, answer, Duration::from_millis(20), "Hello").await.unwrap_err();
        assert!(error.contains("didn't answer within 0 seconds"), "{error}");
        assert_eq!(resolve("hello", &call, Ok(json!(1))).unwrap_err().code, "invalid");
    }

    #[tokio::test]
    async fn large_answers_and_failures_reach_the_agent_as_errors() {
        let (call, answer) = open("hello");
        resolve("hello", &call, Ok(json!("x".repeat(MAX_ANSWER + 1)))).unwrap();
        assert!(wait(&call, answer, Duration::from_secs(1), "Hello").await.unwrap_err().contains("the most an answer may be is 256 KB"));
        let (call, answer) = open("hello");
        resolve("hello", &call, Err("no such row".into())).unwrap();
        assert_eq!(wait(&call, answer, Duration::from_secs(1), "Hello").await.unwrap_err(), "no such row");
    }
}
