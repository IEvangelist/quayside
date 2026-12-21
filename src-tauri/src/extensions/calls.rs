//! What an extension's `ddClient` can ask of Quayside, each checked against that extension:
//! docker commands (through the docker CLI and Quayside's Docker API), commands in its own
//! backend, its own host binaries, the Docker API's container and image lists, and HTTP to its
//! backend's socket through the bridge.

use std::{path::Path, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, State, ipc::Channel};

use super::{DockerCli, Extension, get, project};
use crate::{
    engine::{
        cli,
        error::{EngineError, EngineResult},
        split_command,
    },
    state::AppState,
};

const EXEC_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// `ddClient.docker.cli.exec`
    Docker,
    /// `ddClient.extension.vm.cli.exec`: in the extension's backend container.
    Vm,
    /// `ddClient.extension.host.cli.exec`: one of the extension's own binaries.
    Host,
}

/// One `exec` from an extension: what to run, and where.
#[derive(Deserialize, Debug, Clone)]
pub struct Call {
    pub target: Target,
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

/// Docker Desktop reads `cmd` and `args` as one shell-quoted line, so `"{{json .}}"` arrives as
/// one argument without its quotes.
pub fn argv(cmd: &str, args: &[String]) -> EngineResult<Vec<String>> {
    let line = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
    split_command(&line)
}

/// The backend container `vm.cli.exec` runs in: the first service's.
fn backend_container(ext: &Extension) -> EngineResult<String> {
    let spec = ext.backend.as_ref().ok_or_else(|| EngineError::InvalidInput(format!("{} has no backend to run commands in.", ext.title)))?;
    let service = spec.services.first().ok_or_else(|| EngineError::InvalidInput(format!("{}'s backend has no services.", ext.title)))?;
    Ok(format!("{}-{service}-1", project(&ext.id)))
}

/// What to run for a call, and with which environment.
fn plan(docker: impl FnOnce() -> EngineResult<DockerCli>, data_dir: &Path, ext: &Extension, call: &Call) -> EngineResult<(tokio::process::Command, String)> {
    let (cmd, args) = (call.cmd.as_str(), call.args.as_slice());
    match call.target {
        Target::Docker | Target::Vm => {
            let docker = docker()?;
            let mut all = argv(cmd, args)?;
            if call.target == Target::Vm {
                all.splice(0..0, ["exec".to_string(), backend_container(ext)?]);
            }
            let shown = format!("docker {}", all.join(" "));
            Ok((docker.command(&all), shown))
        }
        Target::Host => {
            let name = cmd.trim();
            let found = ext.host_binaries.iter().find(|b| *b == name || b.strip_suffix(".exe") == Some(name)).ok_or_else(|| {
                EngineError::InvalidInput(format!("{} has no binary named {name}; it ships {}.", ext.title, if ext.host_binaries.is_empty() { "none".to_string() } else { ext.host_binaries.join(", ") }))
            })?;
            let exe = super::dir(data_dir, &ext.id).join("host").join(found);
            let all = argv("", args)?;
            let mut command = cli::command(&exe, &all);
            // Host binaries often run `docker` themselves; give them Quayside's.
            if let Ok(docker) = docker() {
                command.envs(docker.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
                if let Some(bin) = docker.exe.parent() {
                    let path = std::env::var_os("PATH").unwrap_or_default();
                    let joined = std::env::join_paths(std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path))).unwrap_or(path);
                    command.env("PATH", joined);
                }
            }
            Ok((command, format!("{found} {}", all.join(" "))))
        }
    }
}

pub async fn exec(docker: impl FnOnce() -> EngineResult<DockerCli>, data_dir: &Path, ext: &Extension, call: &Call) -> EngineResult<ExecResult> {
    let (mut command, shown) = plan(docker, data_dir, ext, call)?;
    let started = crate::telemetry::start();
    let child = command.spawn()?;
    cli::contain(&child);
    let output = tokio::time::timeout(EXEC_TIMEOUT, child.wait_with_output()).await.map_err(|_| EngineError::Timeout(EXEC_TIMEOUT.as_secs()))??;
    crate::telemetry::process(crate::telemetry::CallKind::Command, Path::new(&format!("extension {}", ext.id)), &[shown], started, Ok(output.status.code()));
    Ok(ExecResult { stdout: String::from_utf8_lossy(&output.stdout).into_owned(), stderr: String::from_utf8_lossy(&output.stderr).into_owned(), code: output.status.code().unwrap_or(-1) })
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum StreamEvent {
    Stdout(String),
    Stderr(String),
    Close(i32),
}

pub async fn exec_stream(docker: impl FnOnce() -> EngineResult<DockerCli>, data_dir: &Path, ext: &Extension, call: &Call, token: tokio_util::sync::CancellationToken, emit: impl Fn(StreamEvent) + Send + Sync + 'static) -> EngineResult<()> {
    let (mut command, _) = plan(docker, data_dir, ext, call)?;
    let mut child = command.spawn()?;
    cli::contain(&child);
    let emit = std::sync::Arc::new(emit);
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let emit = emit.clone();
        readers.push(tokio::spawn(async move {
            let mut lines = crate::streams::LossyLines::new(tokio::io::BufReader::new(out));
            while let Ok(Some(line)) = lines.next_line().await {
                emit(StreamEvent::Stdout(line));
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let emit = emit.clone();
        readers.push(tokio::spawn(async move {
            let mut lines = crate::streams::LossyLines::new(tokio::io::BufReader::new(err));
            while let Ok(Some(line)) = lines.next_line().await {
                emit(StreamEvent::Stderr(line));
            }
        }));
    }
    let code = tokio::select! {
        status = child.wait() => status.map(|s| s.code().unwrap_or(-1)).unwrap_or(-1),
        () = token.cancelled() => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            -1
        }
    };
    for r in readers {
        let _ = r.await;
    }
    emit(StreamEvent::Close(code));
    Ok(())
}

// ───────────── The Docker API's lists ─────────────

/// `listContainers` and `listImages` options as the Docker API's query: `all`, `limit`, `size`,
/// `digests`, and `filters` as JSON.
pub fn list_path(what: &str, options: &Value) -> EngineResult<String> {
    let base = match what {
        "containers" => "/containers/json",
        "images" => "/images/json",
        other => return Err(EngineError::InvalidInput(format!("Extensions can list containers or images, not {other}."))),
    };
    let mut url = reqwest::Url::parse(&format!("http://docker{base}")).map_err(|e| EngineError::Io(e.to_string()))?;
    {
        let mut q = url.query_pairs_mut();
        for key in ["all", "limit", "size", "digests"] {
            match options.get(key) {
                Some(Value::Bool(b)) => {
                    q.append_pair(key, if *b { "1" } else { "0" });
                }
                Some(Value::Number(n)) => {
                    q.append_pair(key, &n.to_string());
                }
                _ => {}
            }
        }
        match options.get("filters") {
            Some(Value::String(s)) => {
                q.append_pair("filters", s);
            }
            Some(v @ Value::Object(_)) => {
                q.append_pair("filters", &v.to_string());
            }
            _ => {}
        }
    }
    Ok(match url.query() {
        Some(query) if !query.is_empty() => format!("{base}?{query}"),
        _ => base.to_string(),
    })
}

/// A GET on Quayside's own Docker API, as any Docker client would make it.
pub async fn api_get(address: &str, path: &str) -> EngineResult<Value> {
    use http_body_util::{BodyExt, Empty};
    let io = connect(address).await?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(io)).await.map_err(|e| EngineError::Io(e.to_string()))?;
    tokio::spawn(conn);
    let req = hyper::Request::get(path).header("Host", "docker").body(Empty::<bytes::Bytes>::new()).map_err(|e| EngineError::Io(e.to_string()))?;
    let res = sender.send_request(req).await.map_err(|e| EngineError::Io(e.to_string()))?;
    let status = res.status();
    let body = res.into_body().collect().await.map_err(|e| EngineError::Io(e.to_string()))?.to_bytes();
    let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if !status.is_success() {
        let message = value.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| String::from_utf8_lossy(&body).into_owned());
        return Err(EngineError::Command { message, detail: None });
    }
    Ok(value)
}

#[cfg(windows)]
async fn connect(address: &str) -> EngineResult<tokio::net::windows::named_pipe::NamedPipeClient> {
    for _ in 0..50 {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(address) {
            Ok(pipe) => return Ok(pipe),
            // ERROR_PIPE_BUSY: every instance is serving; one frees up shortly.
            Err(e) if e.raw_os_error() == Some(231) => tokio::time::sleep(Duration::from_millis(20)).await,
            Err(e) => return Err(EngineError::Unsupported(format!("Quayside's Docker API isn't listening ({e}). Turn it on in Settings > Docker API."))),
        }
    }
    Err(EngineError::Timeout(1))
}

#[cfg(unix)]
async fn connect(address: &str) -> EngineResult<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(address)
        .await
        .map_err(|e| EngineError::Unsupported(format!("Quayside's Docker API isn't listening ({e}). Turn it on in Settings > Docker API.")))
}

// ───────────── The backend's socket ─────────────

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ServiceRequest {
    #[serde(default = "get_method")]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub data: Option<Value>,
    #[serde(default)]
    pub headers: Option<std::collections::BTreeMap<String, String>>,
}

fn get_method() -> String {
    "GET".into()
}

/// An HTTP request to the backend's socket, through the bridge. JSON answers come back parsed,
/// anything else as text, as Docker Desktop does.
pub async fn service(ext: &Extension, req: &ServiceRequest) -> EngineResult<Value> {
    let port = ext.backend.as_ref().and_then(|b| b.bridge_port).ok_or_else(|| EngineError::InvalidInput(format!("{} has no backend socket to call.", ext.title)))?;
    if !req.url.starts_with('/') {
        return Err(EngineError::InvalidInput("Backend calls take a path, like /hello.".into()));
    }
    let method = reqwest::Method::from_bytes(req.method.to_ascii_uppercase().as_bytes()).map_err(|_| EngineError::InvalidInput(format!("{} isn't an HTTP method.", req.method)))?;
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(120)).build().map_err(|e| EngineError::Io(e.to_string()))?;
    let mut builder = client.request(method, format!("http://127.0.0.1:{port}{}", req.url));
    for (k, v) in req.headers.iter().flatten() {
        builder = builder.header(k, v);
    }
    if let Some(data) = &req.data {
        builder = match data {
            Value::String(s) => builder.body(s.clone()),
            other => builder.json(other),
        };
    }
    let res = builder.send().await.map_err(|e| EngineError::Command { message: format!("{}'s backend didn't answer.", ext.title), detail: Some(e.to_string()) })?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    if !status.is_success() {
        return Err(EngineError::Command { message: format!("{}'s backend answered {status}.", ext.title), detail: Some(body.to_string()) });
    }
    Ok(body)
}

// ───────────── Commands ─────────────

#[tauri::command]
pub async fn extension_exec(app: AppHandle, state: State<'_, AppState>, id: String, call: Call) -> EngineResult<ExecResult> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    exec(|| DockerCli::new(&app, &data_dir), &data_dir, &ext, &call).await
}

#[tauri::command]
pub async fn extension_exec_stream(app: AppHandle, state: State<'_, AppState>, id: String, call: Call, job_id: String, on_event: Channel<StreamEvent>) -> EngineResult<()> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    let token = state.start_job(&job_id)?;
    let result = exec_stream(|| DockerCli::new(&app, &data_dir), &data_dir, &ext, &call, token, move |e| {
        let _ = on_event.send(e);
    })
    .await;
    state.finish_job(&job_id);
    result
}

#[tauri::command]
pub async fn extension_list(state: State<'_, AppState>, id: String, what: String, options: Value) -> EngineResult<Value> {
    get(&state.data_dir(), &id)?;
    api_get(&crate::dockerapi::own_address(), &list_path(&what, &options)?).await
}

#[tauri::command]
pub async fn extension_service(state: State<'_, AppState>, id: String, request: ServiceRequest) -> EngineResult<Value> {
    let ext = get(&state.data_dir(), &id)?;
    service(&ext, &request).await
}

#[tauri::command]
pub async fn extension_ui(state: State<'_, AppState>, id: String) -> EngineResult<Option<String>> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    let Some(ui) = &ext.ui else { return Ok(None) };
    if ui.external {
        return Ok(Some(ui.src.clone()));
    }
    let port = super::server::port(&data_dir).await?;
    Ok(Some(super::server::url(&ext.id, port, &ui.src)))
}

#[tauri::command]
pub async fn extension_icon_url(state: State<'_, AppState>, id: String) -> EngineResult<Option<String>> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    if ext.icon.is_none() {
        return Ok(None);
    }
    let port = super::server::port(&data_dir).await?;
    Ok(Some(super::server::url(&ext.id, port, "__quayside/icon")))
}

/// Shows an extension whose UI is its backend's own web server in a window of its own, as
/// Docker Desktop does: servers like Portainer's refuse to be framed. The window gets no access
/// to Quayside's commands.
#[tauri::command]
pub async fn extension_window(app: AppHandle, state: State<'_, AppState>, id: String) -> EngineResult<()> {
    use tauri::Manager;
    let ext = get(&state.data_dir(), &id)?;
    let src = ext.ui.as_ref().filter(|u| u.external).map(|u| u.src.clone()).ok_or_else(|| EngineError::InvalidInput(format!("{} shows its UI inside Quayside.", ext.title)))?;
    let url = reqwest::Url::parse(&src).map_err(|_| EngineError::InvalidInput(format!("{src} isn't a web address.")))?;
    if !matches!(url.scheme(), "http" | "https") || !matches!(url.host_str(), Some("localhost" | "127.0.0.1")) {
        return Err(EngineError::InvalidInput(format!("Quayside only opens extension UIs on this PC, not {src}.")));
    }
    let label = format!("extension-{}", ext.id);
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.unminimize();
        let _ = window.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::External(url))
        .title(&ext.title)
        .inner_size(1280.0, 820.0)
        .min_inner_size(640.0, 480.0)
        .build()
        .map_err(|e| EngineError::Command { message: format!("Couldn't open {}'s window.", ext.title), detail: Some(e.to_string()) })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn exec_args_read_as_one_shell_line() {
        assert_eq!(argv("ps", &["--all".into(), "--format".into(), "\"{{json .}}\"".into()]).unwrap(), ["ps", "--all", "--format", "{{json .}}"]);
        assert_eq!(argv("system", &["df -v".into()]).unwrap(), ["system", "df", "-v"]);
        assert!(argv("ps", &["\"unclosed".into()]).is_err());
    }

    #[test]
    fn list_options_become_the_docker_apis_query() {
        assert_eq!(list_path("containers", &json!({ "all": true })).unwrap(), "/containers/json?all=1");
        let filtered = list_path("containers", &json!({ "filters": "{\"label\":[\"com.docker.compose.project\"]}" })).unwrap();
        assert!(filtered.starts_with("/containers/json?filters=%7B%22label"), "{filtered}");
        assert_eq!(list_path("images", &json!({})).unwrap(), "/images/json");
        assert!(list_path("volumes", &json!({})).is_err());
    }
}
