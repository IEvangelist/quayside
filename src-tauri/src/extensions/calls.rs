//! What an extension's `ddClient` can ask of Quayside, each checked against that extension:
//! docker commands (through the docker CLI and Quayside's Docker API), commands in its own
//! backend, its own host binaries, the Docker API's container and image lists, and HTTP to its
//! backend's socket through the bridge.

use std::{path::Path, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, State, ipc::Channel};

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

/// Docker's global options that take a value, so the subcommand can be found after them.
const GLOBAL_WITH_VALUE: &[&str] = &["-c", "--context", "-H", "--host", "-l", "--log-level", "--tlscacert", "--tlscert", "--tlskey"];

fn refused(what: &str) -> EngineError {
    EngineError::InvalidInput(format!("Extensions can't run docker {what}: it reads or writes files on this PC rather than the engine's."))
}

/// `cp`'s `container:path`, or `-` for a tar on stdin or stdout; anything else is a path here.
fn container_side(arg: &str) -> bool {
    arg == "-" || arg.split_once(':').is_some_and(|(name, _)| name.len() >= 2 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
}

fn has_flag(args: &[String], short: &str, long: &str) -> bool {
    args.iter().any(|a| a == short || a == long || a.starts_with(&format!("{long}=")) || (a.starts_with(short) && !a.starts_with("--") && a.len() > short.len()))
}

/// Refuses `ddClient.docker.cli.exec` calls that would make the docker CLI, which runs on this
/// PC as the user, read or write files here: `cp` to or from a local path, builds (their
/// context, secrets and outputs are local), and `save`/`export`/`load`/`import` with a file.
pub fn check_docker_args(args: &[String]) -> EngineResult<()> {
    let mut i = 0;
    while let Some(a) = args.get(i).filter(|a| a.starts_with('-')) {
        if a == "--config" || a.starts_with("--config=") {
            return Err(refused("--config"));
        }
        i += if GLOBAL_WITH_VALUE.contains(&a.as_str()) { 2 } else { 1 };
    }
    let rest = args.get(i..).unwrap_or_default();
    let words: Vec<&str> = rest.iter().take(2).map(String::as_str).collect();
    let (cmd, tail) = match words.as_slice() {
        ["container" | "image" | "buildx" | "builder", sub, ..] => (format!("{} {sub}", words[0]), &rest[2..]),
        [one, ..] => (one.to_string(), &rest[1..]),
        [] => return Ok(()),
    };
    match cmd.as_str() {
        "cp" | "container cp" => {
            let operands: Vec<&String> = tail.iter().filter(|a| a.as_str() == "-" || !a.starts_with('-')).collect();
            if operands.iter().any(|a| !container_side(a)) {
                return Err(refused("cp with a path on this PC"));
            }
        }
        "build" | "image build" | "buildx build" | "buildx b" | "buildx bake" | "builder build" => return Err(refused(&cmd)),
        "save" | "image save" | "export" | "container export" if has_flag(tail, "-o", "--output") => return Err(refused(&format!("{cmd} --output"))),
        "load" | "image load" if has_flag(tail, "-i", "--input") => return Err(refused(&format!("{cmd} --input"))),
        "import" | "image import" => {
            let source = tail.iter().find(|a| !a.starts_with('-') || a.as_str() == "-");
            if source.is_some_and(|s| s != "-" && !s.starts_with("http://") && !s.starts_with("https://")) {
                return Err(refused(&format!("{cmd} from a file")));
            }
        }
        _ => {}
    }
    Ok(())
}

/// What to run for a call, and with which environment.
fn plan(docker: impl FnOnce() -> EngineResult<DockerCli>, data_dir: &Path, ext: &Extension, call: &Call) -> EngineResult<(tokio::process::Command, Vec<String>)> {
    let (cmd, args) = (call.cmd.as_str(), call.args.as_slice());
    match call.target {
        Target::Docker | Target::Vm => {
            let mut all = argv(cmd, args)?;
            if call.target == Target::Vm {
                all.splice(0..0, ["exec".to_string(), backend_container(ext)?]);
            } else {
                check_docker_args(&all)?;
            }
            let docker = docker()?;
            let command = docker.command(&all);
            all.insert(0, "docker".into());
            Ok((command, all))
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
            Ok((command, std::iter::once(found.clone()).chain(all).collect()))
        }
    }
}

pub async fn exec(docker: impl FnOnce() -> EngineResult<DockerCli>, data_dir: &Path, ext: &Extension, call: &Call) -> EngineResult<ExecResult> {
    let (mut command, shown) = plan(docker, data_dir, ext, call)?;
    let started = crate::telemetry::start();
    let child = command.spawn()?;
    cli::contain(&child);
    let output = tokio::time::timeout(EXEC_TIMEOUT, child.wait_with_output()).await.map_err(|_| EngineError::Timeout(EXEC_TIMEOUT.as_secs()))??;
    crate::telemetry::process(crate::telemetry::CallKind::Command, Path::new(&format!("extension {}", ext.id)), &shown, started, Ok(output.status.code()));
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

/// The most an answer from a backend may be.
const MAX_SERVICE_ANSWER: usize = 64 << 20;

/// The bridge container that can reach the backend's socket.
fn bridge_container(ext: &Extension) -> String {
    format!("{}-quayside-bridge-1", project(&ext.id))
}

/// An HTTP request to the backend's socket. JSON answers come back parsed, anything else as text,
/// as Docker Desktop does. It travels over `docker exec` into the bridge container, which pipes it
/// to the socket, so nothing listens on this PC for another program or a web page to reach.
pub async fn service(docker: &DockerCli, ext: &Extension, req: &ServiceRequest) -> EngineResult<Value> {
    let socket = ext
        .backend
        .as_ref()
        .and_then(|b| b.socket.as_deref())
        .ok_or_else(|| EngineError::InvalidInput(format!("{} has no backend socket to call.", ext.title)))?;
    service_at(docker, &ext.title, socket, &bridge_container(ext), req).await
}

/// `service`, for a backend named by its title, its socket and its bridge container: Quayside's
/// own extensions' backends too.
pub async fn service_at(docker: &DockerCli, title: &str, socket: &str, bridge: &str, req: &ServiceRequest) -> EngineResult<Value> {
    use http_body_util::{BodyExt, Full, Limited};

    if !req.url.starts_with('/') {
        return Err(EngineError::InvalidInput("Backend calls take a path, like /hello.".into()));
    }
    let method = http::Method::from_bytes(req.method.to_ascii_uppercase().as_bytes()).map_err(|_| EngineError::InvalidInput(format!("{} isn't an HTTP method.", req.method)))?;
    let mut builder = http::Request::builder().method(method).uri(&req.url).header(http::header::HOST, "localhost");
    for (k, v) in req.headers.iter().flatten() {
        builder = builder.header(k, v);
    }
    let body = match &req.data {
        None => Vec::new(),
        Some(Value::String(s)) => s.clone().into_bytes(),
        Some(other) => {
            builder = builder.header(http::header::CONTENT_TYPE, "application/json");
            serde_json::to_vec(other).unwrap_or_default()
        }
    };
    let request = builder.body(Full::new(bytes::Bytes::from(body))).map_err(|e| EngineError::InvalidInput(format!("That backend call isn't a valid request: {e}")))?;
    let unreachable = |e: &dyn std::fmt::Display| EngineError::Command { message: format!("{title}'s backend didn't answer."), detail: Some(e.to_string()) };
    let args = vec!["exec".into(), "-i".into(), bridge.to_string(), "socat".into(), "STDIO".into(), format!("UNIX-CONNECT:{}/{socket}", super::GUEST_SERVICES)];
    let call = async {
        let io = crate::dockerapi::upstream::ProcessIo::from_command(docker.command(&args)).map_err(|e| unreachable(&e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(io)).await.map_err(|e| unreachable(&e))?;
        tokio::spawn(connection);
        let res = sender.send_request(request).await.map_err(|e| unreachable(&e))?;
        let status = res.status();
        let bytes = Limited::new(res.into_body(), MAX_SERVICE_ANSWER).collect().await.map_err(|e| unreachable(&e))?.to_bytes();
        Ok::<_, EngineError>((status, bytes))
    };
    let (status, bytes) = tokio::time::timeout(Duration::from_secs(120), call).await.map_err(|_| EngineError::Timeout(120))??;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    if !status.is_success() {
        return Err(EngineError::Command { message: format!("{title}'s backend answered {status}."), detail: Some(body.to_string()) });
    }
    Ok(body)
}

// ───────────── Commands ─────────────

#[crate::telemetry::command]
pub async fn extension_exec(app: AppHandle, state: State<'_, AppState>, id: String, call: Call) -> EngineResult<ExecResult> {
    let data_dir = state.data_dir();
    let ext = get(&data_dir, &id)?;
    exec(|| DockerCli::new(&app, &data_dir), &data_dir, &ext, &call).await
}

#[crate::telemetry::command]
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

#[crate::telemetry::command]
pub async fn extension_list(app: AppHandle, state: State<'_, AppState>, id: String, what: String, options: Value) -> EngineResult<Value> {
    get(&state.data_dir(), &id)?;
    // Only the pipe Quayside serves on: its own name could belong to another program.
    let address = app
        .try_state::<crate::dockerapi::DockerApi>()
        .and_then(|api| api.served())
        .ok_or_else(|| EngineError::Unsupported("Quayside's Docker API isn't listening. Turn it on in Settings > Docker API.".into()))?;
    api_get(&address, &list_path(&what, &options)?).await
}

#[crate::telemetry::command]
pub async fn extension_service(app: AppHandle, state: State<'_, AppState>, id: String, request: ServiceRequest) -> EngineResult<Value> {
    let data_dir = state.data_dir();
    let mut ext = get(&data_dir, &id)?;
    let docker = DockerCli::new(&app, &data_dir)?;
    // Backends installed before 0.6 published their bridge on a port; starting the backend again
    // replaces that bridge with one that publishes nothing.
    if ext.backend.as_ref().is_some_and(|b| b.bridge_port.is_some()) {
        super::start_backend(&docker, &data_dir, &ext, &tokio_util::sync::CancellationToken::new(), &mut |_| {}).await?;
        if let Some(b) = ext.backend.as_mut() {
            b.bridge_port = None;
        }
        crate::persist::write_json(&super::dir(&data_dir, &ext.id).join("extension.json"), &ext)?;
    }
    service(&docker, &ext, &request).await
}

#[crate::telemetry::command]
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

#[crate::telemetry::command]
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
#[crate::telemetry::command]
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
    fn docker_calls_cant_touch_files_on_this_pc() {
        let check = |line: &str| check_docker_args(&split_command(line).unwrap());
        for ok in ["ps --all", "cp mycontainer:/etc/hosts -", "container cp - web:/tmp", "image ls", "save alpine", "load", "import https://example.com/x.tar", "-H tcp://x ps", "volume ls", "run --rm -v /:/host alpine ls"] {
            assert!(check(ok).is_ok(), "{ok}");
        }
        for bad in [
            "cp web:/etc/passwd C:\\Users\\me\\x",
            "cp ./secret web:/tmp",
            "container cp -a c:/x web:/x",
            "cp web:/a /tmp/b",
            "build -t x .",
            "image build https://github.com/x/y.git",
            "buildx build --output type=local,dest=out .",
            "-D buildx bake",
            "save -o out.tar alpine",
            "save --output=out.tar alpine",
            "export -oout.tar web",
            "image load -i in.tar",
            "import C:\\in.tar",
            "--config C:\\evil ps",
        ] {
            let err = check(bad).err().unwrap_or_else(|| panic!("{bad} should be refused"));
            assert!(err.to_string().contains("files on this PC"), "{err}");
        }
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
