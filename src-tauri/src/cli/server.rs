//! The app's end of the command line: the control channel, open while Quayside runs. Only the
//! signed-in user can connect (`mcp/pipe.rs`), each connection carries one request, and each
//! request runs inside a trace scope, so the engine commands it causes show under it in
//! Diagnostics.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, OnceLock},
    time::Duration,
};

use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

use super::{Command, Failure, commands, protocol};
use crate::{
    engine::{Backend, error::EngineError, model::EngineKind},
    mcp::pipe,
    state::AppState,
    telemetry::{self, Call, CallKind, Outcome},
};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
pub type Handler = fn(Request) -> BoxFuture<Result<Value, Failure>>;

/// One method a command asks the app for.
pub struct Method {
    pub name: &'static str,
    pub handler: Handler,
}

/// A connection that sends nothing for this long is closed.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections served at once; more wait until one finishes.
const MAX_CONNECTIONS: usize = 32;
/// Notes queued for a client that isn't reading before its request is stopped.
const NOTE_QUEUE: usize = 1024;

/// Notes sent to the client ahead of the answer.
#[derive(Clone)]
pub struct Notes(mpsc::Sender<Value>);

impl Notes {
    /// Queues a note. False once the client has gone or stopped reading: the request should end.
    pub fn send(&self, value: Value) -> bool {
        self.0.try_send(value).is_ok()
    }
}

/// One request, as a method's handler gets it.
pub struct Request {
    pub app: AppHandle,
    pub params: Value,
    pub notes: Notes,
    /// Cancelled when the client hangs up, which is how Ctrl+C reaches the app.
    pub cancel: CancellationToken,
}

/// A job a request started (`Request::job`). Its id goes to the app's command; dropping it, once
/// the command is done, stops watching for the client to hang up.
pub struct Job {
    pub id: String,
    watch: tauri::async_runtime::JoinHandle<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

impl Request {
    pub fn params<T: DeserializeOwned>(&self) -> Result<T, Failure> {
        serde_json::from_value(self.params.clone()).map_err(|e| Failure::usage(format!("Quayside couldn't read what the command line sent: {e}")))
    }

    pub fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    /// A job for one of the app's own commands to run, as the window runs it in Activity. Hanging
    /// up, which is how Ctrl+C reaches the app, cancels it as Cancel in Activity would.
    pub fn job(&self, what: &str) -> Job {
        let id = format!("cli-{what}-{:016x}", telemetry::random_u64());
        let (app, cancel, job) = (self.app.clone(), self.cancel.clone(), id.clone());
        let watch = tauri::async_runtime::spawn(async move {
            cancel.cancelled().await;
            // The command may not have started its job yet; it's cancelled as soon as it has.
            while !app.state::<AppState>().cancel_job(&job) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        Job { id, watch }
    }

    /// A channel one of the app's commands reports on, as it reports to the window: each message
    /// goes to the client as the note `{ key: message }`.
    pub fn channel<T>(&self, key: &'static str) -> tauri::ipc::Channel<T> {
        self.channel_seeing(key, |_| {})
    }

    /// `channel`, handing each message to `seen` too, such as to keep the last one.
    pub fn channel_seeing<T>(&self, key: &'static str, seen: impl Fn(&Value) + Send + Sync + 'static) -> tauri::ipc::Channel<T> {
        let notes = self.notes.clone();
        tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body
                && let Ok(message) = serde_json::from_str::<Value>(&text)
            {
                seen(&message);
                notes.send(serde_json::json!({ key: message }));
            }
            Ok(())
        })
    }

    /// The active engine. When the window hasn't picked one yet, as when the command line just
    /// started Quayside, this picks it the way the window does at startup: the saved choice if it's
    /// ready, or the only ready engine.
    pub async fn engine(&self) -> Result<(EngineKind, Backend), Failure> {
        if self.state().active().is_none() {
            let picked = crate::commands::engines_bootstrap(self.app.clone(), self.state(), telemetry::Caller::current()).await?;
            if picked.active.is_none() {
                let saved = self.state().saved_engine().and_then(|kind| picked.engines.iter().find(|e| e.kind == kind));
                return Err(match saved {
                    Some(engine) => Failure::from(EngineError::NotReady { engine: engine.display_name.into(), detail: engine.state.summary() })
                        .with_hint("Start it, then try again, or pick another with quayside engine use <engine>."),
                    None => EngineError::NoEngine.into(),
                });
            }
        }
        let kind = self.state().active().ok_or(EngineError::NoEngine)?.kind;
        Ok((kind, self.state().backend_for(kind)?))
    }
}

fn collect(command: &'static Command, into: &mut HashMap<&'static str, &'static Method>) {
    for method in command.methods {
        into.insert(method.name, method);
    }
    for sub in command.subcommands {
        collect(sub, into);
    }
}

/// Every method the commands ask for, by name.
pub fn methods() -> &'static HashMap<&'static str, &'static Method> {
    static METHODS: OnceLock<HashMap<&'static str, &'static Method>> = OnceLock::new();
    METHODS.get_or_init(|| {
        let mut map = HashMap::new();
        for command in commands::ALL {
            collect(command, &mut map);
        }
        map
    })
}

/// Opens the control channel. It stays open until Quayside quits.
pub fn setup(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let address = match pipe::control_address() {
            Ok(address) => address,
            Err(e) => return telemetry::warn("CLI · listen", "", &format!("Quayside couldn't work out where its command line connects: {e}")),
        };
        let mut listener = match pipe::Listener::bind_named(&address).await {
            Ok(listener) => listener,
            Err(e) => return telemetry::warn("CLI · listen", &address, &format!("Quayside couldn't open its command line channel: {e}")),
        };
        let open = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
        loop {
            let stream = match listener.accept().await {
                Ok(Some(stream)) => stream,
                Ok(None) => continue,
                Err(e) => return telemetry::warn("CLI · listen", &address, &format!("Quayside's command line channel stopped taking connections: {e}")),
            };
            let Ok(permit) = open.clone().acquire_owned().await else { return };
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                serve(app, stream).await;
                drop(permit);
            });
        }
    });
}

async fn serve(app: AppHandle, stream: pipe::ServerStream) {
    let scope = telemetry::Scope::begin();
    let served = scope
        .run(serve_one(stream, env!("CARGO_PKG_VERSION"), |method, params, notes, cancel| {
            let found = methods().get(method)?;
            let wakes = wakes_the_engine(method);
            let work = (found.handler)(Request { app, params, notes, cancel });
            Some(Box::pin(async move {
                if wakes {
                    crate::saver::wake_for(crate::saver::Waker::CommandLine, Duration::from_secs(60)).await.map_err(|why| Failure::new("notReady", why))?;
                }
                work.await
            }) as BoxFuture<Result<Value, Failure>>)
        }))
        .await;
    if let Some(served) = served {
        record(&scope, served);
    }
}

/// Whether a method reaches the engine, so one Resource saver rested wakes first. These report on
/// it, change Quayside's own settings, or rest and wake it themselves.
fn wakes_the_engine(method: &str) -> bool {
    !(matches!(method, "status" | "engines.list" | "engine.use" | "engine.rest" | "engine.wake" | "update.check" | "diagnose")
        || method.starts_with("features."))
}

/// What one connection asked and what it got.
pub struct Served {
    pub method: String,
    pub params: Value,
    pub result: Result<Value, Failure>,
    /// The client hung up before the answer.
    pub gone: bool,
}

/// One request as the call log shows it, with anything secret-looking masked.
fn record(scope: &telemetry::Scope, served: Served) {
    let shown: String = shown(&served.params).chars().take(300).collect();
    let outcome = match &served.result {
        _ if served.gone => Outcome::Cancelled,
        Ok(_) => Outcome::Ok,
        Err(failure) if failure.code == "declined" => Outcome::Rejected,
        Err(failure) if matches!(failure.code.as_str(), "cancelled" | "interrupted") => Outcome::Cancelled,
        Err(_) => Outcome::Error,
    };
    scope.record(Call {
        id: 0,
        at: scope.started.0,
        kind: CallKind::Ipc,
        operation: format!("CLI · {}", served.method),
        detail: format!("{} {shown}", served.method),
        duration_ms: scope.started.1.elapsed().as_millis() as u64,
        outcome,
        status: None,
        error: served.result.as_ref().err().map(|f| f.message.chars().take(300).collect()),
        output: None,
        trace: None,
        background: false,
    });
}

/// A request's parameters for the call log. They're masked value by value, as MCP results are:
/// on one line of JSON, the words of a command such as `sandbox exec`'s (`--password S3cret`,
/// `-pS3cret`) are quoted and run together, and slip past masking by words.
fn shown(params: &Value) -> String {
    let mut params = params.clone();
    crate::mcp::redact::json(&mut params);
    crate::mcp::redact::line(&params.to_string())
}

/// One line of at most `max` bytes, without its end; `None` at the end of the stream.
pub(super) async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R, max: usize) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    let read = (&mut *reader).take(max as u64 + 1).read_until(b'\n', &mut line).await?;
    if read == 0 {
        return Ok(None);
    }
    if line.len() > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("A message was longer than {} KB.", max >> 10)));
    }
    Ok(Some(String::from_utf8_lossy(&line).trim_end().to_string()))
}

/// Serves one connection: reads its request, runs what `dispatch` gives for its method, passes its
/// notes on and writes the answer. The client hanging up cancels the work. `None` when there was
/// no request to serve.
pub async fn serve_one<S, F, W>(stream: S, version: &str, dispatch: F) -> Option<Served>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(&str, Value, Notes, CancellationToken) -> Option<W>,
    W: Future<Output = Result<Value, Failure>>,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    let line = match tokio::time::timeout(REQUEST_TIMEOUT, read_line(&mut reader, protocol::MAX_MESSAGE)).await {
        Ok(Ok(Some(line))) => line,
        _ => return None,
    };
    let (id, method, params) = match protocol::read_request(&line) {
        Ok(request) => request,
        Err((id, code, message)) => {
            let _ = write.write_all(protocol::refusal(&id, code, &message, version).as_bytes()).await;
            return None;
        }
    };
    let (notes, mut queued) = mpsc::channel::<Value>(NOTE_QUEUE);
    let cancel = CancellationToken::new();
    let Some(work) = dispatch(&method, params.clone(), Notes(notes), cancel.clone()) else {
        let message = format!("Quayside has no method {method}.");
        let _ = write.write_all(protocol::refusal(&id, protocol::UNKNOWN_METHOD, &message, version).as_bytes()).await;
        return None;
    };
    let mut work = std::pin::pin!(work);
    let hung_up = async {
        let mut sink = [0u8; 256];
        while matches!(reader.read(&mut sink).await, Ok(n) if n > 0) {}
    };
    let mut hung_up = std::pin::pin!(hung_up);
    let mut gone = false;
    let result = loop {
        tokio::select! {
            result = &mut work => break result,
            Some(note) = queued.recv() => {
                if !gone && write.write_all(protocol::note(&note).as_bytes()).await.is_err() {
                    gone = true;
                    cancel.cancel();
                }
            }
            () = &mut hung_up, if !gone => {
                gone = true;
                cancel.cancel();
            }
        }
    };
    // Notes sent just before the answer go first.
    while let Ok(note) = queued.try_recv() {
        if !gone && write.write_all(protocol::note(&note).as_bytes()).await.is_err() {
            gone = true;
        }
    }
    if !gone {
        let _ = write.write_all(protocol::answer(&id, &result, version).as_bytes()).await;
        let _ = write.flush().await;
        let _ = write.shutdown().await;
    }
    Some(Served { method, params, result, gone })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_commands_secrets_stay_out_of_the_call_log() {
        let shown = super::shown(&json!({ "sandbox": "pr-42", "command": ["mysql", "-uroot", "-pS3cret", "--password", "Hunter2", "shop"], "workdir": null }));
        assert!(!shown.contains("S3cret") && !shown.contains("Hunter2"), "{shown}");
        assert!(shown.contains("pr-42") && shown.contains("mysql") && shown.contains("shop"), "{shown}");
    }
}
