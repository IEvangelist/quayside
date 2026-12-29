//! The detectors: pure functions over what Quayside already has. Each one only speaks when the data
//! in front of it supports what it says; a list it wasn't given is unknown, not empty.

use std::collections::{BTreeMap, HashSet};

use super::{
    Action, ExitEvent, Gathered, Insight, InsightKind, Inspected, Observed, ObservedContainer, ObservedFinding, ObservedImage, ObservedStats,
    PruneTargetName, Sample, Severity, Subject, SubjectKind,
};
use crate::engine::model::EngineKind;

/// Exits this close together, this many times, are a loop.
pub const LOOP_WINDOW_MS: u64 = 10 * 60_000;
pub const LOOP_EXITS: usize = 3;
/// An out-of-memory kill the event stream saw stays news this long.
pub const OOM_WINDOW_MS: u64 = 60 * 60_000;
/// A crash older than this is history: still listed, as information.
pub const RECENT_CRASH_MS: u64 = 24 * 3_600_000;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

// ───────────── Small helpers ─────────────

/// IDs match when one is a prefix of the other (lists may shorten them), at 12 characters or more.
pub fn same_id(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_start_matches("sha256:"), b.trim_start_matches("sha256:"));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || (a.len().min(b.len()) >= 12 && (a.starts_with(b) || b.starts_with(a)))
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{n} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn minutes(ms: u64) -> String {
    let m = (ms as f64 / 60_000.0).round() as u64;
    if m >= 120 { plural((m as f64 / 60.0).round() as usize, "hour", "hours") } else { plural(m.max(1) as usize, "minute", "minutes") }
}

fn names(list: &[&str], max: usize) -> String {
    let shown: Vec<&str> = list.iter().take(max).copied().collect();
    match list.len().saturating_sub(max) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// Percent-encodes a path segment the way `encodeURIComponent` does.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The exit code in a list status: "Exited (137) 2 minutes ago", "Restarting (1) 5 seconds ago".
pub fn status_exit_code(status: &str) -> Option<i64> {
    let lower = status.trim().to_ascii_lowercase();
    if !(lower.starts_with("exited") || lower.starts_with("restarting")) {
        return None;
    }
    let open = status.find('(')?;
    let close = status[open..].find(')')? + open;
    status[open + 1..close].trim().parse().ok()
}

/// Whether a list status says it happened within the last day.
fn status_is_recent(status: &str) -> bool {
    let s = status.to_ascii_lowercase();
    ["second", "minute", "hour"].iter().any(|w| s.contains(w))
}

pub fn exit_meaning(code: i64) -> &'static str {
    match code {
        1 => "an error in the application itself",
        2 => "a misused shell command or bad arguments",
        125 => "the engine couldn't run the container",
        126 => "a command that can't run (permissions or file format)",
        127 => "a command that isn't in the image",
        134 => "the program aborted itself (SIGABRT)",
        137 => "a forced kill (SIGKILL): out of memory, or a stop that timed out",
        139 => "a segmentation fault",
        255 => "an error the program reported as -1",
        _ => "an error",
    }
}

fn insight(kind: InsightKind, key: &str, severity: Severity, subject: Subject, title: String, detail: String, recommendation: &str) -> Insight {
    let id = serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    Insight {
        id: if key.is_empty() { id } else { format!("{id}:{key}") },
        kind,
        severity,
        subject,
        title,
        detail,
        recommendation: recommendation.to_string(),
        evidence: Vec::new(),
        action: None,
    }
}

fn container_subject(c: &ObservedContainer) -> Subject {
    Subject { kind: SubjectKind::Container, id: c.id.clone(), name: c.name.clone() }
}

fn engine_subject(engine: EngineKind) -> Subject {
    Subject { kind: SubjectKind::Engine, id: String::new(), name: engine.display_name().to_string() }
}

fn open(href: String, label: &str) -> Option<Action> {
    Some(Action::Open { href, label: label.to_string() })
}

fn logs_of(c: &ObservedContainer) -> Option<Action> {
    open(format!("/containers/{}?tab=logs", encode(&c.id)), "View Logs")
}

fn inspected_of<'a>(g: &'a Gathered, id: &str) -> Option<&'a Inspected> {
    g.inspected.get(id).or_else(|| g.inspected.iter().find(|(k, _)| same_id(k, id)).map(|(_, v)| v))
}

fn stats_of<'a>(o: &'a Observed, id: &str) -> Option<&'a ObservedStats> {
    o.stats.iter().find(|s| same_id(&s.id, id))
}

/// Samples within `window` of the newest, oldest first.
fn window(samples: &[Sample], window: u64) -> Vec<Sample> {
    let mut all: Vec<Sample> = samples.to_vec();
    all.sort_by_key(|s| s.t);
    let Some(last) = all.last().map(|s| s.t) else { return all };
    all.into_iter().filter(|s| last.saturating_sub(s.t) <= window).collect()
}

/// Whether a container is worth an `inspect`: already in trouble, or hot enough that its limits matter.
pub fn worth_inspecting(c: &ObservedContainer, exits: &[ExitEvent], o: &Observed) -> bool {
    let troubled = match c.state.as_str() {
        "restarting" | "dead" => true,
        "exited" => status_exit_code(&c.status).is_none_or(|code| code != 0),
        _ => false,
    };
    let hot = stats_of(o, &c.id).is_some_and(|s| {
        let recent = window(&s.recent, 60_000);
        let near = s.memory_limit > 0 && recent.last().is_some_and(|x| x.memory as f64 >= s.memory_limit as f64 * 0.85);
        let busy = !recent.is_empty() && recent.iter().map(|x| x.cpu).sum::<f64>() / recent.len() as f64 >= 90.0;
        near || busy
    });
    troubled || c.health.as_deref() == Some("unhealthy") || hot || exits.iter().any(|e| same_id(&e.id, &c.id))
}

// ───────────── Containers: loops, crashes, memory kills, health ─────────────

fn containers(o: &Observed, g: &Gathered, now: u64, out: &mut Vec<Insight>) {
    for c in &o.containers {
        let info = inspected_of(g, &c.id);
        let exits: Vec<&ExitEvent> = g.exits.iter().filter(|e| same_id(&e.id, &c.id)).collect();
        let recent = exits.iter().filter(|e| !e.oom && now.saturating_sub(e.at_ms) <= LOOP_WINDOW_MS).count();
        let oom = info.is_some_and(|i| i.oom_killed) || exits.iter().any(|e| e.oom && now.saturating_sub(e.at_ms) <= OOM_WINDOW_MS);
        let restarting = c.state == "restarting";
        let count = info.and_then(|i| i.restart_count);
        let started_recently = info.and_then(|i| i.started_ms).is_some_and(|s| now.saturating_sub(s) <= LOOP_WINDOW_MS);
        let code = status_exit_code(&c.status).or_else(|| info.and_then(|i| i.exit_code).filter(|_| c.state != "running"));

        let looping = recent >= LOOP_EXITS || (count.unwrap_or(0) >= 3 && (restarting || started_recently)) || (restarting && info.is_none_or(|i| i.restart_count.is_none()));
        if looping {
            out.push(restart_loop(c, info, recent, code, oom));
        } else if oom {
            out.push(oom_killed(c, info, stats_of(o, &c.id)));
        } else if let Some(crash) = crashed(c, info, code, now) {
            out.push(crash);
        }
        if c.health.as_deref() == Some("unhealthy") {
            out.push(unhealthy(c, info));
        }
    }
}

fn restart_loop(c: &ObservedContainer, info: Option<&Inspected>, recent: usize, code: Option<i64>, oom: bool) -> Insight {
    let mut said = Vec::new();
    if recent > 0 {
        said.push(format!("It has exited {} in the last 10 minutes", plural(recent, "time", "times")));
    } else if let Some(n) = info.and_then(|i| i.restart_count) {
        said.push(format!("The engine has restarted it {}", plural(n.max(0) as usize, "time", "times")));
    } else {
        said.push("It's restarting again".to_string());
    }
    if let Some(code) = code {
        said.push(format!("last with exit code {code} ({})", exit_meaning(code)));
    }
    let detail = format!("{} exits soon after it starts, and its restart policy brings it straight back. {}.", c.name, said.join(", "));
    let recommendation = if oom {
        "It runs out of memory each time. Raise its memory limit or find what's using the memory, then restart it."
    } else {
        "Read its last log lines for the error it exits with and fix that. If it's meant to run once and stop, set its restart policy to no or on-failure."
    };
    let mut i = insight(InsightKind::RestartLoop, &c.name, Severity::Problem, container_subject(c), format!("{} keeps restarting", c.name), detail, recommendation);
    if recent > 0 {
        i.evidence.push(format!("Exited {} in the last 10 minutes", plural(recent, "time", "times")));
    }
    if let Some(n) = info.and_then(|i| i.restart_count) {
        i.evidence.push(format!("Restarts so far: {n}"));
    }
    if let Some(p) = info.and_then(|i| i.restart_policy.as_deref()) {
        i.evidence.push(format!("Restart policy: {p}"));
    }
    if let Some(code) = code {
        i.evidence.push(format!("Last exit code: {code} ({})", exit_meaning(code)));
    }
    if oom {
        i.evidence.push("Killed for running out of memory".into());
    }
    if let Some(e) = info.and_then(|i| i.error.as_deref()) {
        i.evidence.push(format!("Engine error: {}", clip(e, 200)));
    }
    i.evidence.push(format!("Image: {}", c.image));
    i.action = logs_of(c);
    i
}

fn oom_killed(c: &ObservedContainer, info: Option<&Inspected>, stats: Option<&ObservedStats>) -> Insight {
    let limit = info.and_then(|i| i.memory_limit);
    let (detail, recommendation) = match limit {
        Some(l) => (
            format!("The engine killed {} because it used all the memory it's allowed: its limit is {}.", c.name, bytes(l)),
            "Raise its memory limit, or find what in the app grows without bound (a cache, a leak, a large file read into memory).",
        ),
        None => (
            format!("The engine killed {} for running out of memory. It has no memory limit of its own, so it used all the memory the engine has.", c.name),
            "Set a memory limit on it so one leak can't starve every container, and find what in the app grows without bound. Give the engine more memory on the Resources page if the app really needs it.",
        ),
    };
    let mut i = insight(InsightKind::OomKilled, &c.name, Severity::Problem, container_subject(c), format!("{} ran out of memory", c.name), detail, recommendation);
    i.evidence.push("Out-of-memory kill: yes".into());
    match limit {
        Some(l) => i.evidence.push(format!("Memory limit: {}", bytes(l))),
        None => i.evidence.push("Memory limit: none set".into()),
    }
    if let Some(s) = stats.filter(|s| s.memory_limit > 0) {
        i.evidence.push(format!("Memory it can use, per stats: {}", bytes(s.memory_limit)));
    }
    i.evidence.push(format!("State: {} ({})", c.state, c.status));
    i.evidence.push(format!("Image: {}", c.image));
    i.action = open(format!("/containers/{}", encode(&c.id)), "Open Container");
    i
}

fn crashed(c: &ObservedContainer, info: Option<&Inspected>, code: Option<i64>, now: u64) -> Option<Insight> {
    let dead = c.state == "dead";
    if !dead && c.state != "exited" {
        return None;
    }
    // 130 and 143 are Ctrl+C and SIGTERM: a stop someone asked for. Unknown codes aren't claimed.
    if !dead && code.is_none_or(|x| matches!(x, 0 | 130 | 143)) {
        return None;
    }
    let recent = match info.and_then(|i| i.finished_ms) {
        Some(f) => now.saturating_sub(f) <= RECENT_CRASH_MS,
        None => status_is_recent(&c.status),
    };
    let title = match code {
        Some(x) if !dead => format!("{} stopped with exit code {x}", c.name),
        _ => format!("{} is dead", c.name),
    };
    let detail = match code {
        Some(x) => format!("Exit code {x} usually means {}. Its status: {}.", exit_meaning(x), c.status.trim()),
        None => format!("The engine couldn't stop or remove it cleanly. Its status: {}.", c.status.trim()),
    };
    let base = match code {
        Some(126 | 127) => "Check its command and entrypoint: the program it runs isn't in the image, or can't be run.",
        Some(137) => "If nobody stopped it, it was probably killed for memory: give it more, then start it again.",
        Some(139) => "The program crashed. Check its last log lines, and try the image's previous version.",
        Some(125) => "Read the engine error below and fix the container's settings.",
        _ => "Read its last log lines for the error, fix it, then start it again.",
    };
    let recommendation = if recent { base.to_string() } else { format!("{base} If you don't need it any more, remove it.") };
    let severity = if recent { Severity::Problem } else { Severity::Info };
    let mut i = insight(InsightKind::Crashed, &c.name, severity, container_subject(c), title, detail, &recommendation);
    if let Some(x) = code {
        i.evidence.push(format!("Exit code: {x} ({})", exit_meaning(x)));
    }
    i.evidence.push(format!("Status: {}", c.status.trim()));
    if let Some(e) = info.and_then(|i| i.error.as_deref()) {
        i.evidence.push(format!("Engine error: {}", clip(e, 200)));
    }
    i.evidence.push(format!("Image: {}", c.image));
    i.action = logs_of(c);
    Some(i)
}

fn unhealthy(c: &ObservedContainer, info: Option<&Inspected>) -> Insight {
    let mut detail = match info.and_then(|i| i.failing_streak).filter(|n| *n > 0) {
        Some(n) => format!("Its health check has failed {} in a row.", plural(n as usize, "time", "times")),
        None => "The engine marks it unhealthy: its health check keeps failing.".to_string(),
    };
    if let Some(last) = info.and_then(|i| i.last_check.as_deref()) {
        detail.push_str(&format!(" The latest check returned {last}."));
    }
    let mut i = insight(
        InsightKind::Unhealthy,
        &c.name,
        Severity::Problem,
        container_subject(c),
        format!("{} is failing its health check", c.name),
        detail,
        "Check its logs to see whether the app is really down. If the app works, fix the check: it may need a tool the image doesn't have (curl, wget), or more time to start.",
    );
    if let Some(cmd) = info.and_then(|i| i.healthcheck.as_deref()) {
        i.evidence.push(format!("Health check: {}", clip(cmd, 200)));
    }
    if let Some(n) = info.and_then(|i| i.failing_streak) {
        i.evidence.push(format!("Failed checks in a row: {n}"));
    }
    if let Some(last) = info.and_then(|i| i.last_check.as_deref()) {
        i.evidence.push(format!("Latest check: {last}"));
    }
    i.evidence.push(format!("Status: {}", c.status.trim()));
    i.action = Some(Action::Restart { id: c.id.clone(), name: c.name.clone() });
    i
}

// ───────────── Live usage: memory and CPU ─────────────

fn usage(o: &Observed, g: &Gathered, out: &mut Vec<Insight>) {
    for s in &o.stats {
        let Some(c) = o.containers.iter().find(|c| same_id(&c.id, &s.id) && c.state == "running") else { continue };
        let info = inspected_of(g, &c.id);
        let stats_tab = format!("/containers/{}?tab=stats", encode(&c.id));
        if let Some(mut i) = memory_near(c, s, info).or_else(|| memory_growing(c, s)) {
            i.action = open(stats_tab.clone(), "Open Stats");
            out.push(i);
        }
        if let Some(mut i) = cpu_pegged(c, s, info, o.cpus) {
            i.action = open(stats_tab, "Open Stats");
            out.push(i);
        }
    }
}

fn limit_words(info: Option<&Inspected>, limit: u64) -> String {
    match info {
        Some(i) if i.memory_limit.is_some() => format!("its {} limit", bytes(limit)),
        Some(_) => format!("the {} the engine has (it has no limit of its own)", bytes(limit)),
        None => format!("the {} it can use", bytes(limit)),
    }
}

fn memory_near(c: &ObservedContainer, s: &ObservedStats, info: Option<&Inspected>) -> Option<Insight> {
    let limit = s.memory_limit;
    let recent = window(&s.recent, 60_000);
    let span = recent.last()?.t.saturating_sub(recent.first()?.t);
    if limit == 0 || recent.len() < 3 || span < 20_000 || recent.iter().any(|x| (x.memory as f64) < limit as f64 * 0.9) {
        return None;
    }
    let last = recent.last()?.memory;
    let pct = last as f64 * 100.0 / limit as f64;
    let severity = if pct >= 97.0 { Severity::Problem } else { Severity::Warning };
    let mut i = insight(
        InsightKind::MemoryNearLimit,
        &c.name,
        severity,
        container_subject(c),
        format!("{} is close to its memory limit", c.name),
        format!("It has stayed above 90% of {} for the last {} seconds, and uses {} ({pct:.0}%) now.", limit_words(info, limit), span / 1000, bytes(last)),
        "Raise its memory limit before the engine kills it for running out, or find what keeps growing in the app.",
    );
    i.evidence.push(format!("Memory now: {} of {} ({pct:.0}%)", bytes(last), bytes(limit)));
    i.evidence.push(format!("Above 90% in all {} samples over {} seconds", recent.len(), span / 1000));
    if let Some(l) = info.and_then(|i| i.memory_limit) {
        i.evidence.push(format!("Memory limit set on the container: {}", bytes(l)));
    }
    Some(i)
}

fn memory_growing(c: &ObservedContainer, s: &ObservedStats) -> Option<Insight> {
    let trend = window(&s.trend, 60 * 60_000);
    let (first, last) = (trend.first()?, trend.last()?);
    let span = last.t.saturating_sub(first.t);
    if trend.len() < 6 || span < 10 * 60_000 {
        return None;
    }
    let growth = last.memory.saturating_sub(first.memory);
    let rising = trend.windows(2).filter(|w| w[1].memory as f64 >= w[0].memory as f64 * 0.99).count();
    let peak = trend.iter().map(|x| x.memory).max().unwrap_or(0);
    if growth < 64 * MB || (last.memory as f64) < first.memory as f64 * 1.25 || (rising as f64) < (trend.len() - 1) as f64 * 0.8 || (last.memory as f64) < peak as f64 * 0.95 {
        return None;
    }
    let per_minute = growth as f64 / (span as f64 / 60_000.0);
    let eta = (s.memory_limit > last.memory && per_minute > 0.0).then(|| ((s.memory_limit - last.memory) as f64 / per_minute) as u64);
    let mut detail = format!("It grew from {} to {} over {}, about {} a minute, without settling.", bytes(first.memory), bytes(last.memory), minutes(span), bytes(per_minute as u64));
    if let Some(m) = eta {
        detail.push_str(&format!(" At this rate it reaches {} in about {}.", bytes(s.memory_limit), minutes(m * 60_000)));
    }
    let severity = if eta.is_some_and(|m| m <= 30) { Severity::Problem } else { Severity::Warning };
    let mut i = insight(
        InsightKind::MemoryGrowing,
        &c.name,
        severity,
        container_subject(c),
        format!("{}'s memory keeps growing", c.name),
        detail,
        "This looks like a leak or a cache with no bound. Check the app's caches, buffers and connection pools, and set a memory limit so it can't take the whole engine down.",
    );
    i.evidence.push(format!("Memory {} → {} over {} ({} samples)", bytes(first.memory), bytes(last.memory), minutes(span), trend.len()));
    i.evidence.push(format!("Rose in {rising} of {} intervals", trend.len() - 1));
    if s.memory_limit > 0 {
        i.evidence.push(format!("Memory it can use: {}", bytes(s.memory_limit)));
    }
    Some(i)
}

fn cpu_pegged(c: &ObservedContainer, s: &ObservedStats, info: Option<&Inspected>, engine_cpus: Option<f64>) -> Option<Insight> {
    let explicit = info.and_then(|i| i.cpu_limit);
    let cpus = explicit.or(engine_cpus).filter(|n| *n > 0.0)?;
    let recent = window(&s.recent, 150_000);
    let span = recent.last()?.t.saturating_sub(recent.first()?.t);
    if recent.len() < 10 || span < 90_000 {
        return None;
    }
    let capacity = cpus * 100.0;
    let avg = recent.iter().map(|x| x.cpu).sum::<f64>() / recent.len() as f64;
    let min = recent.iter().map(|x| x.cpu).fold(f64::INFINITY, f64::min);
    if avg < capacity * 0.9 || min < capacity * 0.7 {
        return None;
    }
    let cpus_word = |n: f64| if (n - 1.0).abs() < f64::EPSILON { "1 CPU".to_string() } else { format!("{} CPUs", (n * 100.0).round() / 100.0) };
    let (against, recommendation) = match explicit {
        Some(n) => (format!("its limit of {}", cpus_word(n)), "If it's busy on purpose, raise its CPU limit. Otherwise look for a busy loop or a retry storm in its logs."),
        None => (
            format!("all {} the engine has", cpus_word(cpus)),
            "Something in it is busy on every CPU. Look for a busy loop or a retry storm in its logs, and set a CPU limit so it can't starve other containers.",
        ),
    };
    let mut i = insight(
        InsightKind::CpuPegged,
        &c.name,
        Severity::Warning,
        container_subject(c),
        format!("{} is using all the CPU it can", c.name),
        format!("It has averaged {avg:.0}% CPU for the last {} seconds, against {against} ({capacity:.0}%).", span / 1000),
        recommendation,
    );
    i.evidence.push(format!("CPU average {avg:.0}%, lowest {min:.0}%, over {} samples", recent.len()));
    i.evidence.push(format!("Capacity: {capacity:.0}% ({})", if explicit.is_some() { "the container's limit" } else { "the engine's CPUs" }));
    Some(i)
}

// ───────────── Space that can be reclaimed ─────────────

fn none_word(v: Option<&str>) -> bool {
    v.is_none_or(|s| s.trim().is_empty() || s == "<none>")
}

fn usage_row<'a>(o: &'a Observed, kind: &str) -> Option<&'a super::ObservedUsage> {
    o.disk.as_ref()?.iter().find(|u| u.kind == kind)
}

/// Below this, a drive is nearly out of room whatever its size.
pub const DISK_LOW: u64 = 5 * GB;
pub const DISK_CRITICAL: u64 = 2 * GB;
/// A big drive under 5% free is low too, up to this much free.
const DISK_LOW_PERCENT_CAP: u64 = 15 * GB;

/// A drive holding the engine's data or Quayside's that's nearly full. Engines' VM disks can't grow
/// on a full drive, and their file systems go read-only, which the engine reports only as write
/// errors from inside the VM.
fn low_disk(g: &Gathered, out: &mut Vec<Insight>) {
    for d in &g.drives {
        let percent = if d.total_bytes > 0 { d.free_bytes as f64 * 100.0 / d.total_bytes as f64 } else { 100.0 };
        let low = d.free_bytes < DISK_LOW || (percent < 5.0 && d.free_bytes < DISK_LOW_PERCENT_CAP);
        if !low {
            continue;
        }
        let severity = if d.free_bytes < DISK_CRITICAL { Severity::Problem } else { Severity::Warning };
        let consequence = match d.engine {
            Some(engine) => format!(
                "When it fills, {}'s disk can't grow: its file system turns read-only, and containers, pulls and builds fail with write errors until there's room again.",
                engine.display_name()
            ),
            None => "When it fills, builds, scans and downloads fail.".to_string(),
        };
        let what = match d.engine {
            Some(engine) => format!("{}'s data", engine.display_name()),
            None => "Quayside's data".to_string(),
        };
        let mut i = insight(
            InsightKind::LowDisk,
            &d.root,
            severity,
            Subject { kind: SubjectKind::Engine, id: d.root.clone(), name: d.root.clone() },
            format!("{} has {} free", d.root, bytes(d.free_bytes)),
            format!("{} has {} free of {}. {consequence}", d.root, bytes(d.free_bytes), bytes(d.total_bytes)),
            &format!("Free space on {} or move {what} to a drive with more room. Storage shows what takes the space and does both.", d.root),
        );
        i.evidence.push(format!("{}: {} free of {} ({percent:.1}%)", d.root, bytes(d.free_bytes), bytes(d.total_bytes)));
        i.evidence.extend(d.holds.iter().cloned());
        i.action = open("/storage".into(), "Open Storage");
        out.push(i);
    }
}

/// An engine's data disk close to its limit. It stops growing there even with room on the drive,
/// and the engine then fails with the same write errors as on a full drive.
fn data_disk_full(g: &Gathered, out: &mut Vec<Insight>) {
    let Some(d) = &g.data_disk else { return };
    if d.limit_bytes == 0 || (d.free_bytes >= DISK_LOW && d.free_bytes * 10 >= d.limit_bytes) {
        return;
    }
    let severity = if d.free_bytes < DISK_CRITICAL { Severity::Problem } else { Severity::Warning };
    let mut i = insight(
        InsightKind::DataDiskFull,
        &d.label,
        severity,
        Subject { kind: SubjectKind::Engine, id: String::new(), name: d.label.clone() },
        format!("{}'s data disk has {} free", d.label, bytes(d.free_bytes)),
        format!(
            "It holds {} and can't grow past its limit of {}, whatever room the drive has. When it fills, containers, pulls and builds fail with write errors.",
            bytes(d.used_bytes),
            bytes(d.limit_bytes)
        ),
        "Raise its limit in Storage, or remove images, containers and build cache you don't need.",
    );
    i.evidence.push(format!("{}'s data disk: {} used, {} free, limit {}", d.label, bytes(d.used_bytes), bytes(d.free_bytes), bytes(d.limit_bytes)));
    i.action = open("/storage".into(), "Open Storage");
    out.push(i);
}

/// A WSL disk counts as bloated once it takes this many times what it holds, with this much to
/// free: deleting files inside never shrinks the file on its own.
pub const WSL_BLOAT_TIMES: u64 = 3;
pub const WSL_BLOAT_MIN: u64 = 5 * GB;

/// A size on the drive as the Storage page writes it, in decimal units as container CLIs do, so the
/// insight and the Compact preview it opens give the same number.
fn drive_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{n} B");
    }
    if value >= 100.0 {
        return format!("{value:.0} {}", UNITS[unit]);
    }
    let text = format!("{value:.1}");
    format!("{} {}", text.strip_suffix(".0").unwrap_or(&text), UNITS[unit])
}

/// One of Quayside's engines' WSL disks taking several times what it holds, from what the Storage
/// page last measured. Compact Now gives the rest back.
fn wsl_disk_bloat(g: &Gathered, out: &mut Vec<Insight>) {
    let Some(wsl) = &g.wsl else { return };
    for d in &wsl.disks {
        if d.reclaimable_bytes < WSL_BLOAT_MIN || d.on_disk_bytes < WSL_BLOAT_TIMES * d.used_bytes.max(GB) {
            continue;
        }
        let severity = if d.reclaimable_bytes >= 20 * GB { Severity::Warning } else { Severity::Info };
        let (on_disk, used, free) = (drive_bytes(d.on_disk_bytes), drive_bytes(d.used_bytes), drive_bytes(d.reclaimable_bytes));
        let mut i = insight(
            InsightKind::WslDiskBloat,
            &d.id,
            severity,
            Subject { kind: SubjectKind::Engine, id: String::new(), name: d.name.clone() },
            format!("{} takes {on_disk} for {used} of data", d.name),
            format!(
                "Its file takes {on_disk} on the drive while {used} is used inside. Deleting files inside a WSL disk never shrinks its file, so it stays as large as it ever got."
            ),
            &format!("Compact it on the Storage page to free about {free}. Windows asks for administrator approval first."),
        );
        i.evidence.push(format!("{}: {on_disk} on the drive, {used} used inside", d.path));
        i.evidence.push(format!("About {free} reclaimable"));
        i.action = open(format!("/storage?wsl=compact&disk={}", encode(&d.id)), "Compact…");
        out.push(i);
    }
}

/// The VM the engine runs in holding far more memory than its containers use, once the window has
/// stats for every running container (or none runs).
fn wsl_memory_held(o: &Observed, g: &Gathered, out: &mut Vec<Insight>) {
    let Some(vm) = g.wsl.as_ref().and_then(|w| w.vm.as_ref()) else { return };
    let running: Vec<&ObservedContainer> = o.containers.iter().filter(|c| c.state == "running").collect();
    let sampled = |c: &ObservedContainer| o.stats.iter().find(|s| same_id(&s.id, &c.id)).and_then(|s| s.recent.last().or(s.trend.last())).map(|s| s.memory);
    let Some(used) = running.iter().map(|c| sampled(c)).sum::<Option<u64>>() else { return };
    let spare = vm.held_bytes.saturating_sub(used);
    if vm.held_bytes < 4 * GB || vm.held_bytes < 3 * used.max(512 * MB) || spare < 3 * GB || vm.cache_bytes.is_some_and(|c| c < GB) {
        return;
    }
    let severity = if spare >= 8 * GB { Severity::Warning } else { Severity::Info };
    let containers = match running.len() {
        0 => "no container is running".to_string(),
        1 => format!("1 container uses {}", bytes(used)),
        n => format!("{n} containers use {}", bytes(used)),
    };
    let cache = vm.cache_bytes.map(|c| format!(" {} of it is file cache WSL hasn't given back yet.", bytes(c))).unwrap_or_default();
    let mut i = insight(
        InsightKind::WslMemoryHeld,
        &vm.id,
        severity,
        Subject { kind: SubjectKind::Engine, id: String::new(), name: vm.label.clone() },
        format!("{} holds {} of this PC's memory", vm.label, bytes(vm.held_bytes)),
        format!("{} holds {} while {containers}.{cache}", vm.label, bytes(vm.held_bytes)),
        "Reclaim Now on the Storage page gives the cache back, and turning on Give memory back to Windows keeps doing it.",
    );
    i.evidence.push(format!("{}: {} held", vm.label, bytes(vm.held_bytes)));
    if let Some(c) = vm.cache_bytes {
        i.evidence.push(format!("File cache inside: {}", bytes(c)));
    }
    i.evidence.push(format!("Running containers: {}", bytes(used)));
    i.action = open("/storage?wsl=memory".into(), "Reclaim Memory");
    out.push(i);
}

fn watts(w: f64) -> String {
    if w < 0.01 {
        "under 0.01 W".into()
    } else if w < 10.0 {
        format!("{w:.2} W")
    } else {
        format!("{w:.0} W")
    }
}

/// Engines in a VM that kept a CPU busy with no container running, as energy estimates sampled
/// them: the engine in use, or another one idling beside it. Resource saver can stop such an engine
/// once it's in Labs; until then the insight doesn't mention it.
fn engine_idle_cpu(g: &Gathered, out: &mut Vec<Insight>) {
    for e in g.energy.iter().filter(|e| e.rests && e.resource_saver != Some(true)) {
        let name = e.engine.display_name();
        let percent = (e.cpu * 100.0).round().max(1.0);
        let span = minutes(e.minutes.saturating_mul(60_000));
        let whose = if e.shared { format!("{}, which {name} shares with your other WSL distros,", e.label) } else { e.label.clone() };
        let mut recommendation = match e.resource_saver {
            Some(false) => "Turn on Resource saver in Settings > Labs.".to_string(),
            _ => "Stop the engine while you don't need it.".to_string(),
        };
        if e.shared {
            recommendation.push_str(" Something in another distro may be what keeps WSL's VM busy, so check those too.");
        }
        let key = serde_json::to_value(e.engine).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let cost = if e.measured { format!("{}, as macOS counts it", watts(e.watts)) } else { format!("about {} by Quayside's estimate", watts(e.watts)) };
        let mut i = insight(
            InsightKind::EngineIdleCpu,
            &key,
            if e.on_battery { Severity::Warning } else { Severity::Info },
            engine_subject(e.engine),
            format!("{name} keeps a CPU busy with nothing running"),
            format!("{whose} used {percent:.0}% of a CPU for {span} while no container ran: {cost}."),
            &recommendation,
        );
        i.evidence.push(format!("{}: {percent:.0}% of a CPU on average, over {} samples", e.label, e.samples));
        i.evidence.push(if e.measured {
            format!("{}, from macOS's count of its processes' energy", watts(e.watts))
        } else {
            format!("About {}, estimated from CPU time and a {:.0} W {} processor", watts(e.watts), e.rated_w, if e.laptop { "laptop" } else { "desktop" })
        });
        if e.on_battery {
            i.evidence.push(match e.draw_w {
                Some(draw) => format!("On battery, drawing {}", watts(draw)),
                None => "On battery".to_string(),
            });
        }
        i.action = match e.resource_saver {
            Some(false) => open("/settings?section=labs".into(), "Open Labs"),
            _ => open("/settings?section=engines".into(), "Open Engines"),
        };
        out.push(i);
    }
}

/// Why a pull failed on the network, from the engine's error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullTrouble {
    /// The registry, or a proxy that inspects HTTPS, presented a certificate the engine doesn't trust.
    Certificate,
    /// The proxy refused the connection, asked for a sign-in, or couldn't be reached.
    Proxy,
    /// The registry couldn't be reached at all.
    Unreachable,
}

impl PullTrouble {
    fn key(self) -> &'static str {
        match self {
            PullTrouble::Certificate => "certificate",
            PullTrouble::Proxy => "proxy",
            PullTrouble::Unreachable => "unreachable",
        }
    }
}

/// Reads a pull's error the way Docker, Podman and WSL Containers word it.
pub fn pull_trouble(message: &str) -> Option<PullTrouble> {
    let m = message.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if any(&[
        "x509:",
        "certificate signed by unknown authority",
        "certificate is not trusted",
        "certificate verify failed",
        "unable to get local issuer certificate",
        "self-signed certificate",
        "self signed certificate",
        "failed to verify certificate",
    ]) {
        return Some(PullTrouble::Certificate);
    }
    if any(&["proxyconnect", "proxy authentication required", "407 proxy", "proxy error"]) {
        return Some(PullTrouble::Proxy);
    }
    if any(&[
        "i/o timeout",
        "no such host",
        "connection refused",
        "network is unreachable",
        "tls handshake timeout",
        "context deadline exceeded",
        "temporary failure in name resolution",
        "connection reset by peer",
        "server misbehaving",
    ]) {
        return Some(PullTrouble::Unreachable);
    }
    None
}

/// Pulls failing on the network: at the proxy, on a certificate the engine doesn't trust, or
/// going around the proxy Quayside's own connections use. Only Settings > Network can fix these,
/// so the insight says what it found there.
fn pull_network(engine: EngineKind, g: &Gathered, out: &mut Vec<Insight>) {
    let Some(latest) = g.pulls.last() else { return };
    let Some(trouble) = pull_trouble(&latest.message) else { return };
    let n = &g.network;
    // An unreachable registry is the proxy's business only when Quayside uses one.
    if trouble == PullTrouble::Unreachable && n.proxy.is_none() {
        return;
    }
    let row = n.engine.as_ref();
    let who = row.map(|r| r.name.clone()).unwrap_or_else(|| engine.display_name().to_string());
    let (title, why) = match trouble {
        PullTrouble::Certificate => (
            format!("Pulls fail on a certificate {who} doesn't trust"),
            "The registry, or a proxy that inspects HTTPS, presented a certificate signed by an authority the engine doesn't trust.",
        ),
        PullTrouble::Proxy => ("Pulls fail at the proxy".to_string(), "The proxy refused the connection, wasn't reachable, or asked for a sign-in."),
        PullTrouble::Unreachable => (format!("{who} pulls around your proxy"), "The registry couldn't be reached directly."),
    };
    let quayside = match (&n.proxy, n.certificates) {
        (Some(proxy), 0) => format!(" Quayside's own connections go through {proxy}."),
        (Some(proxy), c) => format!(" Quayside's own connections go through {proxy} and trust {}.", plural(c, "added certificate", "added certificates")),
        (None, 0) => String::new(),
        (None, c) => format!(" Quayside trusts {}.", plural(c, "added certificate", "added certificates")),
    };
    let message = clip(&latest.message, 300);
    let stop = if message.ends_with(['.', '!', '?', '…']) { "" } else { "." };
    let detail = format!("Pulling {} failed: {message}{stop} {why}{quayside}", latest.reference);
    use crate::engine::proxy::engines::ApplyState;
    let recommendation = match (row.map(|r| r.state), trouble, engine) {
        (_, _, EngineKind::Wslc) => {
            "WSL Containers can't take a proxy or added certificates for its pulls yet (microsoft/WSL#40981). Docker Engine and Podman can: switch engines, or pull on another network.".to_string()
        }
        (Some(ApplyState::ReadOnly), _, _) => {
            format!("{who} sets its own proxy and certificates. Change them in {}.", row.and_then(|r| r.elsewhere.clone()).unwrap_or_else(|| "its own settings".into()))
        }
        (Some(ApplyState::NotApplied), _, _) => format!("Apply Quayside's proxy and certificates to {who} in Settings > Network."),
        (Some(ApplyState::NeedsRestart), _, _) => format!("Quayside already wrote its proxy and certificates into {who}. Restart it from Settings > Network so it reads them."),
        (_, PullTrouble::Certificate, _) => {
            format!("In Settings > Network, press Test: it names the certificate your network signs with and adds it. Then apply it to {who}.")
        }
        (_, PullTrouble::Proxy, _) => "Check the proxy's address and sign-in in Settings > Network and press Test, then apply them to the engine.".to_string(),
        (_, PullTrouble::Unreachable, _) => format!("Apply Quayside's proxy to {who} in Settings > Network."),
    };
    let mut i = insight(InsightKind::PullNetwork, trouble.key(), Severity::Problem, engine_subject(engine), title, detail, &recommendation);
    for p in g.pulls.iter().rev().take(3) {
        i.evidence.push(clip(&format!("{}: {}", p.reference, p.message), 400));
    }
    if let Some(proxy) = &n.proxy {
        i.evidence.push(format!("Quayside's proxy: {proxy}"));
    }
    if let Some(r) = row {
        i.evidence.push(format!("Settings > Network, {}: {}", r.name, r.summary));
    }
    i.action = open("/settings?section=network".into(), "Open Network Settings");
    out.push(i);
}

/// A Docker API pipe another account or a sandboxed program holds. Docker clients can't tell who
/// answers a pipe, so what they send goes to that program, which can answer in Quayside's place.
/// Quayside can't take the pipe from it; the `quayside` context points past it.
fn docker_pipes(g: &Gathered, out: &mut Vec<Insight>) {
    use crate::dockerapi::holder::Holder;
    for p in g.pipes.iter().filter(|p| p.holder.untrusted()) {
        let who = if matches!(p.holder, Holder::Sandboxed { .. }) { "A sandboxed program" } else { "Another account" };
        let reach = if p.own { "Docker tools with DOCKER_HOST set to it reach" } else { "Docker tools with no context reach" };
        let moved =
            p.instead.as_ref().map(|instead| format!(" Quayside serves on {instead} instead, and the quayside context follows it.")).unwrap_or_default();
        let detail = format!(
            "{} holds it, so {reach} that program instead of Quayside. It sees what they send, docker login passwords and build contexts included, and can answer in Quayside's place.{moved}",
            p.holder.who()
        );
        let recommendation = format!(
            "Use the quayside context (docker context use quayside), which points at a pipe Quayside holds, or {}. Quayside takes the pipe once it's free.",
            p.holder.fix()
        );
        let subject = Subject { kind: SubjectKind::Engine, id: String::new(), name: "Docker API".into() };
        let mut i =
            insight(InsightKind::DockerPipeTaken, &p.address, Severity::Warning, subject, format!("{who} holds {}", p.address), detail, &recommendation);
        if let Some(pid) = p.pid {
            i.evidence.push(format!("Process {pid} serves {}", p.address));
        }
        i.evidence.push(match &p.holder {
            Holder::Account { name: Some(name) } => format!("It runs as {name}"),
            Holder::Account { name: None } => "It runs as another account, which Windows doesn't name".into(),
            Holder::Sandboxed { program: Some(program) } => format!("It runs as you, below Medium integrity: {program}"),
            _ => "It runs as you, below Medium integrity".into(),
        });
        i.action = open("/settings?section=docker-api".into(), "Open Docker API Settings");
        out.push(i);
    }
}

fn reclaimable(engine: EngineKind, o: &Observed, out: &mut Vec<Insight>) {
    if let Some(images) = &o.images {
        let mut seen = HashSet::new();
        let dangling: Vec<&ObservedImage> = images
            .iter()
            .filter(|i| none_word(i.repository.as_deref()) && none_word(i.tag.as_deref()) && i.containers.unwrap_or(0) == 0 && seen.insert(i.id.clone()))
            .collect();
        let size: u64 = dangling.iter().filter_map(|i| i.size_bytes).sum();
        if !dangling.is_empty() && size >= 100 * MB {
            let mut i = insight(
                InsightKind::DanglingImages,
                "",
                if size >= 5 * GB { Severity::Warning } else { Severity::Info },
                engine_subject(engine),
                format!("{} take {}", plural(dangling.len(), "unnamed image", "unnamed images"), bytes(size)),
                "They have no name or tag: older copies left behind when a newer pull or build took their tag. No container uses them.".into(),
                "Remove them. Nothing uses them, and pulling or building again brings back anything you need.",
            );
            i.evidence.push(format!("Unnamed images: {}, {} in all", dangling.len(), bytes(size)));
            i.action = Some(Action::Prune { target: PruneTargetName::DanglingImages });
            out.push(i);
        }
    }

    if let Some(cache) = usage_row(o, "buildCache")
        && let Some(r) = cache.reclaimable_bytes.filter(|r| *r >= GB)
    {
        let mut i = insight(
            InsightKind::BuildCache,
            "",
            if r >= 10 * GB { Severity::Warning } else { Severity::Info },
            engine_subject(engine),
            format!("The build cache holds {} you can clear", bytes(r)),
            format!("{} keeps layers from earlier builds to speed up the next one. {} of it isn't used by any image now.", engine.display_name(), bytes(r)),
            "Clear it if you need the space. The next build of each image takes longer while the cache fills again.",
        );
        i.evidence.push(format!("Build cache: {} reclaimable of {}", bytes(r), cache.size_bytes.map(bytes).unwrap_or_else(|| "unknown".into())));
        // Only engines with BuildKit expose their build cache to clear.
        if crate::engine::builders::clears_cache(engine) {
            i.action = Some(Action::Prune { target: PruneTargetName::BuildCache });
        }
        out.push(i);
    }

    let stopped: Vec<&ObservedContainer> = o.containers.iter().filter(|c| matches!(c.state.as_str(), "exited" | "created" | "dead")).collect();
    let stopped_size = usage_row(o, "containers").and_then(|u| u.reclaimable_bytes).unwrap_or(0);
    if stopped.len() >= 10 || (!stopped.is_empty() && stopped_size >= GB) {
        let size_words = if stopped_size > 0 { format!(", and together their files take {}", bytes(stopped_size)) } else { String::new() };
        let mut i = insight(
            InsightKind::StoppedContainers,
            "",
            Severity::Info,
            engine_subject(engine),
            format!("{} are sitting idle", plural(stopped.len(), "stopped container", "stopped containers")),
            format!("They've stopped and nothing restarts them{size_words}."),
            "Remove the ones you don't need. Removing every stopped container also removes stopped apps' containers; starting those apps again recreates them.",
        );
        let list: Vec<&str> = stopped.iter().map(|c| c.name.as_str()).collect();
        i.evidence.push(format!("Stopped: {}", names(&list, 8)));
        if stopped_size > 0 {
            i.evidence.push(format!("Their writable layers: {}", bytes(stopped_size)));
        }
        i.action = Some(Action::Prune { target: PruneTargetName::Containers });
        out.push(i);
    }

    // WSL Containers doesn't report volume sizes or use, so there's nothing to say there.
    if let Some(v) = usage_row(o, "volumes")
        && let Some(r) = v.reclaimable_bytes.filter(|r| *r >= 500 * MB)
        && v.count > v.active
    {
        let unused = (v.count - v.active) as usize;
        let mut i = insight(
            InsightKind::UnusedVolumes,
            "",
            Severity::Info,
            Subject { kind: SubjectKind::Volume, id: String::new(), name: "Unused volumes".into() },
            format!("{} hold {}", plural(unused, "unused volume", "unused volumes"), bytes(r)),
            "No container mounts them. Volumes keep data, so check before removing: a stopped app's database may live in one.".into(),
            "Look through them on the Volumes page and remove the ones you don't need.",
        );
        i.evidence.push(format!("Volumes: {} of {} unused, {} reclaimable", unused, v.count, bytes(r)));
        i.action = open("/volumes".into(), "Open Volumes");
        out.push(i);
    }

    if let Some(u) = usage_row(o, "images")
        && let Some(r) = u.reclaimable_bytes.filter(|r| *r >= 5 * GB)
    {
        let unused = u.count.saturating_sub(u.active) as usize;
        let mut i = insight(
            InsightKind::UnusedImages,
            "",
            Severity::Info,
            engine_subject(engine),
            format!("Images no container uses take {}", bytes(r)),
            format!("{} of {} images aren't used by any container.", unused, u.count),
            "Remove the ones you no longer need. Anything you remove can be pulled or built again.",
        );
        i.evidence.push(format!("Images: {} of {} unused, {} reclaimable", unused, u.count, bytes(r)));
        i.action = open("/storage".into(), "Open Storage");
        out.push(i);
    }
}

// ───────────── Vulnerabilities with fixes ─────────────

fn reference(i: &ObservedImage) -> Option<String> {
    let repo = i.repository.as_deref().filter(|r| !none_word(Some(r)))?;
    Some(match i.tag.as_deref().filter(|t| !none_word(Some(t))) {
        Some(tag) => format!("{repo}:{tag}"),
        None => repo.to_string(),
    })
}

fn days_ago(ms: u64, now: u64) -> String {
    match now.saturating_sub(ms) / 86_400_000 {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

fn vulnerabilities(o: &Observed, g: &Gathered, now: u64, out: &mut Vec<Insight>) {
    // Without the image list Quayside can't tell whether a report is still about what's here.
    let Some(images) = &o.images else { return };
    for r in g.reports.iter().filter(|r| r.fixable_critical + r.fixable_high > 0) {
        let by_id = r.image_id.as_deref().and_then(|id| images.iter().find(|i| same_id(&i.id, id)));
        let by_name = images.iter().find(|i| reference(i).as_deref() == Some(r.image.as_str()));
        let Some(image) = by_id.or(by_name.filter(|_| r.image_id.is_none())) else { continue };
        let users: Vec<&ObservedContainer> = o.containers.iter().filter(|c| c.image == r.image || same_id(&c.image, &image.id)).collect();
        let running: Vec<&str> = users.iter().filter(|c| c.state == "running").map(|c| c.name.as_str()).collect();
        let severity = match (r.fixable_critical > 0, !running.is_empty()) {
            (true, true) => Severity::Problem,
            (true, false) | (false, true) => Severity::Warning,
            (false, false) => Severity::Info,
        };
        let total = r.fixable_critical + r.fixable_high;
        let usage = if running.is_empty() { " No running container uses it.".to_string() } else { format!(" Running containers use it: {}.", names(&running, 4)) };
        let mut i = insight(
            InsightKind::FixableVulnerabilities,
            &r.image,
            severity,
            Subject { kind: SubjectKind::Image, id: r.image.clone(), name: r.image.clone() },
            format!("{} has {} with fixes available", r.image, plural(total, "serious vulnerability", "serious vulnerabilities")),
            format!("The last scan, {}, found {} critical and {} high findings that have a fixed version.{usage}", days_ago(r.scanned_ms, now), r.fixable_critical, r.fixable_high),
            "Rebuild it on a newer base image tag, or upgrade the packages below in its Dockerfile, then scan it again.",
        );
        i.evidence.extend(r.top.iter().cloned());
        i.evidence.push(format!("Scanned {}", days_ago(r.scanned_ms, now)));
        if !running.is_empty() {
            i.evidence.push(format!("Running containers: {}", names(&running, 6)));
        }
        i.action = open(format!("/images/{}?tab=security", encode(&r.image)), "Review Findings");
        out.push(i);
    }
}

// ───────────── Image updates ─────────────

/// Updates the last check found for images still here: one note listing them, and a warning for
/// each that fixes critical vulnerabilities or drops the signature the image here has.
fn updates(o: &Observed, g: &Gathered, out: &mut Vec<Insight>) {
    let Some(images) = &o.images else { return };
    let here: Vec<&super::UpdateFacts> = g.updates.iter().filter(|u| images.iter().any(|i| same_id(&i.id, &u.image_id))).collect();
    let review = |reference: &str| open(format!("/images/{}?tab=updates", encode(reference)), "Review Update");
    let subject = |reference: &str| Subject { kind: SubjectKind::Image, id: reference.to_string(), name: reference.to_string() };
    for u in &here {
        if let Some(fixed) = u.fixes_critical.filter(|n| *n > 0) {
            let added = u.new_critical.unwrap_or(0);
            let mut i = insight(
                InsightKind::UpdateFixesCritical,
                &u.reference,
                Severity::Warning,
                subject(&u.reference),
                format!("Updating {} fixes {}", u.reference, plural(fixed as usize, "critical vulnerability", "critical vulnerabilities")),
                format!(
                    "The image its tag points at now fixes {} the image here has{}.",
                    plural(fixed as usize, "critical vulnerability", "critical vulnerabilities"),
                    if added > 0 { format!(", and brings {}", plural(added as usize, "new critical one", "new critical ones")) } else { String::new() }
                ),
                "Review the update on the image's Updates tab, then update it and recreate its containers.",
            );
            i.evidence.push(format!("Critical vulnerabilities fixed: {fixed}"));
            i.evidence.push(format!("New critical vulnerabilities: {added}"));
            i.action = review(&u.reference);
            out.push(i);
        }
        if u.signed == Some(false) && u.current_signed == Some(true) {
            let mut i = insight(
                InsightKind::UnsignedUpdate,
                &u.reference,
                Severity::Warning,
                subject(&u.reference),
                format!("The update to {} isn't signed", u.reference),
                format!("The image here carries a signature, and the one {}'s tag points at now carries none.", u.reference),
                "Check who publishes the image before updating: the signature may follow shortly, or someone else may have pushed the tag.",
            );
            i.evidence.push("Image here: signed".into());
            i.evidence.push("Update: no signature".into());
            i.action = review(&u.reference);
            out.push(i);
        }
    }
    if here.is_empty() {
        return;
    }
    let refs: Vec<&str> = here.iter().map(|u| u.reference.as_str()).collect();
    let mut i = insight(
        InsightKind::ImageUpdates,
        "",
        Severity::Info,
        Subject { kind: SubjectKind::Engine, id: String::new(), name: "Images".into() },
        if here.len() == 1 { format!("An update is available for {}", refs[0]) } else { format!("{} image updates are available", here.len()) },
        format!("Newer images are published for {}.", names(&refs, 4)),
        "Review each update on its image's Updates tab: what changes, who signed it, and the containers it recreates.",
    );
    i.evidence.extend(here.iter().map(|u| match &u.published {
        Some(p) => format!("{}: published {}", u.reference, p.get(..10).unwrap_or(p)),
        None => u.reference.clone(),
    }));
    i.action = if here.len() == 1 { review(refs[0]) } else { open("/images?show=updates".into(), "View Updates") };
    out.push(i);
}

// ───────────── Apps: checks and network findings ─────────────

fn app_checks(o: &Observed, out: &mut Vec<Insight>) {
    let Some(apps) = &o.apps else { return };
    for app in apps {
        let problems = |list: &[ObservedFinding]| -> Vec<ObservedFinding> { list.iter().filter(|f| f.severity == "problem").cloned().collect() };
        let checks = problems(&app.checks);
        let network = problems(&app.network);
        let Some(first) = checks.first().or(network.first()) else { continue };
        let (title, severity, tab, label) = if checks.is_empty() {
            (format!("{} has {}", app.name, plural(network.len(), "network problem", "network problems")), Severity::Warning, "network", "Open Network")
        } else {
            (format!("{}'s checks found {}", app.name, plural(checks.len(), "problem", "problems")), Severity::Problem, "checks", "Open Checks")
        };
        let all: Vec<&ObservedFinding> = checks.iter().chain(network.iter()).collect();
        let more = match all.len() - 1 {
            0 => String::new(),
            1 => " And 1 more problem.".to_string(),
            n => format!(" And {n} more problems."),
        };
        let mut i = insight(
            InsightKind::AppChecks,
            &app.name,
            severity,
            Subject { kind: SubjectKind::App, id: app.name.clone(), name: app.name.clone() },
            title,
            format!("{}. {}{more}", first.title.trim_end_matches('.'), first.detail),
            &first.fix,
        );
        for f in all.iter().take(6) {
            let services = if f.containers.is_empty() { String::new() } else { format!(" [{}]", f.containers.join(", ")) };
            i.evidence.push(clip(&format!("{}{services}: {} Fix: {}", f.title, f.detail, f.fix), 400));
        }
        i.action = open(format!("/apps/{}?tab={tab}", encode(&app.name)), label);
        out.push(i);
    }
}

// ───────────── Images without a pinned version ─────────────

/// Pulled by a moving tag (`latest`, or none at all), not a version or digest.
pub fn unpinned_reference(image: &str) -> bool {
    if image.contains('@') || image.starts_with("localhost/") {
        return false;
    }
    let bare = image.trim_start_matches("sha256:");
    if bare.len() >= 12 && bare.chars().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let last = image.rsplit('/').next().unwrap_or(image);
    last.split_once(':').is_none_or(|(_, tag)| tag == "latest")
}

fn unpinned(o: &Observed, out: &mut Vec<Insight>) {
    let mut by_image: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in o.containers.iter().filter(|c| c.state == "running" && unpinned_reference(&c.image)) {
        // Compose names the images it builds after the project and service; those aren't pulled.
        let bare = c.image.rsplit_once(':').filter(|(_, t)| *t == "latest" && !t.contains('/')).map_or(c.image.as_str(), |(n, _)| n);
        if let (Some(p), Some(s)) = (&c.compose_project, &c.compose_service)
            && (bare == format!("{p}-{s}") || bare == format!("{p}_{s}"))
        {
            continue;
        }
        by_image.entry(c.image.as_str()).or_default().push(c.name.as_str());
    }
    for (image, users) in by_image {
        let tagged = image.rsplit('/').next().is_some_and(|l| l.contains(':'));
        let how = if tagged { "the latest tag" } else { "no tag, which means latest" };
        let name = image.rsplit_once(':').filter(|(_, t)| !t.contains('/')).map_or(image, |(n, _)| n);
        let mut i = insight(
            InsightKind::UnpinnedImage,
            image,
            Severity::Info,
            Subject { kind: SubjectKind::Image, id: image.to_string(), name: image.to_string() },
            format!("{image} isn't pinned to a version"),
            match users.len() {
                1 => format!("A running container uses it with {how}, so the next pull can change what runs without warning."),
                n => format!("{n} running containers use it with {how}, so the next pull can change what runs without warning."),
            },
            &format!("Pin a version tag (such as {name}:1.2) or a digest where it's started, and update it on purpose."),
        );
        i.evidence.push(format!("Image: {image}"));
        i.evidence.push(format!("Used by: {}", names(&users, 6)));
        out.push(i);
    }
}

// ───────────── Host ports two things want ─────────────

fn any_ip(ip: Option<&str>) -> bool {
    ip.is_none_or(|ip| matches!(ip.trim(), "" | "0.0.0.0" | "::" | "[::]"))
}

fn ips_overlap(a: Option<&str>, b: Option<&str>) -> bool {
    any_ip(a) || any_ip(b) || a.map(str::trim) == b.map(str::trim)
}

fn port_conflicts(o: &Observed, out: &mut Vec<Insight>) {
    struct Held<'a> {
        port: u16,
        protocol: String,
        ip: Option<&'a str>,
        by: &'a ObservedContainer,
    }
    let held: Vec<Held> = o
        .containers
        .iter()
        .filter(|c| c.state == "running")
        .flat_map(|c| {
            c.ports.iter().filter_map(move |p| Some(Held { port: p.host_port?, protocol: p.protocol.to_ascii_lowercase(), ip: p.host_ip.as_deref(), by: c }))
        })
        .collect();
    let holder = |port: u16, protocol: &str, ip: Option<&str>, not: &dyn Fn(&ObservedContainer) -> bool| {
        held.iter().find(|h| h.port == port && h.protocol == protocol.to_ascii_lowercase() && ips_overlap(h.ip, ip) && !not(h.by))
    };

    let mut flagged_apps = HashSet::new();
    for app in o.apps.iter().flatten().filter(|a| !matches!(a.phase.as_str(), "up" | "starting")) {
        let clashes: Vec<(u16, &str, &ObservedContainer)> = app
            .endpoints
            .iter()
            .filter_map(|e| {
                let protocol = if e.protocol.is_empty() { "tcp" } else { e.protocol.as_str() };
                holder(e.host_port, protocol, e.host_ip.as_deref(), &|c| c.compose_project.as_deref() == Some(app.name.as_str())).map(|h| (e.host_port, e.workload.as_str(), h.by))
            })
            .collect();
        let Some((port, workload, by)) = clashes.first().copied() else { continue };
        flagged_apps.insert(app.name.as_str());
        let title = if clashes.len() == 1 {
            format!("{} can't publish port {port}: {} is using it", app.name, by.name)
        } else {
            format!("{} wants {} other containers are using", app.name, plural(clashes.len(), "port", "ports"))
        };
        let mut i = insight(
            InsightKind::PortConflict,
            &app.name,
            Severity::Warning,
            Subject { kind: SubjectKind::App, id: app.name.clone(), name: app.name.clone() },
            title,
            format!("{workload} in {} publishes host port {port}, but {} already holds it, so {workload} can't start while it runs.", app.name, by.name),
            &format!("Stop {}, or change the host port {workload} publishes in the compose file (for example {}:{port} becomes {}:{port}).", by.name, port, port.saturating_add(1)),
        );
        for (port, workload, by) in &clashes {
            i.evidence.push(format!("Port {port}: wanted by {workload}, held by {} ({})", by.name, by.image));
        }
        i.action = open(format!("/containers/{}", encode(&by.id)), &format!("Open {}", by.name));
        out.push(i);
    }

    // Engines that list a stopped container's ports (Podman does; Docker doesn't) show this one too.
    for c in o.containers.iter().filter(|c| matches!(c.state.as_str(), "exited" | "created")) {
        if c.compose_project.as_deref().is_some_and(|p| flagged_apps.contains(p)) {
            continue;
        }
        let Some((port, by)) = c.ports.iter().find_map(|p| {
            let port = p.host_port?;
            holder(port, if p.protocol.is_empty() { "tcp" } else { &p.protocol }, p.host_ip.as_deref(), &|h| same_id(&h.id, &c.id)).map(|h| (port, h.by))
        }) else {
            continue;
        };
        let mut i = insight(
            InsightKind::PortConflict,
            &c.name,
            Severity::Info,
            container_subject(c),
            format!("{} can't start while {} holds port {port}", c.name, by.name),
            format!("Both publish host port {port}. Only one of them can run at a time."),
            &format!("Stop {} first, or recreate {} with a different host port.", by.name, c.name),
        );
        i.evidence.push(format!("Port {port}: published by {} (stopped) and {} (running)", c.name, by.name));
        i.action = open(format!("/containers/{}", encode(&by.id)), &format!("Open {}", by.name));
        out.push(i);
    }
}

// ───────────── All of them ─────────────

/// A Kubernetes app's page, on a tab.
fn kube_href(id: &str, tab: &str) -> String {
    let path = id.split('/').map(encode).collect::<Vec<_>>().join("/");
    format!("/apps/{path}?tab={tab}")
}

/// Containers on a Kubernetes cluster that keep crashing, run out of memory, can't pull their
/// image or can't be scheduled, from the reasons the Apps page already read and the Warning
/// events the cluster reported.
fn kubernetes(o: &Observed, out: &mut Vec<Insight>) {
    let Some(apps) = &o.apps else { return };
    for app in apps {
        let Some(k) = &app.kube else { continue };
        let mut seen = HashSet::new();
        for c in &k.containers {
            let Some(reason) = c.reason.as_deref() else { continue };
            let (kind, severity) = match reason {
                "CrashLoopBackOff" => (InsightKind::RestartLoop, Severity::Problem),
                "OOMKilled" => (InsightKind::OomKilled, Severity::Problem),
                "ImagePullBackOff" | "ErrImagePull" | "ErrImageNeverPull" | "InvalidImageName" => (InsightKind::ImagePull, Severity::Problem),
                "Unschedulable" => (InsightKind::Unschedulable, Severity::Problem),
                _ => continue,
            };
            if !seen.insert((kind, c.workload.clone())) {
                continue;
            }
            let who = if c.name == c.workload { c.workload.clone() } else { format!("{} in {}", c.name, c.workload) };
            let restarts = c.restarts.filter(|r| *r > 0).map(|r| format!(" It has restarted {}.", plural(r as usize, "time", "times"))).unwrap_or_default();
            let (title, detail, recommendation, reasons): (String, String, &str, &[&str]) = match kind {
                InsightKind::RestartLoop => (
                    format!("{who} keeps crashing"),
                    format!(
                        "Kubernetes reports CrashLoopBackOff: the container exits{} and the kubelet waits longer before each restart.{restarts}",
                        c.exit_code.map(|e| format!(" with code {e} ({})", exit_meaning(e))).unwrap_or_default()
                    ),
                    "Read its logs from before the last restart (kubectl logs --previous) to see why it exits, then fix the command, configuration or what it depends on.",
                    &["BackOff", "Failed"],
                ),
                InsightKind::OomKilled => (
                    format!("{who} ran out of memory"),
                    format!("Kubernetes killed it at its memory limit (OOMKilled).{restarts}"),
                    "Raise resources.limits.memory, or find what in the app uses more memory than expected.",
                    &["OOMKilling", "BackOff"],
                ),
                InsightKind::ImagePull => (
                    format!("{who} can't pull its image"),
                    format!("Kubernetes reports {reason}, so the container never starts."),
                    "Check the image name and tag, sign the cluster in to a private registry with an imagePullSecret, or load a local image into the cluster.",
                    &["Failed", "BackOff", "ErrImageNeverPull", "InspectFailed"],
                ),
                _ => (
                    format!("{who} can't be scheduled"),
                    "No node can take its pod, so it stays Pending.".to_string(),
                    "Read the scheduler's reason: lower the pod's resource requests, remove a nodeSelector or affinity no node meets, add a toleration, or add capacity.",
                    &["FailedScheduling"],
                ),
            };
            let mut i = insight(kind, &format!("{}:{}", k.id, c.workload), severity, Subject { kind: SubjectKind::App, id: k.id.clone(), name: app.name.clone() }, title, detail, recommendation);
            i.evidence.push(format!("{} reported {reason} for {who} on context {}", k.id, k.context));
            let prefix = format!("{}-", c.workload);
            for e in k.events.iter().filter(|e| reasons.contains(&e.reason.as_str()) && (e.object_name == c.workload || e.object_name.starts_with(&prefix))).take(3) {
                let times = if e.count > 1 { format!(" ({}x)", e.count) } else { String::new() };
                i.evidence.push(clip(&format!("{} {} {}{times}: {}", e.object_kind, e.object_name, e.reason, e.message), 400));
            }
            i.action = open(kube_href(&k.id, "events"), "View Events");
            out.push(i);
        }
    }
}

// ───────────── Log alert rules ─────────────

/// A rule that fired in the last hour, with the lines it matched and what changed around then.
fn log_alerts(g: &Gathered, now: u64, out: &mut Vec<Insight>) {
    use crate::{
        logalerts::{FiringKind, webhook},
        logquery::saved::Scope,
    };
    for f in &g.log_alerts {
        let ago = minutes(now.saturating_sub(f.at.max(0) as u64));
        let q = encode(&f.query);
        let (subject, href) = match (&f.scope, f.scope.kube_app()) {
            (Scope::App { name }, Some((_, app))) => {
                (Subject { kind: SubjectKind::App, id: name.clone(), name: app.to_string() }, format!("{}&q={q}", kube_href(name, "logs")))
            }
            (Scope::App { name }, None) => {
                (Subject { kind: SubjectKind::App, id: name.clone(), name: name.clone() }, format!("/apps/{}?tab=logs&q={q}", encode(name)))
            }
            (Scope::Container { name }, _) => {
                let id = f.container_id.clone().unwrap_or_else(|| name.clone());
                let href = format!("/containers/{}?tab=logs&q={q}", encode(&id));
                (Subject { kind: SubjectKind::Container, id, name: name.clone() }, href)
            }
            (Scope::Pod { name }, _) => {
                (Subject { kind: SubjectKind::Pod, id: name.clone(), name: name.clone() }, format!("/pods/{}?tab=logs&q={q}", encode(name)))
            }
            (Scope::DevContainer { name, folder, config, .. }, _) => {
                let key = crate::devcontainers::key(folder, config.as_deref());
                let href = format!("/apps/devcontainer/{key}?tab=logs&q={q}");
                (Subject { kind: SubjectKind::App, id: format!("devcontainer/{key}"), name: name.clone() }, href)
            }
        };
        let on = webhook::place(f);
        let window = plural(f.minutes as usize, "minute", "minutes");
        let detail = match f.kind {
            FiringKind::AtLeast => format!("{} matched {} within {window}, {ago} ago.", plural(f.matches as usize, "line", "lines"), f.query),
            FiringKind::None => format!("No line matched {} for {window}, {ago} ago.", f.query),
        };
        let recommendation = "Read the lines it matched in the logs. If the rule fires more often than it should, raise its count or its window.";
        let mut i = insight(InsightKind::LogAlert, &format!("{}:{on}", f.rule), Severity::Warning, subject, format!("{} fired on {on}", f.rule_name), detail, recommendation);
        i.evidence.extend(f.lines.iter().rev().take(3).map(|l| format!("Matched: {}", clip(l, 300))));
        if !f.changes.is_empty() {
            i.evidence.push("Changes around then:".into());
            i.evidence.extend(f.changes.iter().cloned());
        }
        i.action = open(href, "View Logs");
        out.push(i);
    }
}

const ORDER: [InsightKind; 29] = [
    InsightKind::RestartLoop,
    InsightKind::OomKilled,
    InsightKind::ImagePull,
    InsightKind::PullNetwork,
    InsightKind::DockerPipeTaken,
    InsightKind::Unschedulable,
    InsightKind::LowDisk,
    InsightKind::DataDiskFull,
    InsightKind::WslDiskBloat,
    InsightKind::WslMemoryHeld,
    InsightKind::EngineIdleCpu,
    InsightKind::Unhealthy,
    InsightKind::Crashed,
    InsightKind::LogAlert,
    InsightKind::MemoryNearLimit,
    InsightKind::CpuPegged,
    InsightKind::MemoryGrowing,
    InsightKind::AppChecks,
    InsightKind::PortConflict,
    InsightKind::FixableVulnerabilities,
    InsightKind::UpdateFixesCritical,
    InsightKind::UnsignedUpdate,
    InsightKind::BuildCache,
    InsightKind::DanglingImages,
    InsightKind::UnusedImages,
    InsightKind::UnusedVolumes,
    InsightKind::StoppedContainers,
    InsightKind::ImageUpdates,
    InsightKind::UnpinnedImage,
];

/// Everything worth saying now, most serious first.
pub fn detect(engine: EngineKind, o: &Observed, g: &Gathered, now: u64) -> Vec<Insight> {
    let mut out = Vec::new();
    low_disk(g, &mut out);
    data_disk_full(g, &mut out);
    wsl_disk_bloat(g, &mut out);
    wsl_memory_held(o, g, &mut out);
    engine_idle_cpu(g, &mut out);
    pull_network(engine, g, &mut out);
    docker_pipes(g, &mut out);
    containers(o, g, now, &mut out);
    log_alerts(g, now, &mut out);
    usage(o, g, &mut out);
    app_checks(o, &mut out);
    kubernetes(o, &mut out);
    port_conflicts(o, &mut out);
    vulnerabilities(o, g, now, &mut out);
    updates(o, g, &mut out);
    reclaimable(engine, o, &mut out);
    unpinned(o, &mut out);
    let rank = |k: InsightKind| ORDER.iter().position(|x| *x == k).unwrap_or(ORDER.len());
    out.sort_by(|a, b| b.severity.cmp(&a.severity).then(rank(a.kind).cmp(&rank(b.kind))).then(a.subject.name.cmp(&b.subject.name)));
    let mut seen = HashSet::new();
    out.retain(|i| seen.insert(i.id.clone()));
    out
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
