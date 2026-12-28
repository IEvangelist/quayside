//! Compose health checks as Kubernetes probes. A check that fetches a URL on the container itself
//! with curl or wget becomes an `httpGet` probe, which the kubelet makes itself; anything else runs
//! in the container as it does in Compose, without a shell when it needs none.

use oneyaml::Value;

use super::build::M;
use crate::engine::compose::{Healthcheck, duration_secs};

/// How a check is made.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// The kubelet fetches the URL; 200 to 399 is healthy.
    Http { url: String, port: u16, path: String, https: bool },
    /// The command runs in the container, as it's written.
    Exec(Vec<String>),
    /// The command runs in the container with `sh -c`.
    Shell(String),
}

pub struct Probes {
    pub readiness: Value,
    pub liveness: Option<Value>,
    pub startup: Option<Value>,
}

const SHELL: &[&str] = &["|", "||", "&&", ";", ">", ">>", "<", "&", "2>&1"];

/// What the check does, from the command Compose runs.
pub fn how(test: &str) -> How {
    let tokens = match crate::engine::split_command(test) {
        Ok(t) if !t.is_empty() => t,
        _ => return How::Shell(test.to_string()),
    };
    let needs_shell = test.contains(['$', '`', '\n', '*', '?']) || tokens.iter().any(|t| SHELL.contains(&t.as_str()));
    if let Some(http) = http(&tokens) {
        return http;
    }
    if needs_shell { How::Shell(test.to_string()) } else { How::Exec(tokens) }
}

/// `curl -f http://localhost:8080/health || exit 1`, `wget -qO- http://127.0.0.1/`: a fetch of the
/// container's own URL, with nothing else to it.
fn http(tokens: &[String]) -> Option<How> {
    let mut t: Vec<&str> = tokens.iter().map(String::as_str).collect();
    // `|| exit 1` only turns curl's failure into the check's, which it already is.
    if t.len() >= 3 && t[t.len() - 3] == "||" && t[t.len() - 2] == "exit" {
        t.truncate(t.len() - 3);
    } else if t.len() >= 2 && t[t.len() - 2] == "||" && matches!(t[t.len() - 1], "exit" | "false") {
        t.truncate(t.len() - 2);
    }
    let (tool, rest) = t.split_first()?;
    let tool = tool.rsplit('/').next().unwrap_or(tool);
    let mut url = None;
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i];
        let takes_value = match tool {
            "curl" => matches!(a, "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "-H" | "--header" | "-A" | "--user-agent"),
            "wget" => matches!(a, "-O" | "-T" | "-t" | "-U" | "--header" | "-qO" | "-q-O"),
            _ => return None,
        };
        if takes_value {
            i += 2;
            continue;
        }
        if a.starts_with("http://") || a.starts_with("https://") {
            if url.is_some() {
                return None;
            }
            url = Some(a);
        } else if !flag_ok(tool, a) {
            return None;
        }
        i += 1;
    }
    let url = url?;
    let https = url.starts_with("https://");
    let rest = url.split_once("://")?.1;
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (h, after) = v6.split_once(']')?;
            (h, after.strip_prefix(':'))
        }
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        },
    };
    if !matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "::1") {
        return None;
    }
    let port = match port {
        Some(p) => p.parse().ok()?,
        None if https => 443,
        None => 80,
    };
    Some(How::Http { url: url.to_string(), port, path: path.to_string(), https })
}

/// curl's and wget's flags that change nothing a probe cares about.
fn flag_ok(tool: &str, a: &str) -> bool {
    match tool {
        "curl" => {
            matches!(a, "--fail" | "--silent" | "--show-error" | "--location" | "--insecure" | "--head" | "--fail-with-body" | "--no-progress-meter")
                || a.starts_with("--max-time=")
                || (a.starts_with('-') && !a.starts_with("--") && a.len() > 1 && a[1..].chars().all(|c| "fsSLkIv".contains(c)))
        }
        "wget" => {
            matches!(a, "--quiet" | "--spider" | "--no-verbose" | "-nv" | "--no-check-certificate" | "-O-" | "-qO-" | "--output-document=-" | "-q")
                || a.starts_with("--timeout=")
                || a.starts_with("--tries=")
                || a.starts_with("-O/")
                || a.starts_with("--output-document=")
        }
        _ => false,
    }
}

fn secs(raw: Option<&str>, default: u64) -> u64 {
    raw.and_then(duration_secs).filter(|s| *s > 0).unwrap_or(default)
}

/// The probes for a health check: readiness always, liveness when asked, and a startup probe that
/// stands for `start_period`. Compose's defaults (every 30 s, a 30 s timeout, 3 tries) carry over.
pub fn probes(h: &Healthcheck, liveness: bool) -> Option<Probes> {
    if h.disable {
        return None;
    }
    let test = h.test.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    let how = how(test);
    let action = |m: M| match &how {
        How::Http { port, path, https, .. } => {
            let get = M::new().set("path", path.as_str()).set("port", u64::from(*port));
            m.set("httpGet", if *https { get.set("scheme", "HTTPS") } else { get }.v())
        }
        How::Exec(argv) => m.set("exec", M::new().set("command", strings(argv)).v()),
        How::Shell(script) => m.set("exec", M::new().set("command", strings(&["sh".into(), "-c".into(), script.clone()])).v()),
    };
    let period = secs(h.interval.as_deref(), 30);
    let timeout = secs(h.timeout.as_deref(), 30);
    let retries = u64::from(h.retries.unwrap_or(3).max(1));
    let timing = |m: M, failures: u64| m.set("periodSeconds", period).set("timeoutSeconds", timeout).set("failureThreshold", failures);
    let readiness = timing(action(M::new()), retries).v();
    let start = secs(h.start_period.as_deref(), 0);
    let startup = (start > 0).then(|| timing(action(M::new()), start.div_ceil(period) + retries).v());
    Some(Probes { liveness: liveness.then(|| readiness.clone()), readiness, startup })
}

pub fn strings(items: &[String]) -> Value {
    Value::from(items.iter().map(|s| Value::from(s.as_str())).collect::<Vec<Value>>())
}
