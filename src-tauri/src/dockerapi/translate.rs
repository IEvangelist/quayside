//! Docker's `POST /containers/create` body as `wslc create` arguments.
//!
//! WSL Containers runs a real `dockerd`, but containers have to be created through `wslc` so it
//! sets up what Windows needs: published ports on this PC and folders from this PC. Everything
//! else in the request maps to a `wslc create` flag. Options WSL Containers can't honor and that
//! change what the container can do are refused with the reason; ones that don't matter to it
//! (logging drivers, scheduler hints) come back as the response's `Warnings`, as Docker does.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Where `ExtraHosts` are kept on the container, so every start can write them to `/etc/hosts`.
pub use crate::engine::hosts::{HOST_GATEWAY, LABEL_HOSTS};
/// Paths in WSL Containers' VM that the container mounts, mounted again on every start.
pub const LABEL_VM_BINDS: &str = "dev.quayside.vm-binds";
/// Where a single file from the VM is mounted inside the container; a symlink points at it.
pub const VM_FILE_ROOT: &str = "/run/quayside-vm";

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// `create` and its options, before the image.
    pub flags: Vec<String>,
    /// The image, then the command and its arguments.
    pub tail: Vec<String>,
    pub warnings: Vec<String>,
    /// Networks to join after creating, beyond the first.
    pub joins: Vec<Join>,
    /// Paths in WSL Containers' VM (not on this PC) to mount, like `/var/run/docker.sock`.
    pub vm_binds: Vec<VmBind>,
}

#[derive(Debug, PartialEq)]
pub struct Join {
    pub network: String,
    pub aliases: Vec<String>,
    pub ip: Option<String>,
}

#[derive(Debug, PartialEq, Clone)]
pub struct VmBind {
    pub source: String,
    pub target: String,
    pub read_only: bool,
}

impl VmBind {
    /// A short, stable name for the source, for its volume and its folder in the VM.
    pub fn hash(&self) -> String {
        let digest = Sha256::digest(self.source.as_bytes());
        digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
    }

    pub fn volume(&self) -> String {
        format!("quayside-vm-{}", self.hash())
    }

    pub fn file_name(&self) -> &str {
        self.source.rsplit('/').next().unwrap_or_default()
    }
}

type Result<T> = std::result::Result<T, String>;

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn int(map: &Map<String, Value>, key: &str) -> i64 {
    map.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn truthy(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn not_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
    }
}

/// A Docker duration (nanoseconds) as whole seconds for `wslc`, never rounding a set value to 0.
fn seconds(nanos: i64) -> Option<String> {
    (nanos > 0).then(|| format!("{}s", (nanos + 999_999_999) / 1_000_000_000))
}

fn mebibytes(bytes: i64) -> String {
    format!("{}m", (bytes + (1 << 20) - 1) >> 20)
}

/// Joins an exec-form command into one shell line, quoting each argument.
fn shell_join(args: &[String]) -> String {
    args.iter()
        .map(|a| if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c)) { a.clone() } else { format!("'{}'", a.replace('\'', r"'\''")) })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A path on this PC: `C:\src`, `C:/src`, a UNC share.
pub fn is_windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')) || (path.starts_with(r"\\") && !path.starts_with(r"\\.\"))
}

/// `src:dst[:opts]`, where `src` may start with a drive letter.
pub fn split_bind(bind: &str) -> Option<(String, String, String)> {
    let drive = bind.len() > 2 && bind.as_bytes()[0].is_ascii_alphabetic() && bind.as_bytes()[1] == b':';
    let (head, rest) = if drive { bind.split_at(2) } else { ("", bind) };
    let mut parts = rest.splitn(3, ':');
    let src = format!("{head}{}", parts.next()?);
    let dst = parts.next()?.to_string();
    let opts = parts.next().unwrap_or_default().to_string();
    (!dst.is_empty()).then_some((src, dst, opts))
}

fn container_name(name: &str) -> Result<String> {
    let name = name.trim_start_matches('/');
    let valid = name.len() > 1
        && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if valid { Ok(name.to_string()) } else { Err(format!("Invalid container name ({name}), only [a-zA-Z0-9][a-zA-Z0-9_.-] are allowed")) }
}

/// A value that becomes its own argument after a flag; it must not read as another flag.
fn operand(value: &str, what: &str) -> Result<String> {
    if value.starts_with('-') || value.contains('\0') {
        return Err(format!("“{value}” isn't a valid {what}."));
    }
    Ok(value.to_string())
}

fn host_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 253 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c)) && !name.starts_with('-')
}

fn ip_ok(ip: &str) -> bool {
    ip == HOST_GATEWAY || (!ip.is_empty() && ip.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':'))
}

/// `ExtraHosts` entries (`name:ip`, `name=ip`) as pairs; IPv6 addresses keep their colons.
pub fn extra_hosts(entries: &[String]) -> Result<Vec<(String, String)>> {
    entries
        .iter()
        .map(|entry| {
            let (name, ip) = entry.split_once('=').or_else(|| entry.split_once(':')).ok_or_else(|| format!("“{entry}” isn't a host:address entry."))?;
            let ip = ip.trim_start_matches('[').trim_end_matches(']');
            if !host_name_ok(name) || !ip_ok(ip) {
                return Err(format!("“{entry}” isn't a host:address entry."));
            }
            Ok((name.to_string(), ip.to_string()))
        })
        .collect()
}

struct Builder {
    flags: Vec<String>,
    warnings: Vec<String>,
    vm_binds: Vec<VmBind>,
}

impl Builder {
    fn flag(&mut self, name: &str, value: impl Into<String>) {
        self.flags.push(name.to_string());
        self.flags.push(value.into());
    }

    fn warn(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

    /// A bind mount, from this PC, from the VM, or a named volume.
    fn bind(&mut self, source: &str, target: &str, read_only: bool) -> Result<()> {
        if source.starts_with(r"\\.\pipe\") || source.starts_with("//./pipe/") {
            // Clients that mount the pipe in DOCKER_HOST (Testcontainers for Go and Java's Ryuk) want
            // the Docker API inside the container, which the VM's socket is.
            if target.ends_with("/docker.sock") {
                self.vm_binds.push(VmBind { source: "/var/run/docker.sock".into(), target: target.to_string(), read_only });
                return Ok(());
            }
            return Err("WSL Containers can't mount Windows named pipes into Linux containers.".into());
        }
        if !target.starts_with('/') {
            return Err(format!("“{target}” must be an absolute path inside the container."));
        }
        let mode = if read_only { ":ro" } else { "" };
        if is_windows_path(source) {
            self.flag("--volume", format!("{source}:{target}{mode}"));
        } else if source.starts_with('/') {
            // `//var/run/docker.sock` is how Git Bash users keep a Linux path from being converted.
            let source = format!("/{}", source.trim_start_matches('/'));
            self.vm_binds.push(VmBind { source, target: target.to_string(), read_only });
        } else {
            self.flag("--volume", format!("{}:{target}{mode}", operand(source, "volume name")?));
        }
        Ok(())
    }
}

fn labels(b: &mut Builder, value: Option<&Value>) -> Result<()> {
    if let Some(labels) = value.and_then(Value::as_object) {
        let mut sorted: Vec<_> = labels.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (key, value) in sorted {
            if key.is_empty() || key.starts_with('-') || key.contains('=') {
                return Err(format!("“{key}” isn't a valid label."));
            }
            b.flag("--label", format!("{key}={}", value.as_str().unwrap_or_default()));
        }
    }
    Ok(())
}

fn options(b: &mut Builder, value: Option<&Value>) -> Result<()> {
    if let Some(opts) = value.and_then(Value::as_object) {
        let mut sorted: Vec<_> = opts.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        for (key, value) in sorted {
            b.flag("--opt", format!("{}={}", operand(key, "option")?, value.as_str().unwrap_or_default()));
        }
    }
    Ok(())
}

/// `wslc network create` for Docker's `POST /networks/create`; the name comes back with it.
pub fn network(body: &Value) -> Result<(String, Vec<String>)> {
    let empty = Map::new();
    let map = body.as_object().unwrap_or(&empty);
    let name = text(map, "Name").ok_or("A network needs a name.")?;
    let name = operand(name, "network name")?;
    let mut b = Builder { flags: vec!["network".into(), "create".into()], warnings: Vec::new(), vm_binds: Vec::new() };
    match text(map, "Driver").unwrap_or("bridge") {
        "bridge" => {}
        driver @ ("overlay" | "macvlan" | "ipvlan") => return Err(format!("WSL Containers can't create {driver} networks.")),
        driver => b.flag("--driver", operand(driver, "network driver")?),
    }
    if truthy(map, "Internal") {
        b.flags.push("--internal".into());
    }
    if truthy(map, "EnableIPv6") {
        b.flags.push("--ipv6".into());
    }
    for config in map.get("IPAM").and_then(|i| i.get("Config")).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
        for (key, flag) in [("Subnet", "--subnet"), ("IPRange", "--ip-range"), ("Gateway", "--gateway")] {
            if let Some(value) = text(config, key) {
                b.flag(flag, operand(value, "address")?);
            }
        }
    }
    options(&mut b, map.get("Options"))?;
    labels(&mut b, map.get("Labels"))?;
    b.flags.push(name.clone());
    Ok((name, b.flags))
}

/// `wslc volume create` for Docker's `POST /volumes/create`. Docker names unnamed volumes with
/// 64 hex digits; so does Quayside.
pub fn volume(body: &Value) -> Result<(String, Vec<String>)> {
    let empty = Map::new();
    let map = body.as_object().unwrap_or(&empty);
    let name = match text(map, "Name") {
        Some(name) => operand(name, "volume name")?,
        None => {
            let seed = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
            Sha256::digest(seed.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
        }
    };
    let mut b = Builder { flags: vec!["volume".into(), "create".into()], warnings: Vec::new(), vm_binds: Vec::new() };
    match text(map, "Driver").unwrap_or("local") {
        "local" | "guest" => {
            if not_empty(map.get("DriverOpts")) {
                return Err("WSL Containers' volumes don't take driver options; to share a folder from this PC, bind-mount it instead.".into());
            }
        }
        "vhd" => {
            b.flag("--driver", "vhd");
            options(&mut b, map.get("DriverOpts"))?;
        }
        driver => return Err(format!("WSL Containers has no {driver} volume driver.")),
    }
    labels(&mut b, map.get("Labels"))?;
    b.flags.push(name.clone());
    Ok((name, b.flags))
}

/// Testcontainers' resource reaper, from Docker Hub or a mirror (`TESTCONTAINERS_HUB_IMAGE_NAME_PREFIX`).
fn is_ryuk(image: &str) -> bool {
    let image = image.split('@').next().unwrap_or_default();
    let repo = match image.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => repo,
        _ => image,
    };
    repo == "testcontainers/ryuk" || repo.ends_with("/testcontainers/ryuk")
}

/// Plans `wslc create` for a Docker create request. `arch` is the VM's (`amd64`, `arm64`).
pub fn plan(body: &Value, name: Option<&str>, platform: Option<&str>, arch: &str) -> Result<Plan> {
    let empty = Map::new();
    let config = body.as_object().unwrap_or(&empty);
    let host = config.get("HostConfig").and_then(Value::as_object).unwrap_or(&empty);
    let mut b = Builder { flags: vec!["create".into(), "--pull".into(), "never".into()], warnings: Vec::new(), vm_binds: Vec::new() };

    if let Some(platform) = platform.filter(|p| !p.is_empty()) {
        let mut parts = platform.split('/');
        let (os, want) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        if os != "linux" || (!want.is_empty() && want != arch) {
            return Err(format!("WSL Containers runs linux/{arch} containers; it can't run {platform}."));
        }
    }

    // What WSL Containers can't do, and that changes what the container can do.
    let refuse = |what: &str| Err::<Plan, String>(format!("WSL Containers can't {what}, so Quayside didn't create this container."));
    if truthy(host, "Privileged") {
        // Testcontainers starts Ryuk privileged only so it can reach the Docker socket on SELinux
        // hosts; Quayside hands it the socket, so it runs without.
        if !config.get("Image").and_then(Value::as_str).is_some_and(is_ryuk) {
            return refuse("run privileged containers");
        }
        b.warn("WSL Containers can't run privileged containers; Ryuk runs without, since it only needs the Docker socket.");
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
    if truthy(host, "ReadonlyRootfs") {
        return refuse("make the root filesystem read-only");
    }
    if not_empty(host.get("VolumesFrom")) {
        return refuse("mount another container's volumes (VolumesFrom)");
    }
    if not_empty(host.get("Sysctls")) {
        return refuse("set kernel parameters (Sysctls)");
    }

    // Ignored, as Docker reports options a platform doesn't support.
    let ignored = |key: &str| format!("WSL Containers doesn't support {key}; it was ignored.");
    if truthy(host, "Init") {
        b.warn("WSL Containers has no init process option; the command runs as PID 1.");
    }
    if let Some(driver) = host.get("LogConfig").and_then(|l| l.get("Type")).and_then(Value::as_str).filter(|t| !t.is_empty() && *t != "json-file") {
        b.warn(format!("WSL Containers keeps logs with its own driver; the {driver} log driver was ignored."));
    }
    for key in ["OomScoreAdj", "CpuShares", "MemoryReservation", "BlkioWeight", "CpuRealtimePeriod", "CpuRealtimeRuntime", "KernelMemory"] {
        if int(host, key) != 0 {
            b.warn(ignored(key));
        }
    }
    if int(host, "PidsLimit") > 0 {
        b.warn(ignored("PidsLimit"));
    }
    if int(host, "MemorySwap") > 0 {
        b.warn(ignored("MemorySwap"));
    }
    for key in ["SecurityOpt", "Links", "GroupAdd", "CgroupParent", "StorageOpt", "Annotations", "BlkioDeviceReadBps", "BlkioDeviceWriteBps", "DeviceCgroupRules"] {
        if not_empty(host.get(key)) {
            b.warn(ignored(key));
        }
    }
    if let Some(runtime) = text(host, "Runtime").filter(|r| *r != "runc") {
        b.warn(format!("WSL Containers uses its own runtime; {runtime} was ignored."));
    }
    if text(config, "MacAddress").is_some() {
        b.warn(ignored("MacAddress"));
    }

    if let Some(name) = name.filter(|n| !n.is_empty()) {
        b.flag("--name", container_name(name)?);
    }
    if let Some(hostname) = text(config, "Hostname") {
        b.flag("--hostname", operand(hostname, "host name")?);
    }
    if let Some(domain) = text(config, "Domainname") {
        b.flag("--domainname", operand(domain, "domain name")?);
    }
    if let Some(user) = text(config, "User") {
        b.flag("--user", operand(user, "user")?);
    }
    if truthy(config, "OpenStdin") {
        b.flags.push("--interactive".into());
    }
    if truthy(config, "Tty") {
        b.flags.push("--tty".into());
    }
    for var in list(config.get("Env")) {
        if var.contains('\0') || var.starts_with('=') {
            return Err(format!("“{var}” isn't a valid environment variable."));
        }
        b.flag("--env", var);
    }
    if let Some(dir) = text(config, "WorkingDir") {
        b.flag("--workdir", operand(dir, "working directory")?);
    }
    labels(&mut b, config.get("Labels"))?;
    if let Some(signal) = text(config, "StopSignal") {
        b.flag("--stop-signal", operand(signal, "signal")?);
    }
    if let Some(timeout) = config.get("StopTimeout").and_then(Value::as_i64) {
        b.flag("--stop-timeout", timeout.to_string());
    }
    if let Some(check) = config.get("Healthcheck").and_then(Value::as_object) {
        let test = list(check.get("Test"));
        match test.first().map(String::as_str) {
            Some("NONE") => b.flags.push("--no-healthcheck".into()),
            Some("CMD-SHELL") if test.len() > 1 => b.flag("--health-cmd", test[1].clone()),
            Some("CMD") if test.len() > 1 => b.flag("--health-cmd", shell_join(&test[1..])),
            _ => {}
        }
        for (key, flag) in [("Interval", "--health-interval"), ("Timeout", "--health-timeout"), ("StartPeriod", "--health-start-period")] {
            if let Some(value) = seconds(int(check, key)) {
                b.flag(flag, value);
            }
        }
        if int(check, "Retries") > 0 {
            b.flag("--health-retries", int(check, "Retries").to_string());
        }
    }
    if let Some(volumes) = config.get("Volumes").and_then(Value::as_object) {
        // A path a bind or mount covers isn't an anonymous volume too (docker-py declares both).
        let mut covered: Vec<String> = list(host.get("Binds")).iter().filter_map(|bind| split_bind(bind).map(|(_, target, _)| target)).collect();
        if let Some(Value::Array(mounts)) = host.get("Mounts") {
            covered.extend(mounts.iter().filter_map(|m| m.get("Target").and_then(Value::as_str)).map(str::to_string));
        }
        let mut paths: Vec<_> = volumes.keys().filter(|path| !covered.iter().any(|c| c.trim_end_matches('/') == path.trim_end_matches('/'))).collect();
        paths.sort();
        for path in paths {
            b.flag("--volume", operand(path, "volume path")?);
        }
    }

    for bind in list(host.get("Binds")) {
        let (source, target, opts) = split_bind(&bind).ok_or_else(|| format!("“{bind}” isn't a source:destination mount."))?;
        b.bind(&source, &target, opts.split(',').any(|o| o == "ro"))?;
    }
    if let Some(Value::Array(mounts)) = host.get("Mounts") {
        for mount in mounts.iter().filter_map(Value::as_object) {
            let target = text(mount, "Target").ok_or("A mount needs a target path.")?;
            let source = text(mount, "Source").unwrap_or_default();
            let read_only = truthy(mount, "ReadOnly");
            match text(mount, "Type").unwrap_or("volume") {
                "bind" => b.bind(source, target, read_only)?,
                "volume" if source.is_empty() => b.flag("--volume", operand(target, "volume path")?),
                "volume" => {
                    if mount.get("VolumeOptions").and_then(|o| o.get("DriverConfig")).is_some_and(|d| not_empty(d.get("Name"))) {
                        b.warn("WSL Containers creates volumes with its own driver; the mount's volume driver was ignored.");
                    }
                    b.flag("--volume", format!("{}:{target}{}", operand(source, "volume name")?, if read_only { ":ro" } else { "" }));
                }
                "tmpfs" => {
                    let options = mount.get("TmpfsOptions").and_then(Value::as_object);
                    let mut opts = Vec::new();
                    if let Some(size) = options.map(|o| int(o, "SizeBytes")).filter(|s| *s > 0) {
                        opts.push(format!("size={}", mebibytes(size)));
                    }
                    if let Some(mode) = options.map(|o| int(o, "Mode")).filter(|m| *m > 0) {
                        opts.push(format!("mode={mode:o}"));
                    }
                    b.flag("--tmpfs", if opts.is_empty() { target.to_string() } else { format!("{target}:{}", opts.join(",")) });
                }
                other => return Err(format!("WSL Containers can't make {other} mounts.")),
            }
        }
    }
    if let Some(tmpfs) = host.get("Tmpfs").and_then(Value::as_object) {
        let mut paths: Vec<_> = tmpfs.iter().collect();
        paths.sort_by(|a, b| a.0.cmp(b.0));
        for (path, opts) in paths {
            let opts = opts.as_str().unwrap_or_default();
            b.flag("--tmpfs", if opts.is_empty() { operand(path, "tmpfs path")? } else { format!("{}:{opts}", operand(path, "tmpfs path")?) });
        }
    }

    if let Some(bindings) = host.get("PortBindings").and_then(Value::as_object) {
        let mut ports: Vec<_> = bindings.iter().collect();
        ports.sort_by(|a, b| a.0.cmp(b.0));
        for (port, targets) in ports {
            let (number, proto) = port.split_once('/').unwrap_or((port, "tcp"));
            if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '-') || !matches!(proto, "tcp" | "udp" | "sctp") {
                return Err(format!("“{port}” isn't a valid port."));
            }
            if proto == "sctp" {
                return Err("WSL Containers can't publish SCTP ports.".into());
            }
            for target in targets.as_array().into_iter().flatten().filter_map(Value::as_object) {
                let ip = text(target, "HostIp").filter(|ip| !ip.is_empty());
                // Docker reads HostPort 0 as "any free port", as it does an empty one.
                let host_port = text(target, "HostPort").filter(|p| *p != "0").unwrap_or_default();
                if !host_port.chars().all(|c| c.is_ascii_digit() || c == '-') {
                    return Err(format!("“{host_port}” isn't a valid host port."));
                }
                let mapping = match ip {
                    Some(ip) if !ip_ok(ip) || ip == HOST_GATEWAY => return Err(format!("“{ip}” isn't an IP address.")),
                    Some(ip) => {
                        let ip = if ip.contains(':') { format!("[{ip}]") } else { ip.to_string() };
                        format!("{ip}:{host_port}:{number}/{proto}")
                    }
                    None if host_port.is_empty() => format!("{number}/{proto}"),
                    None => format!("{host_port}:{number}/{proto}"),
                };
                b.flag("--publish", mapping);
            }
        }
    }
    if truthy(host, "PublishAllPorts") {
        b.flags.push("--publish-all".into());
    }

    if let Some(policy) = host.get("RestartPolicy").and_then(Value::as_object) {
        match text(policy, "Name").unwrap_or("no") {
            "no" => {}
            name @ ("always" | "unless-stopped" | "on-failure") => {
                let max = int(policy, "MaximumRetryCount");
                let wanted = if name == "on-failure" && max > 0 { format!("on-failure:{max}") } else { name.into() };
                match crate::engine::restart_fallback_here(&wanted) {
                    Some((fallback, note)) => {
                        b.warnings.push(note);
                        if let Some(p) = fallback {
                            b.flag("--restart", p);
                        }
                    }
                    None => b.flag("--restart", wanted),
                }
            }
            other => return Err(format!("“{other}” isn't a restart policy.")),
        }
    }
    if truthy(host, "AutoRemove") {
        b.flags.push("--rm".into());
    }

    // The first network is set at create; the rest are joined afterwards, as Docker does for
    // clients that send several.
    let endpoints = body.pointer("/NetworkingConfig/EndpointsConfig").and_then(Value::as_object);
    let mode = text(host, "NetworkMode").filter(|m| *m != "default");
    let mode = if truthy(config, "NetworkDisabled") { Some("none") } else { mode };
    // Docker's CLI names the default network `default` in EndpointsConfig when none was given.
    let first = mode.map(str::to_string).or_else(|| endpoints.and_then(|e| e.keys().find(|k| *k != "default").cloned()));
    let short_id_alias = |alias: &str| alias.len() == 12 && alias.chars().all(|c| c.is_ascii_hexdigit());
    let mut joins = Vec::new();
    if let Some(first) = &first {
        b.flag("--network", operand(first, "network")?);
    }
    if let Some(endpoints) = endpoints {
        let mut names: Vec<_> = endpoints.keys().filter(|k| *k != "default").collect();
        names.sort();
        for net in names {
            let endpoint = endpoints[net].as_object().unwrap_or(&empty);
            let aliases: Vec<String> = list(endpoint.get("Aliases")).into_iter().filter(|a| !short_id_alias(a)).collect();
            let ip = endpoint.get("IPAMConfig").and_then(|c| c.get("IPv4Address")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            if endpoint.get("IPAMConfig").and_then(|c| c.get("IPv6Address")).and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                b.warn(ignored("IPv6Address"));
            }
            if not_empty(endpoint.get("Links")) || not_empty(endpoint.get("DriverOpts")) || text(endpoint, "MacAddress").is_some() {
                b.warn("WSL Containers doesn't support network links, driver options or MAC addresses; they were ignored.");
            }
            if Some(net) == first.as_ref() {
                for alias in &aliases {
                    b.flag("--network-alias", operand(alias, "network alias")?);
                }
                if let Some(ip) = &ip {
                    b.flag("--ip", operand(ip, "IP address")?);
                }
            } else if matches!(first.as_deref(), Some("host" | "none")) || first.as_deref().is_some_and(|f| f.starts_with("container:")) {
                return Err(format!("A container on the {} network can't join another network.", first.as_deref().unwrap_or_default()));
            } else {
                joins.push(Join { network: operand(net, "network")?, aliases, ip });
            }
        }
    }

    if int(host, "Memory") > 0 {
        if int(host, "Memory") < 6 << 20 {
            return Err("Minimum memory limit allowed is 6MB".into());
        }
        b.flag("--memory", mebibytes(int(host, "Memory")));
    }
    let cpus = if int(host, "NanoCpus") > 0 {
        Some(int(host, "NanoCpus") as f64 / 1e9)
    } else if int(host, "CpuQuota") > 0 {
        let period = if int(host, "CpuPeriod") > 0 { int(host, "CpuPeriod") } else { 100_000 };
        Some(int(host, "CpuQuota") as f64 / period as f64)
    } else {
        None
    };
    if let Some(cpus) = cpus {
        b.flag("--cpus", format!("{}", (cpus * 1000.0).round() / 1000.0));
    }
    for (key, flag) in [("CapAdd", "--cap-add"), ("CapDrop", "--cap-drop"), ("Dns", "--dns"), ("DnsOptions", "--dns-option"), ("DnsSearch", "--dns-search")] {
        for value in list(host.get(key)) {
            b.flag(flag, operand(&value, "value")?);
        }
    }
    if let Some(Value::Array(limits)) = host.get("Ulimits") {
        for limit in limits.iter().filter_map(Value::as_object) {
            let name = text(limit, "Name").ok_or("A ulimit needs a name.")?;
            b.flag("--ulimit", format!("{}={}:{}", operand(name, "ulimit")?, int(limit, "Soft"), int(limit, "Hard")));
        }
    }
    if int(host, "ShmSize") > 0 {
        b.flag("--shm-size", mebibytes(int(host, "ShmSize")));
    }
    if let Some(Value::Array(requests)) = host.get("DeviceRequests") {
        for request in requests.iter().filter_map(Value::as_object) {
            let gpu = request.get("Capabilities").and_then(Value::as_array).into_iter().flatten().any(|set| list(Some(set)).iter().any(|c| c == "gpu"));
            if !gpu && text(request, "Driver") != Some("nvidia") {
                return refuse("pass devices into containers");
            }
            if int(request, "Count") != -1 || not_empty(request.get("DeviceIDs")) {
                b.warn("WSL Containers gives a container all GPUs or none; it was given all of them.");
            }
            if !b.flags.iter().any(|f| f == "--gpus") {
                b.flag("--gpus", "all");
            }
        }
    }

    let hosts = extra_hosts(&list(host.get("ExtraHosts")))?;
    if !hosts.is_empty() {
        b.flag("--label", format!("{LABEL_HOSTS}={}", serde_json::to_string(&hosts).unwrap_or_default()));
    }

    // Image and command. A replaced entrypoint is one executable for `wslc`; the rest of it goes
    // ahead of the command, which is what Docker runs anyway.
    let image = text(config, "Image").ok_or("No image was given for the container.")?;
    let mut tail = vec![operand(image, "image")?];
    let cmd = list(config.get("Cmd"));
    match config.get("Entrypoint") {
        None | Some(Value::Null) => tail.extend(cmd),
        Some(entry) => {
            let entry = list(Some(entry));
            match entry.split_first() {
                Some((first, rest)) if !first.is_empty() => {
                    b.flag("--entrypoint", first.clone());
                    tail.extend(rest.iter().cloned());
                }
                _ => b.flag("--entrypoint", ""),
            }
            tail.extend(cmd);
        }
    }

    let vm_binds = std::mem::take(&mut b.vm_binds);
    Ok(Plan { flags: b.flags, tail, warnings: b.warnings, joins, vm_binds })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn args(plan: &Plan) -> Vec<String> {
        plan.flags.iter().chain(&plan.tail).cloned().collect()
    }

    #[test]
    fn the_docker_cli_run_body_maps_to_wslc_flags() {
        // What `docker run -d --name web -p 127.0.0.1:8080:80 -e A=1 -v C:\src:/app:ro --restart
        // unless-stopped -l x=y nginx:1.29 nginx -g "daemon off;"` sends.
        let body = json!({
            "Hostname": "", "User": "", "Tty": false, "OpenStdin": false,
            "Env": ["A=1"], "Cmd": ["nginx", "-g", "daemon off;"], "Image": "nginx:1.29", "Entrypoint": null,
            "Labels": {"x": "y"}, "Volumes": {}, "WorkingDir": "",
            "HostConfig": {
                "Binds": [r"C:\src:/app:ro"], "NetworkMode": "default",
                "PortBindings": {"80/tcp": [{"HostIp": "127.0.0.1", "HostPort": "8080"}]},
                "RestartPolicy": {"Name": "unless-stopped", "MaximumRetryCount": 0},
                "AutoRemove": false, "Privileged": false, "IpcMode": "", "PidMode": "", "LogConfig": {"Type": "", "Config": {}},
                "ConsoleSize": [40, 120], "Isolation": "", "CgroupnsMode": "", "Memory": 0, "NanoCpus": 0
            },
            "NetworkingConfig": {"EndpointsConfig": {"default": {"IPAMConfig": null, "Links": null, "Aliases": null}}}
        });
        let plan = plan(&body, Some("web"), None, "amd64").unwrap();
        assert_eq!(
            args(&plan),
            [
                "create", "--pull", "never", "--name", "web", "--env", "A=1", "--label", "x=y", "--volume", r"C:\src:/app:ro", "--publish", "127.0.0.1:8080:80/tcp",
                "--restart", "unless-stopped", "nginx:1.29", "nginx", "-g", "daemon off;"
            ]
        );
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    }

    #[test]
    fn compose_networks_aliases_mounts_and_health_map_over() {
        let body = json!({
            "Image": "postgres:17-alpine", "Tty": false,
            "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db"},
            "Healthcheck": {"Test": ["CMD", "pg_isready", "-U", "app user"], "Interval": 5_000_000_000i64, "Timeout": 2_500_000_000i64, "Retries": 5},
            "HostConfig": {
                "NetworkMode": "shop_backend",
                "Mounts": [
                    {"Type": "volume", "Source": "shop_pgdata", "Target": "/var/lib/postgresql/data", "VolumeOptions": {}},
                    {"Type": "bind", "Source": r"C:\shop\init", "Target": "/docker-entrypoint-initdb.d", "ReadOnly": true},
                    {"Type": "tmpfs", "Target": "/tmp", "TmpfsOptions": {"SizeBytes": 67108864, "Mode": 1023}}
                ],
                "ExtraHosts": ["host.docker.internal:host-gateway", "api.local=10.0.0.5"],
                "Init": true, "LogConfig": {"Type": "local"}
            },
            "NetworkingConfig": {"EndpointsConfig": {
                "shop_backend": {"Aliases": ["db", "shop-db-1", "0123456789ab"]},
                "shop_frontend": {"Aliases": ["db"], "IPAMConfig": {"IPv4Address": "172.30.0.9"}}
            }}
        });
        let plan = plan(&body, Some("shop-db-1"), Some("linux/amd64"), "amd64").unwrap();
        let a = args(&plan);
        let has = |pair: &[&str]| a.windows(pair.len()).any(|w| w == pair);
        assert!(has(&["--health-cmd", "pg_isready -U 'app user'"]));
        assert!(has(&["--health-interval", "5s"]) && has(&["--health-timeout", "3s"]) && has(&["--health-retries", "5"]));
        assert!(has(&["--volume", "shop_pgdata:/var/lib/postgresql/data"]));
        assert!(has(&["--volume", r"C:\shop\init:/docker-entrypoint-initdb.d:ro"]));
        assert!(has(&["--tmpfs", "/tmp:size=64m,mode=1777"]));
        assert!(has(&["--network", "shop_backend"]) && has(&["--network-alias", "db"]) && has(&["--network-alias", "shop-db-1"]));
        assert!(!a.iter().any(|x| x == "0123456789ab"), "the short-ID alias is the engine's own");
        assert_eq!(plan.joins, vec![Join { network: "shop_frontend".into(), aliases: vec!["db".into()], ip: Some("172.30.0.9".into()) }]);
        assert!(has(&["--label", r#"dev.quayside.extra-hosts=[["host.docker.internal","host-gateway"],["api.local","10.0.0.5"]]"#]));
        assert_eq!(plan.warnings.len(), 2, "init and the log driver: {:?}", plan.warnings);
    }

    #[test]
    fn entrypoints_split_into_executable_and_arguments() {
        let p = plan(&json!({"Image": "busybox", "Entrypoint": ["sh", "-c"], "Cmd": ["echo hi"]}), None, None, "amd64").unwrap();
        assert_eq!(args(&p), ["create", "--pull", "never", "--entrypoint", "sh", "busybox", "-c", "echo hi"]);
        let p = plan(&json!({"Image": "busybox", "Entrypoint": [""], "Cmd": ["true"]}), None, None, "amd64").unwrap();
        assert_eq!(args(&p), ["create", "--pull", "never", "--entrypoint", "", "busybox", "true"]);
        let p = plan(&json!({"Image": "busybox", "Cmd": "true"}), None, None, "amd64").unwrap();
        assert_eq!(p.tail, ["busybox", "true"]);
    }

    #[test]
    fn what_wsl_containers_cant_do_is_refused_with_the_reason() {
        for host in [
            json!({"Privileged": true}),
            json!({"Devices": [{"PathOnHost": "/dev/fuse"}]}),
            json!({"PidMode": "host"}),
            json!({"IpcMode": "host"}),
            json!({"ReadonlyRootfs": true}),
            json!({"Sysctls": {"net.core.somaxconn": "1024"}}),
            json!({"Binds": [r"\\.\pipe\docker_engine:\\.\pipe\docker_engine"]}),
        ] {
            let err = plan(&json!({"Image": "x", "HostConfig": host}), None, None, "amd64").unwrap_err();
            assert!(err.contains("WSL Containers can't"), "{err}");
        }
        assert!(plan(&json!({"Image": "x"}), None, Some("linux/arm64"), "amd64").unwrap_err().contains("linux/amd64"));
        assert!(plan(&json!({"Image": "x"}), Some("-bad"), None, "amd64").is_err());
        assert!(plan(&json!({"Image": "--privileged"}), None, None, "amd64").is_err());
        assert!(plan(&json!({}), None, None, "amd64").is_err());
    }

    #[test]
    fn testcontainers_ryuk_runs_without_privileged_mode() {
        for image in ["testcontainers/ryuk:0.11.0", "docker.io/testcontainers/ryuk:0.14.0", "mirror.example:5000/testcontainers/ryuk@sha256:abc"] {
            let p = plan(&json!({"Image": image, "HostConfig": {"Privileged": true}}), None, None, "amd64").unwrap();
            assert!(!args(&p).iter().any(|a| a.contains("privileged")), "{:?}", args(&p));
            assert!(p.warnings.iter().any(|w| w.contains("Ryuk")), "{:?}", p.warnings);
        }
        for image in ["testcontainers/ryuk-evil", "rancher/k3s:v1.30.0-k3s1", "docker:dind"] {
            assert!(plan(&json!({"Image": image, "HostConfig": {"Privileged": true}}), None, None, "amd64").is_err(), "{image}");
        }
    }

    #[test]
    fn paths_inside_the_vm_become_vm_binds() {
        let p = plan(&json!({"Image": "testcontainers/ryuk", "HostConfig": {"Binds": ["/var/run/docker.sock:/var/run/docker.sock:rw", "//etc/localtime:/etc/localtime:ro"]}}), None, None, "amd64").unwrap();
        assert_eq!(
            p.vm_binds,
            vec![
                VmBind { source: "/var/run/docker.sock".into(), target: "/var/run/docker.sock".into(), read_only: false },
                VmBind { source: "/etc/localtime".into(), target: "/etc/localtime".into(), read_only: true },
            ]
        );
        assert!(!p.flags.iter().any(|f| f.contains("docker.sock")));
        assert_eq!(p.vm_binds[0].volume(), format!("quayside-vm-{}", p.vm_binds[0].hash()));
        assert_eq!(p.vm_binds[0].file_name(), "docker.sock");
    }

    #[test]
    fn the_docker_host_pipe_mounts_as_the_vms_socket() {
        // Testcontainers for Go and Java bind DOCKER_HOST's pipe into Ryuk.
        let p = plan(&json!({"Image": "testcontainers/ryuk", "HostConfig": {"Binds": ["//./pipe/quayside-docker:/var/run/docker.sock:rw"]}}), None, None, "amd64").unwrap();
        assert_eq!(p.vm_binds, vec![VmBind { source: "/var/run/docker.sock".into(), target: "/var/run/docker.sock".into(), read_only: false }]);
        assert!(plan(&json!({"Image": "x", "HostConfig": {"Binds": [r"\\.\pipe\quayside-docker:/pipe"]}}), None, None, "amd64").is_err());
    }

    #[test]
    fn volumes_a_bind_covers_arent_anonymous_volumes_too() {
        // docker-py (Testcontainers for Python) declares each bind's target in Config.Volumes.
        let p = plan(
            &json!({"Image": "testcontainers/ryuk", "Volumes": {"/var/run/docker.sock": {}, "/cache": {}}, "HostConfig": {"Binds": ["/var/run/docker.sock:/var/run/docker.sock:rw"]}}),
            None,
            None,
            "amd64",
        )
        .unwrap();
        let volumes: Vec<_> = p.flags.windows(2).filter(|w| w[0] == "--volume").map(|w| w[1].as_str()).collect();
        assert_eq!(volumes, ["/cache"]);
    }

    #[test]
    fn ports_cover_random_ranges_and_ipv6() {
        let p = plan(
            &json!({"Image": "x", "HostConfig": {"PublishAllPorts": true, "PortBindings": {
                "53/udp": [{"HostIp": "", "HostPort": ""}],
                "6379/tcp": [{"HostIp": "", "HostPort": "0"}],
                "80/tcp": [{"HostIp": "::1", "HostPort": "8080"}, {"HostIp": "", "HostPort": "8081"}],
                "9000-9001/tcp": [{"HostIp": "0.0.0.0", "HostPort": "9000-9001"}]
            }}}),
            None,
            None,
            "amd64",
        )
        .unwrap();
        let published: Vec<_> = p.flags.windows(2).filter(|w| w[0] == "--publish").map(|w| w[1].as_str()).collect();
        assert_eq!(published, ["53/udp", "6379/tcp", "[::1]:8080:80/tcp", "8081:80/tcp", "0.0.0.0:9000-9001:9000-9001/tcp"]);
        assert!(p.flags.contains(&"--publish-all".to_string()));
    }

    #[test]
    fn limits_restart_and_resources() {
        let p = plan(
            &json!({"Image": "x", "StopSignal": "SIGINT", "StopTimeout": 3, "HostConfig": {
                "Memory": 536870912, "NanoCpus": 1500000000, "ShmSize": 67108864,
                "RestartPolicy": {"Name": "on-failure", "MaximumRetryCount": 3}, "AutoRemove": true,
                "CapAdd": ["NET_ADMIN"], "Dns": ["1.1.1.1"], "Ulimits": [{"Name": "nofile", "Soft": 1024, "Hard": 2048}],
                "DeviceRequests": [{"Driver": "", "Count": -1, "Capabilities": [["gpu"]]}]
            }}),
            None,
            None,
            "amd64",
        )
        .unwrap();
        let a = args(&p);
        for pair in [
            ["--memory", "512m"],
            ["--cpus", "1.5"],
            ["--shm-size", "64m"],
            ["--restart", "on-failure:3"],
            ["--cap-add", "NET_ADMIN"],
            ["--dns", "1.1.1.1"],
            ["--ulimit", "nofile=1024:2048"],
            ["--gpus", "all"],
            ["--stop-signal", "SIGINT"],
            ["--stop-timeout", "3"],
        ] {
            assert!(a.windows(2).any(|w| w == pair), "missing {pair:?} in {a:?}");
        }
        assert!(a.contains(&"--rm".to_string()));
        assert!(plan(&json!({"Image": "x", "HostConfig": {"Memory": 1024}}), None, None, "amd64").is_err());
    }

    #[test]
    fn binds_split_on_the_right_colons() {
        assert_eq!(split_bind(r"C:\a b\c:/app:ro"), Some((r"C:\a b\c".into(), "/app".into(), "ro".into())));
        assert_eq!(split_bind("data:/data"), Some(("data".into(), "/data".into(), String::new())));
        assert_eq!(split_bind("/var/run/docker.sock:/var/run/docker.sock"), Some(("/var/run/docker.sock".into(), "/var/run/docker.sock".into(), String::new())));
        assert_eq!(split_bind("data"), None);
        assert!(is_windows_path(r"C:\x") && is_windows_path("D:/x") && is_windows_path(r"\\server\share"));
        assert!(!is_windows_path("/var/run") && !is_windows_path("data") && !is_windows_path(r"\\.\pipe\x"));
    }

    #[test]
    fn networks_and_volumes_map_to_wslc() {
        let compose = json!({
            "Name": "shop_back", "CheckDuplicate": true, "Driver": "bridge", "Internal": true, "Attachable": false,
            "IPAM": {"Driver": "default", "Config": [{"Subnet": "172.30.0.0/16", "Gateway": "172.30.0.1"}]},
            "Options": null, "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.network": "back"}
        });
        let (name, args) = network(&compose).unwrap();
        assert_eq!(name, "shop_back");
        assert_eq!(
            args,
            [
                "network", "create", "--internal", "--subnet", "172.30.0.0/16", "--gateway", "172.30.0.1",
                "--label", "com.docker.compose.network=back", "--label", "com.docker.compose.project=shop", "shop_back"
            ]
        );
        assert!(network(&json!({"Name": "x", "Driver": "overlay"})).unwrap_err().contains("overlay"));
        assert!(network(&json!({"Name": "--rm"})).is_err());

        let (name, args) = volume(&json!({"Name": "shop_data", "Driver": "local", "DriverOpts": {}, "Labels": {"a": "b"}})).unwrap();
        assert_eq!((name.as_str(), args), ("shop_data", vec!["volume".to_string(), "create".into(), "--label".into(), "a=b".into(), "shop_data".into()]));
        let (anonymous, _) = volume(&json!({})).unwrap();
        assert!(anonymous.len() == 64 && anonymous.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(volume(&json!({"Name": "n", "DriverOpts": {"type": "none", "o": "bind", "device": "/x"}})).is_err());
        assert!(volume(&json!({"Name": "n", "Driver": "nfs"})).is_err());
    }

    #[test]
    fn extra_hosts_accept_both_separators() {
        assert_eq!(
            extra_hosts(&["a.local:10.0.0.1".into(), "b=host-gateway".into(), "c:::1".into()]).unwrap(),
            vec![("a.local".into(), "10.0.0.1".into()), ("b".into(), "host-gateway".into()), ("c".into(), "::1".into())]
        );
        assert!(extra_hosts(&["bad name:1.2.3.4".into()]).is_err());
        assert!(extra_hosts(&["x:$(reboot)".into()]).is_err());
    }
}
