//! A Docker create request as `container create` arguments (`POST /containers/create`).
//!
//! What Apple's containers can't do changes what the container does, so it's refused with the
//! reason; settings that only tune behavior (restart policies, health checks, log drivers) are
//! dropped with a warning in the response, the way Docker reports options it ignores. Steps that
//! need the engine (free host ports, named volumes Docker would create, the Docker socket) are left
//! to the handler as fields of the plan.

use serde_json::{Map, Value, json};

use super::convert::{LABEL_DOCKER, LABEL_HOSTS, apple_network};

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// `create` and its options, before any the handler adds.
    pub flags: Vec<String>,
    /// The image, then the command's arguments.
    pub tail: Vec<String>,
    pub warnings: Vec<String>,
    /// Ports published without a host port: (host IP, container port, protocol).
    pub random_ports: Vec<(Option<String>, u16, String)>,
    /// `PublishAllPorts`: publish every exposed port on a free one.
    pub publish_all: bool,
    /// Ports the request exposes, for `PublishAllPorts` (the image's are added by the handler).
    pub exposed: Vec<(u16, String)>,
    /// Named volumes to create first, as Docker does when a container mounts one.
    pub volumes: Vec<String>,
    /// Asked for the Docker socket (Testcontainers' Ryuk, extensions). Apple's VMs can't share a
    /// socket from this Mac, so the handler gives the container `DOCKER_HOST` instead.
    pub docker_socket: bool,
    /// The networks the container joins, by Apple's name.
    pub networks: Vec<String>,
}

const SOCKETS: &[&str] = &["/var/run/docker.sock", "/run/docker.sock", "/var/run/docker.sock.raw"];

fn is_socket(path: &str) -> bool {
    SOCKETS.iter().any(|s| path.trim_start_matches('/') == s.trim_start_matches('/'))
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn truthy(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn not_empty(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    }
}

/// A list field that clients send as an array or a single string.
fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// A value that becomes one positional argument: never an option.
fn operand(value: &str, what: &str) -> Result<String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("“{value}” isn't a valid {what}."));
    }
    Ok(value.to_string())
}

/// Testcontainers' resource reaper, from Docker Hub or a mirror.
pub fn is_ryuk(image: &str) -> bool {
    let image = image.split('@').next().unwrap_or_default();
    let repo = match image.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => repo,
        _ => image,
    };
    repo == "testcontainers/ryuk" || repo.ends_with("/testcontainers/ryuk")
}

/// `80/tcp` → (80, "tcp").
fn port_key(key: &str) -> Result<(String, String)> {
    let (number, proto) = key.split_once('/').unwrap_or((key, "tcp"));
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '-') || !matches!(proto, "tcp" | "udp") {
        return Err(format!("“{key}” isn't a port Apple containers can publish."));
    }
    Ok((number.to_string(), proto.to_string()))
}

fn range(spec: &str) -> Result<(u16, u16)> {
    let parse = |p: &str| p.parse::<u16>().map_err(|_| format!("“{spec}” isn't a port."));
    match spec.split_once('-') {
        Some((a, b)) => {
            let (a, b) = (parse(a)?, parse(b)?);
            if b < a || b - a > 1000 { Err(format!("“{spec}” isn't a port range.")) } else { Ok((a, b)) }
        }
        None => parse(spec).map(|p| (p, p)),
    }
}

/// Bytes as Apple's size option, in whole MiB (Apple's granularity), rounded up.
fn mib(bytes: u64) -> String {
    format!("{}M", bytes.div_ceil(1 << 20).max(1))
}

/// What Apple's DNS needs from the rest of the engine: its default domain, and the names other
/// containers hold, since Apple keeps each exact name unique across every container.
#[derive(Default)]
pub struct Dns<'a> {
    pub domain: Option<&'a str>,
    pub taken: &'a [String],
}

/// A name as one DNS label: `shop_default` is `shop-default`.
pub fn dns_label(name: &str) -> String {
    let label: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    label.trim_matches('-').chars().take(63).collect()
}

pub fn plan(body: &Value, name: Option<&str>, platform: Option<&str>, dns: &Dns) -> Result<Plan> {
    let empty = Map::new();
    let config = body.as_object().unwrap_or(&empty);
    let host = config.get("HostConfig").and_then(Value::as_object).unwrap_or(&empty);
    let mut p = Plan { flags: vec!["create".into()], ..Default::default() };
    let image = operand(text(config, "Image").ok_or("The request has no image.")?, "image")?;
    let flag = |p: &mut Plan, name: &str, value: String| p.flags.extend([name.to_string(), value]);
    let name = name.map(|n| n.trim_start_matches('/')).filter(|n| !n.is_empty());

    if let Some(name) = name {
        let valid = name.len() <= 63 && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        if !valid {
            return Err(format!("“{name}” isn't a name Apple containers accept: up to 63 letters, numbers, _ . and -, starting with a letter or number."));
        }
        flag(&mut p, "--name", name.to_string());
    }
    if let Some(platform) = platform.filter(|p| !p.is_empty()) {
        flag(&mut p, "--platform", operand(platform, "platform")?);
    }

    // Changes what the container can do, so refused rather than ignored.
    let refuse = |what: &str| Err::<Plan, String>(format!("Apple containers can't {what}, so Quayside didn't create this container."));
    if truthy(host, "Privileged") {
        if !is_ryuk(&image) {
            return refuse("run privileged containers");
        }
        p.warnings.push("Apple containers can't run privileged containers; Ryuk runs without, since it only needs the Docker API.".into());
    }
    if not_empty(host.get("Devices")) {
        return refuse("pass devices into containers");
    }
    for (key, what) in [("PidMode", "share process namespaces"), ("UTSMode", "share the host's UTS namespace"), ("UsernsMode", "change the user namespace")] {
        if let Some(mode) = text(host, key) {
            return refuse(&format!("{what} ({key}: {mode})"));
        }
    }
    if let Some(mode) = text(host, "IpcMode").filter(|m| !matches!(*m, "private" | "shareable" | "none")) {
        return refuse(&format!("share IPC namespaces (IpcMode: {mode})"));
    }
    if not_empty(host.get("VolumesFrom")) {
        return refuse("mount another container's volumes (VolumesFrom)");
    }
    if not_empty(host.get("Sysctls")) {
        return refuse("set kernel parameters (Sysctls)");
    }

    // Ignored with a warning, as Docker reports options a platform doesn't support.
    if let Some(policy) = host.get("RestartPolicy").and_then(Value::as_object).and_then(|p| text(p, "Name")).filter(|n| *n != "no") {
        p.warnings.push(format!("Apple containers don't restart containers by themselves; the {policy} restart policy was ignored."));
    }
    if config.get("Healthcheck").and_then(Value::as_object).and_then(|h| h.get("Test")).is_some_and(|t| not_empty(Some(t)) && strings(Some(t)).first().map(String::as_str) != Some("NONE")) {
        p.warnings.push("Apple containers don't run health checks; the health check was ignored.".into());
    }
    if host.get("LogConfig").and_then(Value::as_object).and_then(|l| text(l, "Type")).is_some_and(|t| !matches!(t, "json-file" | "local" | "")) {
        p.warnings.push("Apple containers keep their own logs; the log driver was ignored.".into());
    }
    if text(config, "Hostname").is_some() {
        p.warnings.push("Apple containers name the host after the container; Hostname was ignored.".into());
    }
    if not_empty(host.get("SecurityOpt")) {
        p.warnings.push("Apple containers have no security options; SecurityOpt was ignored.".into());
    }

    for env in strings(config.get("Env")) {
        flag(&mut p, "--env", env);
    }
    let mut labels: Map<String, Value> = config.get("Labels").and_then(Value::as_object).cloned().unwrap_or_default();
    labels.remove(LABEL_DOCKER);
    labels.remove(LABEL_HOSTS);
    for (key, value) in &labels {
        flag(&mut p, "--label", format!("{key}={}", value.as_str().unwrap_or_default()));
    }
    if let Some(dir) = text(config, "WorkingDir") {
        flag(&mut p, "--workdir", dir.to_string());
    }
    if let Some(user) = text(config, "User") {
        flag(&mut p, "--user", user.to_string());
    }
    let tty = truthy(config, "Tty");
    if tty {
        p.flags.push("--tty".into());
    }
    if truthy(config, "OpenStdin") {
        p.flags.push("--interactive".into());
    }

    // Apple keeps one executable and its arguments; Docker keeps an entrypoint and a command.
    let entrypoint = strings(config.get("Entrypoint"));
    let cmd = strings(config.get("Cmd"));
    let reset = matches!(config.get("Entrypoint"), Some(Value::Array(a)) if a.len() == 1 && a[0] == "");
    let mut args = Vec::new();
    match (entrypoint.first().filter(|e| !e.is_empty()), reset) {
        (Some(executable), _) => {
            flag(&mut p, "--entrypoint", executable.clone());
            args.extend(entrypoint[1..].iter().cloned());
            args.extend(cmd.iter().cloned());
        }
        (None, true) if !cmd.is_empty() => {
            flag(&mut p, "--entrypoint", cmd[0].clone());
            args.extend(cmd[1..].iter().cloned());
        }
        _ => args.extend(cmd.iter().cloned()),
    }
    let auto_remove = truthy(host, "AutoRemove");
    if auto_remove {
        p.flags.push("--rm".into());
    }
    let meta = json!({"Entrypoint": if reset { json!([""]) } else { json!(entrypoint) }, "Cmd": cmd, "Tty": tty, "AutoRemove": auto_remove});
    flag(&mut p, "--label", format!("{LABEL_DOCKER}={meta}"));

    let extra_hosts = strings(host.get("ExtraHosts"));
    if !extra_hosts.is_empty() {
        for h in &extra_hosts {
            if !h.contains(':') && !h.contains('=') {
                return Err(format!("“{h}” isn't a host entry; use name:address."));
            }
        }
        flag(&mut p, "--label", format!("{LABEL_HOSTS}={}", serde_json::to_string(&extra_hosts).unwrap_or_default()));
    }

    // Mounts: folders on this Mac, named volumes, tmpfs.
    let mount = |p: &mut Plan, kind: &str, source: &str, target: &str, read_only: bool| -> Result<()> {
        let target = operand(target, "mount target")?;
        if !target.starts_with('/') {
            return Err(format!("“{target}” isn't an absolute path in the container."));
        }
        match kind {
            // Testcontainers binds whatever socket DOCKER_HOST names onto /var/run/docker.sock.
            "bind" if is_socket(source) || is_socket(&target) => {
                p.docker_socket = true;
            }
            "bind" => {
                if !source.starts_with('/') {
                    return Err(format!("“{source}” isn't a folder on this Mac; give its absolute path."));
                }
                let ro = if read_only { ":ro" } else { "" };
                p.flags.extend(["--volume".into(), format!("{source}:{target}{ro}")]);
            }
            "volume" => {
                let name = if source.is_empty() { None } else { Some(operand(source, "volume name")?) };
                match name {
                    Some(name) => {
                        if !p.volumes.contains(&name) {
                            p.volumes.push(name.clone());
                        }
                        let ro = if read_only { ":ro" } else { "" };
                        p.flags.extend(["--volume".into(), format!("{name}:{target}{ro}")]);
                    }
                    // An anonymous volume: a tmpfs keeps the container's writes off its image.
                    None => {
                        p.warnings.push(format!("Apple containers have no anonymous volumes; {target} is a tmpfs instead."));
                        p.flags.extend(["--tmpfs".into(), target]);
                    }
                }
            }
            "tmpfs" => p.flags.extend(["--tmpfs".into(), target]),
            other => return Err(format!("Apple containers can't mount {other} mounts.")),
        }
        Ok(())
    };
    for bind in strings(host.get("Binds")) {
        let mut parts = bind.splitn(3, ':');
        let (source, target, mode) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        if target.is_empty() {
            mount(&mut p, "volume", "", source, false)?;
            continue;
        }
        let read_only = mode.split(',').any(|m| m == "ro");
        let kind = if source.starts_with('/') { "bind" } else { "volume" };
        mount(&mut p, kind, source, target, read_only)?;
    }
    for m in host.get("Mounts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
        let kind = text(m, "Type").unwrap_or("volume");
        mount(&mut p, kind, text(m, "Source").unwrap_or_default(), text(m, "Target").unwrap_or_default(), truthy(m, "ReadOnly"))?;
    }
    if let Some(tmpfs) = host.get("Tmpfs").and_then(Value::as_object) {
        for path in tmpfs.keys() {
            mount(&mut p, "tmpfs", "", path, false)?;
        }
    }
    for volume in config.get("Volumes").and_then(Value::as_object).into_iter().flat_map(|v| v.keys()) {
        if !p.flags.iter().any(|f| f.ends_with(&format!(":{volume}")) || f == volume) {
            mount(&mut p, "volume", "", volume, false)?;
        }
    }

    // Ports.
    for key in config.get("ExposedPorts").and_then(Value::as_object).into_iter().flat_map(|e| e.keys()) {
        let (number, proto) = port_key(key)?;
        let (a, b) = range(&number)?;
        for port in a..=b {
            p.exposed.push((port, proto.clone()));
        }
    }
    if let Some(bindings) = host.get("PortBindings").and_then(Value::as_object) {
        let mut keys: Vec<&String> = bindings.keys().collect();
        keys.sort();
        for key in keys {
            let (number, proto) = port_key(key)?;
            for target in bindings[key].as_array().into_iter().flatten().filter_map(Value::as_object) {
                let ip = text(target, "HostIp").filter(|ip| *ip != "0.0.0.0" && *ip != "::").map(str::to_string);
                if ip.as_deref().is_some_and(|ip| ip.parse::<std::net::IpAddr>().is_err()) {
                    return Err(format!("“{}” isn't an IP address.", ip.unwrap_or_default()));
                }
                let host_port = text(target, "HostPort").unwrap_or_default();
                let (ca, cb) = range(&number)?;
                if host_port.is_empty() || host_port == "0" {
                    for port in ca..=cb {
                        p.random_ports.push((ip.clone(), port, proto.clone()));
                    }
                    continue;
                }
                let (ha, hb) = range(host_port)?;
                if hb - ha != cb - ca {
                    return Err(format!("{host_port} and {number} aren't the same number of ports."));
                }
                let prefix = ip.as_deref().map(|ip| if ip.contains(':') { format!("[{ip}]:") } else { format!("{ip}:") }).unwrap_or_default();
                for i in 0..=(cb - ca) {
                    p.flags.extend(["--publish".into(), format!("{prefix}{}:{}/{proto}", ha + i, ca + i)]);
                }
            }
        }
    }
    p.publish_all = truthy(host, "PublishAllPorts");

    // Networks: the mode names the first; NetworkingConfig adds aliases and more.
    let endpoints = body.pointer("/NetworkingConfig/EndpointsConfig").and_then(Value::as_object).cloned().unwrap_or_default();
    let mode = text(host, "NetworkMode").unwrap_or("default");
    if matches!(mode, "host" | "none") || mode.starts_with("container:") {
        return refuse(&format!("use the {mode} network mode"));
    }
    let mut networks: Vec<String> = Vec::new();
    if !matches!(mode, "default" | "bridge") {
        networks.push(mode.to_string());
    }
    for name in endpoints.keys() {
        if !networks.contains(name) && !matches!(name.as_str(), "default" | "bridge") {
            networks.push(name.clone());
        }
    }
    // Docker's aliases belong to one network, and Apple's names to every container, so an alias
    // without a dot is qualified with its network, and with Apple's DNS domain when there is one.
    // With a domain, the network is a search domain too, so `web` finds `web.<network>.<domain>`;
    // without one Apple's containers can't find each other by name at all.
    let domain = dns.domain.map(|d| d.trim_matches('.')).filter(|d| !d.is_empty());
    let mut search: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut unresolvable = false;
    for network in &networks {
        let endpoint = endpoints.get(network).and_then(Value::as_object);
        let mut spec = operand(apple_network(network), "network")?;
        let suffix = match domain {
            Some(d) => format!("{}.{d}", dns_label(network)),
            None => dns_label(network),
        };
        let mut aliases = strings(endpoint.and_then(|e| e.get("Aliases")));
        // Docker also answers a container's own name on the networks it joins.
        aliases.extend(name.map(str::to_string));
        let mut added: Vec<String> = Vec::new();
        for alias in aliases {
            if alias.contains(',') || alias.contains('=') {
                return Err(format!("“{alias}” isn't a network alias."));
            }
            let qualified = if alias.contains('.') { alias.to_ascii_lowercase() } else { format!("{}.{suffix}", dns_label(&alias)) };
            if qualified.starts_with('.') || added.contains(&qualified) || added.len() == 32 {
                continue;
            }
            if dns.taken.contains(&qualified) {
                skipped.push(alias);
                continue;
            }
            spec.push_str(&format!(",alias={qualified}"));
            added.push(qualified);
        }
        unresolvable |= !added.is_empty() && domain.is_none();
        if domain.is_some() {
            search.push(suffix);
        }
        if let Some(mac) = endpoint.and_then(|e| text(e, "MacAddress")) {
            spec.push_str(&format!(",mac={mac}"));
        }
        p.flags.extend(["--network".into(), spec]);
        p.networks.push(apple_network(network).to_string());
    }
    if let (Some(domain), false) = (domain, search.is_empty()) {
        search.push(domain.to_string());
    }
    if p.networks.is_empty() {
        p.networks.push("default".into());
    }
    if unresolvable {
        p.warnings.push(
            "Apple containers find each other by name only under a DNS domain, so names like this container's aliases don't resolve yet. Set one up as Apple's networking guide describes (a [dns] domain in ~/.config/container/config.toml, then sudo container system dns create), and recreate the container.".into(),
        );
    }
    if !skipped.is_empty() {
        p.warnings.push(format!("Apple keeps each name unique across every container, and another container already has {}, so this one doesn't.", skipped.join(", ")));
    }

    // Resources.
    let nano = host.get("NanoCpus").and_then(Value::as_u64).unwrap_or(0);
    let quota = host.get("CpuQuota").and_then(Value::as_i64).unwrap_or(0);
    let period = host.get("CpuPeriod").and_then(Value::as_i64).unwrap_or(100_000).max(1);
    let cpus = if nano > 0 { nano.div_ceil(1_000_000_000) } else if quota > 0 { (quota as u64).div_ceil(period as u64) } else { 0 };
    if cpus > 0 {
        flag(&mut p, "--cpus", cpus.to_string());
    }
    if let Some(memory) = host.get("Memory").and_then(Value::as_u64).filter(|m| *m > 0) {
        flag(&mut p, "--memory", mib(memory));
    }
    if let Some(shm) = host.get("ShmSize").and_then(Value::as_u64).filter(|m| *m > 0) {
        flag(&mut p, "--shm-size", mib(shm));
    }
    for cap in strings(host.get("CapAdd")) {
        flag(&mut p, "--cap-add", cap);
    }
    for cap in strings(host.get("CapDrop")) {
        flag(&mut p, "--cap-drop", cap);
    }
    for dns in strings(host.get("Dns")) {
        flag(&mut p, "--dns", dns);
    }
    for search in strings(host.get("DnsSearch")).into_iter().chain(search) {
        flag(&mut p, "--dns-search", search);
    }
    for option in strings(host.get("DnsOptions")) {
        flag(&mut p, "--dns-option", option);
    }
    for limit in host.get("Ulimits").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
        let (Some(name), Some(soft)) = (text(limit, "Name"), limit.get("Soft").and_then(Value::as_i64)) else { continue };
        let hard = limit.get("Hard").and_then(Value::as_i64).unwrap_or(soft);
        flag(&mut p, "--ulimit", format!("{name}={soft}:{hard}"));
    }
    if truthy(host, "ReadonlyRootfs") {
        p.flags.push("--read-only".into());
    }
    if truthy(host, "Init") {
        p.flags.push("--init".into());
    }

    p.tail.push(image);
    p.tail.extend(args);
    Ok(p)
}

/// `name:address` entries for `/etc/hosts`; `host-gateway` is this Mac as the container reaches it.
pub fn hosts_lines(extra: &[String], gateway: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(gateway) = gateway {
        lines.push(format!("{gateway}\thost.docker.internal"));
    }
    for entry in extra {
        let Some((name, address)) = entry.split_once(':').or_else(|| entry.split_once('=')) else { continue };
        let address = if address == "host-gateway" {
            match gateway {
                Some(g) => g,
                None => continue,
            }
        } else {
            address
        };
        lines.push(format!("{address}\t{name}"));
    }
    lines
}
