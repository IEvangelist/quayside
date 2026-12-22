//! Apple's `container` JSON as Docker's: container lists and inspects, images, networks, volumes
//! and stats. Pure functions over the CLI's output (`container list --format json` and friends),
//! tested against output recorded from `container` 1.8.0 in `tests/fixtures/apple-container`.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Label holding the `ExtraHosts` a create asked for; Apple's CLI has no `--add-host`, so Quayside
/// writes them into `/etc/hosts` after each start.
pub const LABEL_HOSTS: &str = "dev.quayside.extra-hosts";
/// Label holding what a create asked for that Apple's configuration doesn't keep as Docker does:
/// `Entrypoint` and `Cmd` (Apple folds them into one executable and its arguments), `Tty` and
/// `AutoRemove`.
pub const LABEL_DOCKER: &str = "dev.quayside.docker";
/// Marks a container that asked for the Docker socket: only these may use the Docker API Quayside
/// opens for Apple's containers.
pub const LABEL_DOCKER_API: &str = "dev.quayside.docker-api";

/// Docker's name for Apple's default network.
pub const DEFAULT_NETWORK: &str = "bridge";

fn s<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path).and_then(Value::as_str)
}

fn u(v: &Value, path: &str) -> Option<u64> {
    v.pointer(path).and_then(Value::as_u64)
}

fn arr<'a>(v: &'a Value, path: &str) -> &'a [Value] {
    v.pointer(path).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// Seconds since 1970 from an RFC 3339 date, 0 when missing.
pub fn epoch(date: Option<&str>) -> i64 {
    date.and_then(|d| OffsetDateTime::parse(d, &Rfc3339).ok()).map_or(0, |t| t.unix_timestamp())
}

fn rfc3339(date: Option<&str>) -> String {
    date.and_then(|d| OffsetDateTime::parse(d, &Rfc3339).ok()).and_then(|t| t.format(&Rfc3339).ok()).unwrap_or_else(|| "0001-01-01T00:00:00Z".into())
}

/// `docker.io/library/alpine:3.21` as Docker shows it: `alpine:3.21`.
pub fn short_reference(reference: &str) -> String {
    let r = reference.strip_prefix("docker.io/").unwrap_or(reference);
    r.strip_prefix("library/").unwrap_or(r).to_string()
}

/// The repository part of a reference, without its tag or digest.
pub fn repository(reference: &str) -> &str {
    let no_digest = reference.split('@').next().unwrap_or(reference);
    match no_digest.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => repo,
        _ => no_digest,
    }
}

/// A reference as Apple names images: `alpine` is `docker.io/library/alpine:latest`.
pub fn full_reference(reference: &str) -> String {
    let (name, digest) = match reference.split_once('@') {
        Some((name, digest)) => (name, format!("@{digest}")),
        None => (reference, String::new()),
    };
    let (name, tag) = match name.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n, Some(t)),
        _ => (name, None),
    };
    let first = name.split('/').next().unwrap_or_default();
    let has_registry = name.contains('/') && (first.contains('.') || first.contains(':') || first == "localhost");
    let path = if has_registry { name.split_once('/').map_or("", |(_, p)| p) } else { name };
    let registry = if has_registry { first } else { "docker.io" };
    let path = if registry == "docker.io" && !path.contains('/') { format!("library/{path}") } else { path.to_string() };
    let tag = match tag {
        Some(t) => format!(":{t}"),
        None if digest.is_empty() => ":latest".into(),
        None => String::new(),
    };
    format!("{registry}/{path}{tag}{digest}")
}

/// Apple's network name as Docker clients know it.
pub fn network_name(apple: &str) -> &str {
    if apple == "default" { DEFAULT_NETWORK } else { apple }
}

/// A Docker network name as Apple knows it.
pub fn apple_network(docker: &str) -> &str {
    if matches!(docker, "bridge" | "default") { "default" } else { docker }
}

/// When the container last started, if it has.
pub fn started(container: &Value) -> Option<&str> {
    s(container, "/status/startedDate")
}

/// The container's state in Docker's words. Apple says `stopped` for one that never ran, which
/// Docker calls `created`.
pub fn state(container: &Value) -> &'static str {
    match s(container, "/status/state").unwrap_or_default() {
        "running" | "stopping" => "running",
        "stopped" if s(container, "/status/startedDate").is_none() => "created",
        "stopped" => "exited",
        _ => "created",
    }
}

fn labels(container: &Value) -> Map<String, Value> {
    container.pointer("/configuration/labels").and_then(Value::as_object).cloned().unwrap_or_default()
}

/// What the create request asked for that Apple's configuration doesn't keep.
fn docker_meta(container: &Value) -> Value {
    labels(container).get(LABEL_DOCKER).and_then(Value::as_str).and_then(|raw| serde_json::from_str(raw).ok()).unwrap_or(Value::Null)
}

/// Labels as clients set them, without Quayside's own.
pub fn visible_labels(container: &Value) -> Map<String, Value> {
    let mut l = labels(container);
    l.remove(LABEL_DOCKER);
    l.remove(LABEL_HOSTS);
    l.remove(LABEL_DOCKER_API);
    l
}

/// Whether a running container that asked for the Docker socket has this address.
pub fn may_use_docker_api(container: &Value, ip: &str) -> bool {
    state(container) == "running" && labels(container).contains_key(LABEL_DOCKER_API) && attachments(container).iter().any(|a| a.ip == ip)
}

/// The `ExtraHosts` the create asked for, as `name:address`.
pub fn extra_hosts(container: &Value) -> Vec<String> {
    labels(container).get(LABEL_HOSTS).and_then(Value::as_str).and_then(|raw| serde_json::from_str(raw).ok()).unwrap_or_default()
}

/// Each published port, expanded from Apple's ranges: (container port, protocol, host IP, host port).
fn published(container: &Value) -> Vec<(u64, String, String, u64)> {
    let mut out = Vec::new();
    for p in arr(container, "/configuration/publishedPorts") {
        let (Some(container_port), Some(host_port)) = (u(p, "/containerPort"), u(p, "/hostPort")) else { continue };
        let count = u(p, "/count").unwrap_or(1).max(1);
        let proto = s(p, "/proto").unwrap_or("tcp").to_string();
        let ip = s(p, "/hostAddress").unwrap_or("0.0.0.0").to_string();
        for i in 0..count {
            out.push((container_port + i, proto.clone(), ip.clone(), host_port + i));
        }
    }
    out
}

/// A running container's network attachments.
struct Attached {
    network: String,
    ip: String,
    prefix: u64,
    gateway: String,
    mac: String,
}

fn attachments(container: &Value) -> Vec<Attached> {
    arr(container, "/status/networks")
        .iter()
        .filter_map(|a| {
            let network = s(a, "/network")?.to_string();
            // 1.8 writes `ipv4Address` and `ipv4Gateway`; earlier releases `address` and `gateway`.
            let cidr = s(a, "/ipv4Address").or_else(|| s(a, "/address")).unwrap_or_default();
            let (ip, prefix) = cidr.split_once('/').map_or((cidr, 0), |(ip, p)| (ip, p.parse().unwrap_or(0)));
            let gateway = s(a, "/ipv4Gateway").or_else(|| s(a, "/gateway")).unwrap_or_default().to_string();
            let mac = s(a, "/macAddress").unwrap_or_default().to_string();
            Some(Attached { network, ip: ip.to_string(), prefix, gateway, mac })
        })
        .collect()
}

/// The gateway of the container's first network: this Mac, as the container reaches it.
pub fn gateway(container: &Value) -> Option<String> {
    attachments(container).into_iter().map(|a| a.gateway).find(|g| !g.is_empty())
}

/// The networks a container was created on, by Apple's name.
pub fn network_names(container: &Value) -> Vec<String> {
    arr(container, "/configuration/networks").iter().filter_map(|n| s(n, "/network")).map(str::to_string).collect()
}

/// The DNS names a container's attachments claim beyond its hostname.
pub fn aliases(container: &Value) -> Vec<String> {
    arr(container, "/configuration/networks")
        .iter()
        .flat_map(|n| match n.pointer("/options/aliases") {
            Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect(),
            Some(Value::String(one)) => vec![one.to_ascii_lowercase()],
            _ => Vec::new(),
        })
        .collect()
}

fn networks_of(container: &Value) -> Map<String, Value> {
    let running = attachments(container);
    let id = s(container, "/id").unwrap_or_default();
    let mut out = Map::new();
    for n in arr(container, "/configuration/networks") {
        let Some(name) = s(n, "/network") else { continue };
        let attached = running.iter().find(|a| a.network == name);
        let aliases: Vec<Value> = match n.pointer("/options/aliases") {
            Some(Value::Array(list)) => list.clone(),
            Some(Value::String(one)) => vec![Value::String(one.clone())],
            _ => Vec::new(),
        };
        out.insert(
            network_name(name).to_string(),
            json!({
                "NetworkID": name,
                "EndpointID": attached.map(|_| format!("{id}-{name}")).unwrap_or_default(),
                "Aliases": aliases,
                "DNSNames": [s(n, "/options/hostname").unwrap_or(id)],
                "IPAddress": attached.map(|a| a.ip.clone()).unwrap_or_default(),
                "IPPrefixLen": attached.map_or(0, |a| a.prefix),
                "Gateway": attached.map(|a| a.gateway.clone()).unwrap_or_default(),
                "MacAddress": attached.map(|a| a.mac.clone()).unwrap_or_default(),
                "IPv6Gateway": "", "GlobalIPv6Address": "", "GlobalIPv6PrefixLen": 0,
            }),
        );
    }
    out
}

fn mounts_of(container: &Value) -> Vec<Value> {
    arr(container, "/configuration/mounts")
        .iter()
        .map(|m| {
            let options: Vec<&str> = arr(m, "/options").iter().filter_map(Value::as_str).collect();
            let rw = !options.contains(&"ro");
            let destination = s(m, "/destination").unwrap_or_default();
            let source = s(m, "/source").unwrap_or_default();
            if let Some(volume) = m.pointer("/type/volume") {
                json!({"Type": "volume", "Name": s(volume, "/name").unwrap_or_default(), "Source": source, "Destination": destination, "Driver": "local", "Mode": "", "RW": rw, "Propagation": ""})
            } else if m.pointer("/type/tmpfs").is_some() {
                json!({"Type": "tmpfs", "Source": "", "Destination": destination, "Mode": "", "RW": rw, "Propagation": ""})
            } else {
                json!({"Type": "bind", "Source": source, "Destination": destination, "Mode": "", "RW": rw, "Propagation": "rprivate"})
            }
        })
        .collect()
}

/// Whether the container's process has a terminal, so its output isn't split into streams.
pub fn tty(container: &Value) -> bool {
    docker_meta(container).get("Tty").and_then(Value::as_bool).or_else(|| container.pointer("/configuration/initProcess/terminal").and_then(Value::as_bool)).unwrap_or(false)
}

/// Entrypoint and command as Docker keeps them. Apple keeps one executable and its arguments;
/// Quayside's label has what the create asked for.
fn command(container: &Value) -> (Vec<Value>, Vec<Value>) {
    let meta = docker_meta(container);
    if meta.is_object() {
        let list = |key: &str| meta.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        return (list("Entrypoint"), list("Cmd"));
    }
    let executable = s(container, "/configuration/initProcess/executable").map(|e| vec![Value::String(e.to_string())]).unwrap_or_default();
    (executable, arr(container, "/configuration/initProcess/arguments").to_vec())
}

fn status_text(container: &Value, now: i64) -> String {
    match state(container) {
        "running" => format!("Up {}", human_duration(now - epoch(s(container, "/status/startedDate")))),
        "exited" => "Exited".into(),
        _ => "Created".into(),
    }
}

/// Docker's wording for how long something has run: `5 minutes`, `About an hour`.
fn human_duration(secs: i64) -> String {
    match secs.max(0) {
        0 => "Less than a second".into(),
        1 => "1 second".into(),
        s @ 2..60 => format!("{s} seconds"),
        60..120 => "About a minute".into(),
        s @ 120..3600 => format!("{} minutes", s / 60),
        3600..7200 => "About an hour".into(),
        s @ 7200..172_800 => format!("{} hours", s / 3600),
        s => format!("{} days", s / 86_400),
    }
}

fn first_network(container: &Value) -> String {
    network_name(arr(container, "/configuration/networks").first().and_then(|n| s(n, "/network")).unwrap_or("default")).to_string()
}

/// `GET /containers/json`: one item.
pub fn container_summary(container: &Value, now: i64) -> Value {
    let id = s(container, "/id").unwrap_or_default();
    let (entrypoint, cmd) = command(container);
    let command_line: Vec<&str> = entrypoint.iter().chain(&cmd).filter_map(Value::as_str).collect();
    let ports: Vec<Value> = published(container).into_iter().map(|(cp, proto, ip, hp)| json!({"IP": ip, "PrivatePort": cp, "PublicPort": hp, "Type": proto})).collect();
    json!({
        "Id": id,
        "Names": [format!("/{id}")],
        "Image": short_reference(s(container, "/configuration/image/reference").unwrap_or_default()),
        "ImageID": s(container, "/configuration/image/descriptor/digest").unwrap_or_default(),
        "Command": command_line.join(" "),
        "Created": epoch(s(container, "/configuration/creationDate")),
        "Ports": ports,
        "Labels": visible_labels(container),
        "State": state(container),
        "Status": status_text(container, now),
        "HostConfig": {"NetworkMode": first_network(container)},
        "NetworkSettings": {"Networks": networks_of(container)},
        "Mounts": mounts_of(container),
    })
}

fn user_of(container: &Value) -> String {
    match container.pointer("/configuration/initProcess/user") {
        Some(user) if user.get("raw").is_some() => s(user, "/raw/userString").unwrap_or_default().to_string(),
        Some(user) => match (u(user, "/id/uid"), u(user, "/id/gid")) {
            (Some(0), Some(0)) | (None, _) => String::new(),
            (Some(uid), Some(gid)) => format!("{uid}:{gid}"),
            (Some(uid), None) => uid.to_string(),
        },
        None => String::new(),
    }
}

/// `GET /containers/{id}/json`.
pub fn container_inspect(container: &Value) -> Value {
    let id = s(container, "/id").unwrap_or_default();
    let config = container.get("configuration").cloned().unwrap_or(Value::Null);
    let meta = docker_meta(container);
    let (entrypoint, cmd) = command(container);
    let state_name = state(container);
    let mut port_map = Map::new();
    let mut exposed = Map::new();
    for (cp, proto, ip, hp) in published(container) {
        let key = format!("{cp}/{proto}");
        exposed.insert(key.clone(), json!({}));
        if let Some(list) = port_map.entry(key).or_insert_with(|| json!([])).as_array_mut() {
            list.push(json!({"HostIp": ip, "HostPort": hp.to_string()}));
        }
    }
    let first = attachments(container).into_iter().next();
    let mounts = mounts_of(container);
    let binds: Vec<String> = mounts
        .iter()
        .filter(|m| m["Type"] == "bind" || m["Type"] == "volume")
        .map(|m| {
            let source = if m["Type"] == "volume" { m["Name"].as_str() } else { m["Source"].as_str() };
            let ro = if m["RW"] == false { ":ro" } else { "" };
            format!("{}:{}{ro}", source.unwrap_or_default(), m["Destination"].as_str().unwrap_or_default())
        })
        .collect();
    let tty = tty(container);
    let path = entrypoint.first().or(cmd.first()).and_then(Value::as_str).unwrap_or_default().to_string();
    let args: Vec<Value> = entrypoint.iter().chain(&cmd).skip(1).cloned().collect();
    let hostname = arr(container, "/configuration/networks").first().and_then(|n| s(n, "/options/hostname")).unwrap_or(id).to_string();
    json!({
        "Id": id,
        "Created": rfc3339(s(container, "/configuration/creationDate")),
        "Path": path,
        "Args": args,
        "State": {
            "Status": state_name,
            "Running": state_name == "running",
            "Paused": false,
            "Restarting": false,
            "OOMKilled": false,
            "Dead": false,
            "Pid": 0,
            "ExitCode": 0,
            "Error": "",
            "StartedAt": rfc3339(s(container, "/status/startedDate")),
            "FinishedAt": "0001-01-01T00:00:00Z",
        },
        "Image": s(container, "/configuration/image/descriptor/digest").unwrap_or_default(),
        "ResolvConfPath": "", "HostnamePath": "", "HostsPath": "", "LogPath": "",
        "Name": format!("/{id}"),
        "RestartCount": 0,
        "Driver": "apple",
        "Platform": s(container, "/configuration/platform/os").unwrap_or("linux"),
        "MountLabel": "", "ProcessLabel": "", "AppArmorProfile": "",
        "HostConfig": {
            "Binds": binds,
            "NetworkMode": first_network(container),
            "PortBindings": port_map,
            "RestartPolicy": {"Name": "no", "MaximumRetryCount": 0},
            "AutoRemove": meta.get("AutoRemove").and_then(Value::as_bool).unwrap_or(false),
            "CapAdd": config.get("capAdd").cloned().unwrap_or(json!([])),
            "CapDrop": config.get("capDrop").cloned().unwrap_or(json!([])),
            "Dns": config.pointer("/dns/nameservers").cloned().unwrap_or(json!([])),
            "DnsSearch": config.pointer("/dns/searchDomains").cloned().unwrap_or(json!([])),
            "ExtraHosts": extra_hosts(container),
            "Privileged": false,
            "ReadonlyRootfs": config.get("readOnly").and_then(Value::as_bool).unwrap_or(false),
            "Memory": u(&config, "/resources/memoryInBytes").unwrap_or(0),
            "NanoCpus": u(&config, "/resources/cpus").unwrap_or(0) * 1_000_000_000,
            "Init": config.get("useInit").and_then(Value::as_bool).unwrap_or(false),
            "LogConfig": {"Type": "apple", "Config": {}},
        },
        "GraphDriver": {"Name": "apple", "Data": {}},
        "Mounts": mounts,
        "Config": {
            "Hostname": hostname,
            "Domainname": "",
            "User": user_of(container),
            "AttachStdin": false, "AttachStdout": false, "AttachStderr": false,
            "ExposedPorts": exposed,
            "Tty": tty,
            "OpenStdin": false, "StdinOnce": false,
            "Env": arr(container, "/configuration/initProcess/environment"),
            "Cmd": cmd,
            "Image": short_reference(s(container, "/configuration/image/reference").unwrap_or_default()),
            "Volumes": null,
            "WorkingDir": s(container, "/configuration/initProcess/workingDirectory").unwrap_or("/"),
            "Entrypoint": entrypoint,
            "Labels": visible_labels(container),
            "StopSignal": config.get("stopSignal").and_then(Value::as_str).unwrap_or("SIGTERM"),
        },
        "NetworkSettings": {
            "Bridge": "", "SandboxID": "", "SandboxKey": "",
            "Ports": port_map,
            "IPAddress": first.as_ref().map(|a| a.ip.clone()).unwrap_or_default(),
            "IPPrefixLen": first.as_ref().map_or(0, |a| a.prefix),
            "Gateway": first.as_ref().map(|a| a.gateway.clone()).unwrap_or_default(),
            "MacAddress": first.as_ref().map(|a| a.mac.clone()).unwrap_or_default(),
            "Networks": networks_of(container),
        },
    })
}

/// The image variant for this Mac's platform, or the first Linux one.
pub fn variant<'a>(image: &'a Value, arch: &str) -> Option<&'a Value> {
    let variants = arr(image, "/variants");
    let linux = |v: &&Value| s(v, "/platform/os") == Some("linux");
    variants.iter().filter(linux).find(|v| s(v, "/platform/architecture") == Some(arch)).or_else(|| variants.iter().find(linux))
}

/// `sha256:<hex>`.
pub fn image_id(image: &Value) -> String {
    let id = s(image, "/id").or_else(|| s(image, "/configuration/descriptor/digest")).unwrap_or_default();
    format!("sha256:{}", id.trim_start_matches("sha256:"))
}

/// The reference Apple lists the image under, like `docker.io/library/alpine:3.21`.
pub fn image_reference(image: &Value) -> &str {
    s(image, "/configuration/name").or_else(|| s(image, "/reference")).unwrap_or_default()
}

/// `GET /images/json`: images by ID, each with every reference Apple lists for it.
pub fn image_summaries(images: &[Value], arch: &str) -> Vec<Value> {
    let mut by_id: BTreeMap<String, (Value, Vec<String>)> = BTreeMap::new();
    for image in images {
        let entry = by_id.entry(image_id(image)).or_insert_with(|| (image.clone(), Vec::new()));
        let reference = image_reference(image);
        if !reference.is_empty() {
            entry.1.push(short_reference(reference));
        }
    }
    by_id
        .into_iter()
        .map(|(id, (image, tags))| {
            let v = variant(&image, arch);
            let digest = s(&image, "/configuration/descriptor/digest").unwrap_or_default();
            let digests: Vec<String> = tags.iter().map(|t| format!("{}@{digest}", repository(t))).collect();
            json!({
                "Id": id,
                "ParentId": "",
                "RepoTags": tags,
                "RepoDigests": digests,
                "Created": epoch(v.and_then(|v| s(v, "/config/created")).or_else(|| s(&image, "/configuration/creationDate"))),
                "Size": v.and_then(|v| u(v, "/size")).unwrap_or(0),
                "SharedSize": -1,
                "Labels": v.and_then(|v| v.pointer("/config/config/Labels")).cloned().unwrap_or(json!({})),
                "Containers": -1,
            })
        })
        .collect()
}

/// `GET /images/{name}/json`, with `tags` every reference to the same image.
pub fn image_inspect(image: &Value, tags: &[String], arch: &str) -> Value {
    let v = variant(image, arch).cloned().unwrap_or(Value::Null);
    let config = v.pointer("/config/config").cloned().unwrap_or(json!({}));
    let digest = s(image, "/configuration/descriptor/digest").unwrap_or_default();
    let tags: Vec<String> = if tags.is_empty() { vec![short_reference(image_reference(image))] } else { tags.to_vec() };
    let field = |key: &str, default: Value| config.get(key).cloned().unwrap_or(default);
    json!({
        "Id": image_id(image),
        "RepoTags": tags,
        "RepoDigests": tags.iter().map(|t| format!("{}@{digest}", repository(t))).collect::<Vec<_>>(),
        "Parent": "",
        "Comment": "",
        "Created": rfc3339(s(&v, "/config/created").or_else(|| s(image, "/configuration/creationDate"))),
        "DockerVersion": "",
        "Author": s(&v, "/config/author").unwrap_or_default(),
        "Config": {
            "Hostname": "", "Domainname": "",
            "User": field("User", json!("")),
            "ExposedPorts": field("ExposedPorts", Value::Null),
            "Env": field("Env", json!([])),
            "Cmd": field("Cmd", Value::Null),
            "Entrypoint": field("Entrypoint", Value::Null),
            "WorkingDir": field("WorkingDir", json!("")),
            "Labels": field("Labels", Value::Null),
            "Volumes": field("Volumes", Value::Null),
            "StopSignal": field("StopSignal", Value::Null),
            "Image": "",
        },
        "Architecture": s(&v, "/platform/architecture").unwrap_or(arch),
        "Variant": s(&v, "/platform/variant"),
        "Os": s(&v, "/platform/os").unwrap_or("linux"),
        "Size": u(&v, "/size").unwrap_or(0),
        "GraphDriver": {"Name": "apple", "Data": {}},
        "RootFS": {"Type": "layers", "Layers": v.pointer("/config/rootfs/diff_ids").cloned().unwrap_or(json!([]))},
        "Metadata": {"LastTagTime": "0001-01-01T00:00:00Z"},
    })
}

/// `GET /images/{name}/history`, newest first.
pub fn image_history(image: &Value, arch: &str) -> Vec<Value> {
    let v = variant(image, arch).cloned().unwrap_or(Value::Null);
    let history = arr(&v, "/config/history");
    let id = image_id(image);
    let last = history.len().saturating_sub(1);
    history
        .iter()
        .enumerate()
        .rev()
        .map(|(i, h)| {
            json!({
                "Id": if i == last { id.clone() } else { "<missing>".to_string() },
                "Created": epoch(s(h, "/created")),
                "CreatedBy": s(h, "/created_by").unwrap_or_default(),
                "Tags": if i == last { json!([short_reference(image_reference(image))]) } else { Value::Null },
                "Size": 0,
                "Comment": s(h, "/comment").unwrap_or_default(),
            })
        })
        .collect()
}

/// `GET /networks/{id}`; `members` are the containers, so those attached show.
pub fn network_inspect(network: &Value, members: &[Value]) -> Value {
    let name = s(network, "/id").or_else(|| s(network, "/configuration/name")).unwrap_or_default();
    let mut containers = Map::new();
    for c in members {
        let id = s(c, "/id").unwrap_or_default();
        for a in attachments(c).into_iter().filter(|a| a.network == name) {
            containers.insert(id.to_string(), json!({"Name": id, "EndpointID": format!("{id}-{name}"), "MacAddress": a.mac, "IPv4Address": format!("{}/{}", a.ip, a.prefix), "IPv6Address": ""}));
        }
    }
    let mut labels = network.pointer("/configuration/labels").and_then(Value::as_object).cloned().unwrap_or_default();
    labels.remove("com.apple.container.resource.role");
    json!({
        "Name": network_name(name),
        "Id": name,
        "Created": rfc3339(s(network, "/configuration/creationDate")),
        "Scope": "local",
        "Driver": "bridge",
        "EnableIPv4": true,
        "EnableIPv6": s(network, "/status/ipv6Subnet").is_some(),
        "IPAM": {"Driver": "default", "Options": {}, "Config": [{"Subnet": s(network, "/status/ipv4Subnet").unwrap_or_default(), "Gateway": s(network, "/status/ipv4Gateway").unwrap_or_default()}]},
        "Internal": s(network, "/configuration/mode").is_some_and(|m| m != "nat"),
        "Attachable": true,
        "Ingress": false,
        "ConfigFrom": {"Network": ""},
        "ConfigOnly": false,
        "Containers": containers,
        "Options": network.pointer("/configuration/options").cloned().unwrap_or(json!({})),
        "Labels": labels,
    })
}

/// `GET /volumes/{name}`.
pub fn volume_inspect(volume: &Value) -> Value {
    let name = s(volume, "/configuration/name").or_else(|| s(volume, "/id")).unwrap_or_default();
    let mut options = volume.pointer("/configuration/options").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(size) = u(volume, "/configuration/sizeInBytes") {
        options.insert("size".into(), json!(size.to_string()));
    }
    json!({
        "Name": name,
        "Driver": s(volume, "/configuration/driver").unwrap_or("local"),
        "Mountpoint": s(volume, "/configuration/source").unwrap_or_default(),
        "CreatedAt": rfc3339(s(volume, "/configuration/creationDate")),
        "Labels": volume.pointer("/configuration/labels").cloned().unwrap_or(json!({})),
        "Scope": "local",
        "Options": options,
    })
}

fn nanos_rfc3339(ns: i64) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(ns as i128).ok().and_then(|t| t.format(&Rfc3339).ok()).unwrap_or_default()
}

/// One `container stats --format json` report as Docker's stats, with the previous sample (CPU
/// microseconds, when in nanoseconds) for the CPU percentage. Docker divides the container's CPU
/// time by the system's and multiplies by the CPU count; Quayside reports wall time times the CPU
/// count as the system's, so the result is the share of one CPU, as `docker stats` shows it.
pub fn stats(report: &Value, cpus: u64, at_ns: i64, previous: Option<(u64, i64)>, name: &str) -> Value {
    let usage_us = u(report, "/cpuUsageUsec").unwrap_or(0);
    let cpus = cpus.max(1);
    let system = |ns: i64| (ns.max(0) as u64).saturating_mul(cpus);
    let (pre_usage, pre_at) = previous.unwrap_or((usage_us, at_ns));
    let cpu = |usage: u64, at: i64| json!({"cpu_usage": {"total_usage": usage * 1000, "usage_in_kernelmode": 0, "usage_in_usermode": usage * 1000}, "system_cpu_usage": system(at), "online_cpus": cpus, "throttling_data": {}});
    json!({
        "name": format!("/{name}"),
        "id": s(report, "/id").unwrap_or(name),
        "read": nanos_rfc3339(at_ns),
        "preread": nanos_rfc3339(pre_at),
        "num_procs": 0,
        "pids_stats": {"current": u(report, "/numProcesses").unwrap_or(0)},
        "cpu_stats": cpu(usage_us, at_ns),
        "precpu_stats": cpu(pre_usage, pre_at),
        "memory_stats": {"usage": u(report, "/memoryUsageBytes").unwrap_or(0), "limit": u(report, "/memoryLimitBytes").unwrap_or(0), "stats": {}},
        "blkio_stats": {"io_service_bytes_recursive": [
            {"major": 0, "minor": 0, "op": "read", "value": u(report, "/blockReadBytes").unwrap_or(0)},
            {"major": 0, "minor": 0, "op": "write", "value": u(report, "/blockWriteBytes").unwrap_or(0)},
        ]},
        "networks": {"eth0": {"rx_bytes": u(report, "/networkRxBytes").unwrap_or(0), "tx_bytes": u(report, "/networkTxBytes").unwrap_or(0), "rx_packets": 0, "tx_packets": 0, "rx_errors": 0, "tx_errors": 0, "rx_dropped": 0, "tx_dropped": 0}},
    })
}
