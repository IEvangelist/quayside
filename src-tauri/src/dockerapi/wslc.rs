//! Docker API requests on WSL Containers.
//!
//! Requests go to the `dockerd` in WSL Containers' session, except the ones that have to go
//! through `wslc` so it can set up what Windows needs:
//!
//! - **Create** runs `wslc create` (see `translate`), which publishes ports on this PC and shares
//!   folders from it. A container made straight on the daemon gets neither, and `wslc` doesn't list it.
//! - **Start, stop, restart, kill and remove** run `wslc`: a start on the daemon alone leaves
//!   WSL Containers believing the container is still created, and its ports never reach Windows.
//! - **Networks and volumes** are created and removed with `wslc` too: it lists ones made on the
//!   daemon, but `wslc create` only uses its own.
//! - **Container lists and inspects** come from the daemon with the ports and folders rewritten:
//!   the daemon publishes to a port in the VM and mounts folders from `/mnt/{guid}`, and clients
//!   (Testcontainers, Compose) need the port and folder on this PC. `wslc` keeps both in its
//!   `com.microsoft.wsl.container.metadata` label.
//!
//! WSL Containers' VM uses mirrored networking: `host.docker.internal`, which its containers don't
//! resolve, is written to each container's `/etc/hosts` after it starts, with `ExtraHosts`.

use std::collections::HashMap;

use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use super::{
    Target,
    proxy::{self, Body, Conn},
    translate::{self, LABEL_HOSTS, LABEL_VM_BINDS, VM_FILE_ROOT, VmBind},
};
use crate::engine::{error::EngineError, hosts, strings};

const META_LABEL: &str = "com.microsoft.wsl.container.metadata";

/// Facts about WSL Containers' session, found once per engine selection.
#[derive(Default)]
pub struct Session {
    gateway: OnceCell<Option<String>>,
}

impl Session {
    /// The address of this PC as WSL Containers' containers reach it.
    pub async fn host_gateway(&self, target: &Target) -> Option<String> {
        self.gateway.get_or_init(|| async { target.cli.run(session(&["sh", "-c", hosts::PROBE])).await.ok().and_then(|out| hosts::host_gateway(&out)) }).await.clone()
    }
}

fn session(args: &[&str]) -> Vec<String> {
    hosts::session(args)
}

pub(crate) fn cli_error(e: EngineError) -> Response<Body> {
    let message = e.to_string();
    let lower = message.to_ascii_lowercase();
    let status = if lower.contains("no such") || lower.contains("not found") {
        StatusCode::NOT_FOUND
    } else if lower.contains("conflict") || lower.contains("already in use") || lower.contains("is not running") || lower.contains("already exists") {
        StatusCode::CONFLICT
    } else if matches!(e, EngineError::InvalidInput(_) | EngineError::Unsupported(_)) {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    proxy::error(status, message)
}

/// A container name or ID from the path, which becomes one `wslc` argument.
fn container_ref(raw: &str) -> Option<&str> {
    (!raw.is_empty() && !raw.starts_with('-') && raw.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))).then_some(raw)
}

pub async fn handle(conn: &Conn, target: &Target, req: Request<Incoming>) -> Response<Body> {
    let segs = proxy::segments(req.uri().path());
    let query = proxy::query(req.uri().query());
    let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
    match (req.method().clone(), segs.as_slice()) {
        (Method::POST, ["containers", "create"]) => create(conn, target, req, &query).await,
        (Method::POST, ["containers", id, action @ ("start" | "stop" | "restart" | "kill")]) => match container_ref(id) {
            Some(id) => lifecycle(conn, target, id, action, &query).await,
            None => proxy::error(StatusCode::NOT_FOUND, format!("No such container: {id}")),
        },
        (Method::POST, ["containers", _, "pause" | "unpause"]) => {
            proxy::error(StatusCode::NOT_IMPLEMENTED, "WSL Containers can't pause containers. Stop the container instead, or use Docker Engine or Podman in Quayside.")
        }
        (Method::POST, ["containers", _, "update"]) => proxy::error(
            StatusCode::NOT_IMPLEMENTED,
            "WSL Containers can't change a container's settings in place. Recreate it with the new settings (Quayside's Edit does this for you).",
        ),
        (Method::DELETE, ["containers", id]) => match container_ref(id) {
            Some(id) => remove(target, id, &query).await,
            None => proxy::error(StatusCode::NOT_FOUND, format!("No such container: {id}")),
        },
        (Method::GET, ["containers", "json"]) => rewritten(conn, target, req, rewrite_list).await,
        (Method::GET, ["containers", _, "json"]) => rewritten(conn, target, req, rewrite_inspect).await,
        (Method::POST, ["networks", network, verb @ ("connect" | "disconnect")]) => network_member(target, network, verb, req).await,
        (Method::POST, ["networks", "create"]) => create_object(conn, target, req, Kind::Network).await,
        (Method::POST, ["volumes", "create"]) => create_object(conn, target, req, Kind::Volume).await,
        (Method::DELETE, ["networks", name]) => match container_ref(name) {
            Some(name) => remove_object(target, Kind::Network, name, &query).await,
            None => proxy::error(StatusCode::NOT_FOUND, format!("network {name} not found")),
        },
        (Method::DELETE, ["volumes", name]) => match container_ref(name) {
            Some(name) => {
                if name.starts_with("quayside-vm-") {
                    release_vm_volume(target, name).await;
                }
                remove_object(target, Kind::Volume, name, &query).await
            }
            None => proxy::error(StatusCode::NOT_FOUND, format!("get {name}: no such volume")),
        },
        (Method::POST, ["networks", "prune"]) if !query.contains_key("filters") => prune_networks(conn, target).await,
        (Method::POST, ["containers", id, "rename"]) => {
            let id = id.to_string();
            let response = conn.forward(req).await;
            if response.status().is_success() {
                crate::engine::note_renamed(&id);
            }
            response
        }
        _ => conn.forward(req).await,
    }
}

async fn create(conn: &Conn, target: &Target, req: Request<Incoming>, query: &HashMap<String, String>) -> Response<Body> {
    let mut body = match proxy::read_json(req.into_body()).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    if let Err(response) = super::distro::apply(conn, &mut body).await {
        return response;
    }
    // The proxy and certificates Settings > Network gives new containers, after the client's own
    // folders are read from its distro: the bundle's path is already the engine's.
    crate::engine::proxy::containers::add_to_body(&mut body, crate::engine::model::EngineKind::Wslc, true).await;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    let plan = match translate::plan(&body, query.get("name").map(String::as_str), query.get("platform").map(String::as_str), arch) {
        Ok(plan) => plan,
        Err(message) => return proxy::error(StatusCode::BAD_REQUEST, message),
    };
    let mut flags = plan.flags;
    let mut warnings = plan.warnings;
    let mut mounts = Vec::new();
    if !plan.vm_binds.is_empty() {
        match vm_binds(target, &plan.vm_binds).await {
            Ok((extra, made)) => {
                flags.extend(extra);
                mounts = made;
            }
            Err(response) => return response,
        }
        for (bind, mount) in plan.vm_binds.iter().zip(&mounts) {
            if !bind.read_only && mount.kind != "socket" {
                warnings.push(format!("{} is mounted read-only: WSL Containers' own files stay safe from the container.", bind.source));
            }
        }
        flags.extend(["--label".into(), format!("{LABEL_VM_BINDS}={}", serde_json::to_string(&mounts).unwrap_or_default())]);
    }
    let args: Vec<String> = flags.into_iter().chain(plan.tail).collect();
    let id = match target.cli.run(args).await {
        Ok(out) => out.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default().to_string(),
        Err(e) => return cli_error(e),
    };
    // Single files from the VM appear through a symlink into their volume, mounted beside them.
    for (bind, mount) in plan.vm_binds.iter().zip(&mounts).filter(|(_, m)| m.kind != "dir") {
        let link = format!("{VM_FILE_ROOT}/{}/{}", mount.hash, bind.file_name());
        if let Err(message) = put_symlink(conn, &id, &bind.target, &link).await {
            let _ = target.cli.run(strings(&["remove", "--force", &id])).await;
            return proxy::error(StatusCode::INTERNAL_SERVER_ERROR, format!("Quayside couldn't mount {} into the container: {message}", bind.source));
        }
    }
    for join in &plan.joins {
        let mut args = strings(&["network", "connect"]);
        for alias in &join.aliases {
            args.extend(["--network-alias".into(), alias.clone()]);
        }
        if let Some(ip) = &join.ip {
            args.extend(["--ip".into(), ip.clone()]);
        }
        args.extend([join.network.clone(), id.clone()]);
        if let Err(e) = target.cli.run(args).await {
            let _ = target.cli.run(strings(&["remove", "--force", &id])).await;
            return cli_error(e);
        }
    }
    proxy::json(StatusCode::CREATED, &json!({ "Id": id, "Warnings": warnings }))
}

/// Sets up paths in WSL Containers' VM for mounting. WSL Containers only mounts its own volumes,
/// so each path gets a volume whose folder has the path bind-mounted onto it inside the VM (the
/// daemon mounts volumes recursively, so containers see it). A folder is mounted at the target; a
/// single file (like `docker.sock`) sits in its volume beside the target, which a symlink points
/// at. Folders and regular files are bound read-only on the VM's side, so removing the volume can
/// never delete what's in the VM; sockets stay usable, since connecting to one doesn't write.
async fn vm_binds(target: &Target, binds: &[VmBind]) -> Result<(Vec<String>, Vec<VmMount>), Response<Body>> {
    let mut args = session(&["sh", "-c", r#"for p in "$@"; do if [ -S "$p" ]; then echo socket; elif [ -d "$p" ]; then echo dir; elif [ -e "$p" ]; then echo file; else echo missing; fi; done"#, "sh"]);
    args.extend(binds.iter().map(|b| b.source.clone()));
    let kinds = target.cli.run(args).await.map_err(cli_error)?;
    let kinds: Vec<String> = kinds.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let (mut flags, mut mounts) = (Vec::new(), Vec::new());
    for (bind, kind) in binds.iter().zip(kinds.into_iter().chain(std::iter::repeat("missing".to_string()))) {
        if kind == "missing" {
            return Err(proxy::error(
                StatusCode::BAD_REQUEST,
                format!("{} doesn't exist in WSL Containers' VM. To mount a folder from this PC, give its Windows path, like C:\\src.", bind.source),
            ));
        }
        let mount = VmMount { hash: bind.hash(), source: bind.source.clone(), kind };
        match target.cli.run(strings(&["volume", "create", "--label", &format!("dev.quayside.vm-path={}", bind.source), &bind.volume()])).await {
            Ok(_) => {}
            Err(e) if e.to_string().to_ascii_lowercase().contains("already exists") => {}
            Err(e) => return Err(cli_error(e)),
        }
        let mode = if bind.read_only || mount.kind != "socket" { ":ro" } else { "" };
        if mount.kind == "dir" {
            flags.extend(["--volume".into(), format!("{}:{}{mode}", bind.volume(), bind.target)]);
        } else {
            flags.extend(["--volume".into(), format!("{}:{VM_FILE_ROOT}/{}{mode}", bind.volume(), bind.hash())]);
        }
        mounts.push(mount);
    }
    ensure_vm_mounts(target, &mounts).await.map_err(cli_error)?;
    Ok((flags, mounts))
}

/// A path in the VM and the volume it's mounted through.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct VmMount {
    hash: String,
    source: String,
    /// `dir`, `file` or `socket`.
    kind: String,
}

/// Bind-mounts each path onto its volume's folder in the VM, unless it already is (the mounts go
/// when the VM restarts, so every start checks).
async fn ensure_vm_mounts(target: &Target, mounts: &[VmMount]) -> Result<(), EngineError> {
    let script = r#"while [ $# -gt 2 ]; do src=$1; d=/var/lib/docker/volumes/quayside-vm-$2/_data; kind=$3; shift 3; [ -d "$d" ] || exit 2
if [ "$kind" = dir ]; then grep -qs " $d " /proc/mounts || { mount --rbind "$src" "$d" && mount -o remount,bind,ro "$d"; } || exit 1
else f=$d/${src##*/}; [ -e "$f" ] || touch "$f"; grep -qs " $f " /proc/mounts || { mount --bind "$src" "$f" && { [ "$kind" = socket ] || mount -o remount,bind,ro "$f"; }; } || exit 1; fi; done"#;
    let mut args = session(&["sh", "-c", script, "sh"]);
    for mount in mounts {
        args.extend([mount.source.clone(), mount.hash.clone(), mount.kind.clone()]);
    }
    target.cli.run(args).await.map(drop)
}

/// Undoes `ensure_vm_mounts` for a volume about to be removed.
async fn release_vm_volume(target: &Target, name: &str) {
    let script = r#"d=/var/lib/docker/volumes/$1/_data; grep -s " $d" /proc/mounts | cut -d' ' -f2 | sort -r | while read -r m; do umount "$m"; done; true"#;
    let _ = target.cli.run(session(&["sh", "-c", script, "sh", name])).await;
}

/// Puts a symlink into a created container, through the daemon's archive API.
async fn put_symlink(conn: &Conn, id: &str, at: &str, to: &str) -> Result<(), String> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    archive.append_link(&mut header, at.trim_start_matches('/'), to).map_err(|e| e.to_string())?;
    let bytes = archive.into_inner().map_err(|e| e.to_string())?;
    let req = Request::builder()
        .method(Method::PUT)
        .uri(format!("/containers/{id}/archive?path=%2F"))
        .header(http::header::HOST, "docker")
        .header(http::header::CONTENT_TYPE, "application/x-tar")
        .body(proxy::full(bytes))
        .map_err(|e| e.to_string())?;
    let response = conn.send(req, None).await?;
    let status = response.status();
    let body = proxy::read_limited(response.into_body()).await.unwrap_or_default();
    if status.is_success() { Ok(()) } else { Err(String::from_utf8_lossy(&body).into_owned()) }
}

async fn lifecycle(conn: &Conn, target: &Target, id: &str, action: &str, query: &HashMap<String, String>) -> Response<Body> {
    let starts = matches!(action, "start" | "restart");
    let info = if starts { conn.call(Method::GET, &format!("/containers/{id}/json"), None).await.ok().filter(|(s, _)| s.is_success()).map(|(_, v)| v) } else { None };
    if let Some(mounts) = info.as_ref().and_then(|i| label(i, LABEL_VM_BINDS)).and_then(|l| serde_json::from_str::<Vec<VmMount>>(&l).ok())
        && !mounts.is_empty()
        && let Err(e) = ensure_vm_mounts(target, &mounts).await
    {
        return cli_error(e);
    }
    let mut args = vec![action.to_string()];
    if let Some(t) = query.get("t").or_else(|| query.get("timeout")).filter(|t| matches!(action, "stop" | "restart") && t.parse::<i64>().is_ok()) {
        args.extend([if action == "stop" { "--time".into() } else { "--timeout".into() }, t.clone()]);
    }
    if let Some(signal) = query.get("signal").filter(|s| !s.is_empty() && action != "start") {
        if signal.starts_with('-') {
            return proxy::error(StatusCode::BAD_REQUEST, format!("Invalid signal: {signal}"));
        }
        args.extend(["--signal".into(), signal.clone()]);
    }
    args.push(id.to_string());
    if let Err(e) = target.cli.run(args).await {
        return cli_error(e);
    }
    if starts && let Some(info) = info {
        write_hosts(conn, target, id, &info).await;
    }
    proxy::status(StatusCode::NO_CONTENT)
}

fn label(info: &Value, key: &str) -> Option<String> {
    info.pointer("/Config/Labels").and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string)
}

/// Adds `host.docker.internal` and the container's `ExtraHosts` to its `/etc/hosts`, from the VM.
/// `info` is from before the start, so its labels are right but a first start's hosts file is new.
async fn write_hosts(conn: &Conn, target: &Target, id: &str, info: &Value) {
    let hosts_path = |info: &Value| info.get("HostsPath").and_then(Value::as_str).filter(|p| p.starts_with("/var/lib/docker/containers/")).map(str::to_string);
    let path = match hosts_path(info) {
        Some(path) => path,
        None => match conn.call(Method::GET, &format!("/containers/{id}/json"), None).await {
            Ok((status, fresh)) if status.is_success() => match hosts_path(&fresh) {
                Some(path) => path,
                None => return,
            },
            _ => return,
        },
    };
    let gateway = target.session.host_gateway(target).await;
    let extra: Vec<(String, String)> = hosts::from_label(label(info, LABEL_HOSTS).as_deref());
    let lines = hosts::lines(gateway.as_deref(), &extra);
    if lines.is_empty() {
        return;
    }
    let mut args = session(&["sh", "-c", hosts::SCRIPT, "sh", &path]);
    args.extend(lines);
    if let Err(e) = target.cli.run(args).await {
        crate::telemetry::warn("Docker API · hosts", &path, &e.to_string());
    }
}

async fn remove(target: &Target, id: &str, query: &HashMap<String, String>) -> Response<Body> {
    if proxy::flag(query, "link") {
        return proxy::error(StatusCode::BAD_REQUEST, "WSL Containers doesn't support container links.");
    }
    let mut args = strings(&["remove"]);
    if proxy::flag(query, "force") {
        args.push("--force".into());
    }
    if proxy::flag(query, "v") {
        args.push("--volumes".into());
    }
    args.push(id.to_string());
    match target.cli.run(args).await {
        Ok(_) => proxy::status(StatusCode::NO_CONTENT),
        Err(e) => cli_error(e),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Network,
    Volume,
}

/// Networks and volumes have to be WSL Containers' own: `wslc create` only uses ones it made.
async fn create_object(conn: &Conn, target: &Target, req: Request<Incoming>, kind: Kind) -> Response<Body> {
    let body = match proxy::read_json(req.into_body()).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let planned = match kind {
        Kind::Network => translate::network(&body),
        Kind::Volume => translate::volume(&body),
    };
    let (name, args) = match planned {
        Ok(planned) => planned,
        Err(message) => return proxy::error(StatusCode::BAD_REQUEST, message),
    };
    if let Err(e) = target.cli.run(args).await {
        return cli_error(e);
    }
    let path = match kind {
        Kind::Network => format!("/networks/{name}"),
        Kind::Volume => format!("/volumes/{name}"),
    };
    match (kind, conn.call(Method::GET, &path, None).await) {
        (Kind::Network, Ok((status, info))) if status.is_success() => proxy::json(StatusCode::CREATED, &json!({ "Id": info.get("Id").cloned().unwrap_or(Value::Null), "Warning": "" })),
        (Kind::Volume, Ok((status, info))) if status.is_success() => proxy::json(StatusCode::CREATED, &info),
        (_, Ok((status, info))) => proxy::json(status, &info),
        (_, Err(e)) => proxy::error(StatusCode::BAD_GATEWAY, e),
    }
}

async fn remove_object(target: &Target, kind: Kind, name: &str, query: &HashMap<String, String>) -> Response<Body> {
    let mut args = strings(&[if matches!(kind, Kind::Network) { "network" } else { "volume" }, "remove"]);
    if proxy::flag(query, "force") {
        args.push("--force".into());
    }
    args.push(name.to_string());
    match target.cli.run(args).await {
        Ok(_) => proxy::status(StatusCode::NO_CONTENT),
        Err(e) => cli_error(e),
    }
}

async fn network_names(conn: &Conn) -> Vec<String> {
    match conn.call(Method::GET, "/networks", None).await {
        Ok((_, Value::Array(list))) => list.iter().filter_map(|n| n.get("Name").and_then(Value::as_str).map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

async fn prune_networks(conn: &Conn, target: &Target) -> Response<Body> {
    let before = network_names(conn).await;
    if let Err(e) = target.cli.run(strings(&["network", "prune", "--force"])).await {
        return cli_error(e);
    }
    let after = network_names(conn).await;
    let deleted: Vec<String> = before.into_iter().filter(|n| !after.contains(n)).collect();
    proxy::json(StatusCode::OK, &json!({ "NetworksDeleted": deleted }))
}

async fn network_member(target: &Target, network: &str, verb: &str, req: Request<Incoming>) -> Response<Body> {
    let body = match proxy::read_json(req.into_body()).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(container) = body.get("Container").and_then(Value::as_str).and_then(container_ref) else {
        return proxy::error(StatusCode::BAD_REQUEST, "The request names no container.");
    };
    if container_ref(network).is_none() {
        return proxy::error(StatusCode::NOT_FOUND, format!("network {network} not found"));
    }
    let mut args = strings(&["network", verb]);
    if verb == "connect" {
        let endpoint = body.get("EndpointConfig").cloned().unwrap_or(Value::Null);
        for alias in endpoint.get("Aliases").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if alias.starts_with('-') {
                return proxy::error(StatusCode::BAD_REQUEST, format!("“{alias}” isn't a valid alias."));
            }
            args.extend(["--network-alias".into(), alias.to_string()]);
        }
        if let Some(ip) = endpoint.pointer("/IPAMConfig/IPv4Address").and_then(Value::as_str).filter(|ip| !ip.is_empty()) {
            args.extend(["--ip".into(), ip.to_string()]);
        }
    }
    args.extend([network.to_string(), container.to_string()]);
    match target.cli.run(args).await {
        Ok(_) => proxy::status(StatusCode::OK),
        Err(e) => cli_error(e),
    }
}

/// Ports and shared folders as `wslc` set them up, from its label.
#[derive(Default)]
struct Meta {
    /// (container port, protocol) → (address on this PC, port on this PC, port in the VM)
    ports: Vec<(u64, &'static str, String, u64, u64)>,
    /// container path → path on this PC
    folders: Vec<(String, String)>,
}

/// Host ports `wslc` picked for ports published without one, by container ID: (container port,
/// protocol, port on this PC). Its label keeps the 0 that was asked for.
type Assigned = HashMap<String, Vec<(u64, String, u64)>>;

/// Forwards a container list or inspect and shows ports and folders as this PC sees them.
async fn rewritten(conn: &Conn, target: &Target, req: Request<Incoming>, rewrite: fn(&mut Value, &Assigned)) -> Response<Body> {
    let (parts, mut value) = match proxy::forward_json(conn, req).await {
        Ok(answer) => answer,
        Err(response) => return response,
    };
    let mut assigned = Assigned::new();
    for id in unassigned(&value) {
        if let Ok(out) = target.cli.run(vec!["inspect".into(), id.clone()]).await {
            assigned.insert(id, assigned_ports(&out));
        }
    }
    rewrite(&mut value, &assigned);
    proxy::json_parts(parts, &value)
}

/// Containers in a list or inspect answer published on a port `wslc` chose.
fn unassigned(value: &Value) -> Vec<String> {
    let items: Vec<&Value> = match value.as_array() {
        Some(list) => list.iter().collect(),
        None => vec![value],
    };
    items
        .into_iter()
        .filter(|item| meta(item.get("Labels").or_else(|| item.pointer("/Config/Labels")), None).is_some_and(|m| m.ports.iter().any(|p| p.3 == 0)))
        .filter_map(|item| item.get("Id").and_then(Value::as_str).filter(|id| container_ref(id).is_some()).map(str::to_string))
        .collect()
}

/// The ports `wslc inspect` reports: `[{"Ports": {"80/tcp": [{"HostIp": "127.0.0.1", "HostPort": "57012"}]}}]`.
fn assigned_ports(out: &str) -> Vec<(u64, String, u64)> {
    let value: Value = serde_json::from_str(out).unwrap_or_default();
    let info = value.as_array().and_then(|a| a.first()).unwrap_or(&value);
    let mut found = Vec::new();
    for (key, bindings) in info.get("Ports").and_then(Value::as_object).into_iter().flatten() {
        let (port, proto) = key.split_once('/').unwrap_or((key, "tcp"));
        let Ok(port) = port.parse::<u64>() else { continue };
        for binding in bindings.as_array().into_iter().flatten() {
            if let Some(host) = binding.get("HostPort").and_then(Value::as_str).and_then(|p| p.parse::<u64>().ok()).filter(|p| *p != 0) {
                found.push((port, proto.to_string(), host));
            }
        }
    }
    found
}

fn meta(labels: Option<&Value>, assigned: Option<&Vec<(u64, String, u64)>>) -> Option<Meta> {
    let raw = labels?.get(META_LABEL)?.as_str()?;
    let value: Value = serde_json::from_str(raw).ok()?;
    let v1 = value.get("V1")?;
    let mut meta = Meta::default();
    for port in v1.get("Ports").and_then(Value::as_array).into_iter().flatten() {
        let proto = match port.get("Protocol").and_then(Value::as_u64) {
            Some(17) => "udp",
            _ => "tcp",
        };
        let (Some(container), Some(host), Some(vm)) = (port.get("ContainerPort").and_then(Value::as_u64), port.get("HostPort").and_then(Value::as_u64), port.get("VmPort").and_then(Value::as_u64)) else {
            continue;
        };
        let address = port.get("BindingAddress").and_then(Value::as_str).unwrap_or("0.0.0.0").to_string();
        let host = match (host, assigned) {
            (0, Some(assigned)) => assigned.iter().find(|a| a.0 == container && a.1 == proto).map_or(0, |a| a.2),
            _ => host,
        };
        meta.ports.push((container, proto, address, host, vm));
    }
    for volume in v1.get("Volumes").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(path), Some(host)) = (volume.get("ContainerPath").and_then(Value::as_str), volume.get("HostPath").and_then(Value::as_str)) {
            meta.folders.push((path.to_string(), host.to_string()));
        }
    }
    Some(meta)
}

fn rewrite_mounts(mounts: Option<&mut Value>, meta: &Meta) {
    for mount in mounts.and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(dest) = mount.get("Destination").and_then(Value::as_str).map(str::to_string) else { continue };
        if let Some((_, host)) = meta.folders.iter().find(|(path, _)| *path == dest) {
            mount["Source"] = Value::String(host.clone());
        }
    }
}

/// `{"80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "20002"}]}` with the port on this PC.
fn rewrite_port_map(map: Option<&mut Value>, meta: &Meta) {
    let Some(map) = map.and_then(Value::as_object_mut) else { return };
    for (key, bindings) in map.iter_mut() {
        let (port, proto) = key.split_once('/').unwrap_or((key, "tcp"));
        let Ok(port) = port.parse::<u64>() else { continue };
        let ours: Vec<Value> = meta.ports.iter().filter(|p| p.0 == port && p.1 == proto).map(|p| json!({ "HostIp": p.2, "HostPort": p.3.to_string() })).collect();
        if !ours.is_empty() && bindings.is_array() {
            *bindings = Value::Array(ours);
        }
    }
}

/// `GET /containers/json`: ports and mounts as this PC sees them.
pub fn rewrite_list(value: &mut Value, assigned: &Assigned) {
    for item in value.as_array_mut().into_iter().flatten() {
        let found = item.get("Id").and_then(Value::as_str).and_then(|id| assigned.get(id));
        let Some(meta) = meta(item.get("Labels"), found) else { continue };
        if let Some(ports) = item.get_mut("Ports").and_then(Value::as_array_mut) {
            let mut out: Vec<Value> = Vec::new();
            for port in ports.iter() {
                let private = port.get("PrivatePort").and_then(Value::as_u64);
                let kind = port.get("Type").and_then(Value::as_str).unwrap_or("tcp");
                let public = port.get("PublicPort").and_then(Value::as_u64);
                let mapped = match (private, public) {
                    (Some(private), Some(public)) => meta.ports.iter().find(|p| p.0 == private && p.1 == kind && p.4 == public),
                    _ => None,
                };
                let entry = match mapped {
                    Some(p) => json!({ "IP": p.2, "PrivatePort": p.0, "PublicPort": p.3, "Type": p.1 }),
                    None => port.clone(),
                };
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
            *ports = out;
        }
        rewrite_mounts(item.get_mut("Mounts"), &meta);
    }
}

/// `GET /containers/{id}/json`: ports and mounts as this PC sees them.
pub fn rewrite_inspect(value: &mut Value, assigned: &Assigned) {
    let found = value.get("Id").and_then(Value::as_str).and_then(|id| assigned.get(id));
    let Some(meta) = meta(value.pointer("/Config/Labels"), found) else { return };
    rewrite_port_map(value.pointer_mut("/NetworkSettings/Ports"), &meta);
    rewrite_port_map(value.pointer_mut("/HostConfig/PortBindings"), &meta);
    rewrite_mounts(value.get_mut("Mounts"), &meta);
}

#[cfg(test)]
mod tests {
    use super::*;

    const META: &str = r#"{"V1":{"Flags":0,"Image":"busybox:1.37","InitProcessFlags":0,"Ports":[{"BindingAddress":"127.0.0.1","ContainerPort":80,"Family":2,"HostPort":18999,"Protocol":6,"VmPort":20002}],"RestartPolicy":0,"RestartPolicyMaximumRetryCount":0,"StateStorage":1,"Volumes":[{"ContainerPath":"/winx","CreateSourceIfMissing":true,"HostPath":"C:\\Users\\me\\src","ParentVMPath":"/mnt/{cf0bbc81-f8be-40e1-a333-0cd798025c0a}","ReadOnly":false,"SourceFilename":""}]}}"#;

    #[test]
    fn lists_show_the_ports_and_folders_on_this_pc() {
        let mut list = json!([{
            "Id": "c612", "Labels": { META_LABEL: META, "x": "y" },
            "Ports": [{"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 20002, "Type": "tcp"}, {"IP": "::", "PrivatePort": 80, "PublicPort": 20002, "Type": "tcp"}],
            "Mounts": [{"Type": "bind", "Source": "/mnt/{cf0bbc81-f8be-40e1-a333-0cd798025c0a}", "Destination": "/winx"}]
        }, {"Id": "raw", "Labels": {}, "Ports": [{"IP": "0.0.0.0", "PrivatePort": 1, "PublicPort": 2, "Type": "tcp"}]}]);
        rewrite_list(&mut list, &Assigned::new());
        assert_eq!(list[0]["Ports"], json!([{"IP": "127.0.0.1", "PrivatePort": 80, "PublicPort": 18999, "Type": "tcp"}]));
        assert_eq!(list[0]["Mounts"][0]["Source"], r"C:\Users\me\src");
        assert_eq!(list[1]["Ports"][0]["PublicPort"], 2, "containers wslc didn't make are left alone");
    }

    #[test]
    fn inspects_show_the_ports_and_folders_on_this_pc() {
        let mut info = json!({
            "Config": { "Labels": { META_LABEL: META } },
            "HostConfig": { "PortBindings": { "80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "20002"}] } },
            "NetworkSettings": { "Ports": { "80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "20002"}, {"HostIp": "::", "HostPort": "20002"}], "443/tcp": null } },
            "Mounts": [{"Type": "bind", "Source": "/mnt/{cf0bbc81-f8be-40e1-a333-0cd798025c0a}", "Destination": "/winx"}]
        });
        rewrite_inspect(&mut info, &Assigned::new());
        let expected = json!([{"HostIp": "127.0.0.1", "HostPort": "18999"}]);
        assert_eq!(info["NetworkSettings"]["Ports"]["80/tcp"], expected);
        assert_eq!(info["HostConfig"]["PortBindings"]["80/tcp"], expected);
        assert_eq!(info["NetworkSettings"]["Ports"]["443/tcp"], Value::Null);
        assert_eq!(info["Mounts"][0]["Source"], r"C:\Users\me\src");
    }

    /// `-p 8080` (Testcontainers publishes every port this way): the label keeps HostPort 0, and
    /// `wslc inspect` has the port it chose.
    #[test]
    fn ports_published_without_a_host_port_show_the_one_wslc_chose() {
        let label = r#"{"V1":{"Ports":[{"BindingAddress":"127.0.0.1","ContainerPort":8080,"Family":2,"HostPort":0,"Protocol":6,"VmPort":20003}],"Volumes":[]}}"#;
        let inspect = json!({
            "Id": "69ae539dfcc2",
            "Config": { "Labels": { META_LABEL: label } },
            "HostConfig": { "PortBindings": { "8080/tcp": [{"HostIp": "", "HostPort": ""}] } },
            "NetworkSettings": { "Ports": { "8080/tcp": [{"HostIp": "0.0.0.0", "HostPort": "20003"}] } }
        });
        assert_eq!(unassigned(&inspect), ["69ae539dfcc2"]);
        let ports = assigned_ports(r#"[{"Id":"69ae539dfcc2","Ports":{"8080/tcp":[{"HostIp":"127.0.0.1","HostPort":"57833"}]}}]"#);
        assert_eq!(ports, [(8080, "tcp".to_string(), 57833)]);
        let assigned = Assigned::from([("69ae539dfcc2".to_string(), ports)]);

        let mut info = inspect.clone();
        rewrite_inspect(&mut info, &assigned);
        assert_eq!(info["NetworkSettings"]["Ports"]["8080/tcp"], json!([{"HostIp": "127.0.0.1", "HostPort": "57833"}]));

        let mut list = json!([{"Id": "69ae539dfcc2", "Labels": { META_LABEL: label }, "Ports": [{"IP": "0.0.0.0", "PrivatePort": 8080, "PublicPort": 20003, "Type": "tcp"}]}]);
        assert_eq!(unassigned(&list), ["69ae539dfcc2"]);
        rewrite_list(&mut list, &assigned);
        assert_eq!(list[0]["Ports"], json!([{"IP": "127.0.0.1", "PrivatePort": 8080, "PublicPort": 57833, "Type": "tcp"}]));
    }

    #[test]
    fn errors_keep_dockers_status_codes() {
        let status = |message: &str| cli_error(EngineError::Command { message: message.into(), detail: None }).status();
        assert_eq!(status("No such image: hello-world:linux"), StatusCode::NOT_FOUND);
        assert_eq!(status(r#"Conflict. The container name "/web" is already in use by container "62ff""#), StatusCode::CONFLICT);
        assert_eq!(status("Container abc is not running"), StatusCode::CONFLICT);
        assert_eq!(status("Something else"), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(container_ref("web-1"), Some("web-1"));
        assert_eq!(container_ref("--force"), None);
    }
}
