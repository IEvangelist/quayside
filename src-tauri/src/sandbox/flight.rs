//! A sandbox's flight record: what ran in it and what it did. Commands (from Quayside's window, the
//! command line and agents), agents' calls to the sandbox tools, every request through its egress
//! gateway, files changed in its writable folders, and its CPU and memory now and then. It's kept
//! as JSON lines in `<data>/sandboxes/<id>/flight.jsonl`, bounded in size, and deleted with the
//! sandbox. Commands and their output are masked before they're written: keys the sandbox was given,
//! and anything that looks like a secret (`mcp::redact`).

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{locks::LockExt, mcp::redact};

/// Where every sandbox's own files live, under the data folder.
pub const DIR: &str = "sandboxes";
const FILE: &str = "flight.jsonl";
/// The sizes Settings > Sandboxes may set a record to, in MB.
pub const LIMIT_MB: (u64, u64) = (1, 1_024);
/// The most a record keeps, as Settings > Sandboxes sets it. Past it, the oldest events go until
/// half is left. Zero until the window says, and then nothing is trimmed short of the largest size,
/// so a record kept at 256 MB doesn't lose half of itself to a batch written as Quayside starts.
static MAX_BYTES: AtomicU64 = AtomicU64::new(0);

/// Sets how large a record may grow, in MB, and trims every record already past it.
pub fn set_limit(data: &Path, mb: u64) {
    let bytes = mb.clamp(LIMIT_MB.0, LIMIT_MB.1) << 20;
    MAX_BYTES.store(bytes, Ordering::Relaxed);
    let _held = WRITE.lock_safe();
    let Ok(folders) = std::fs::read_dir(data.join(DIR)) else { return };
    for folder in folders.flatten() {
        let file = folder.path().join(FILE);
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > bytes) {
            let _ = compact(&file, bytes);
        }
    }
}

fn limit() -> u64 {
    match MAX_BYTES.load(Ordering::Relaxed) {
        0 => LIMIT_MB.1 << 20,
        bytes => bytes,
    }
}
/// The end of a command's output kept with it.
const OUTPUT_TAIL: usize = 2_000;
/// Paths named in one batch of file changes.
pub const MAX_PATHS: usize = 20;
/// Hosts listed in a summary.
const MAX_HOSTS: usize = 12;
/// Lines in a Markdown export's timeline.
const MAX_TIMELINE: usize = 2_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    /// A command run in the sandbox.
    Command {
        at_ms: u64,
        /// Who ran it: you, an agent by its name, the command line, or Quayside's install step.
        by: String,
        command: String,
        exit_code: Option<i32>,
        duration_ms: u64,
        /// The end of its output, masked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
    },
    /// An agent's call to one of the sandbox tools.
    Tool {
        at_ms: u64,
        by: String,
        tool: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        consent: Option<String>,
    },
    /// A request through the egress gateway, from its access log.
    Egress { at_ms: u64, host: String, port: Option<u16>, method: String, allowed: bool, status: u16, bytes: u64, duration_ms: u64 },
    /// Files that changed in a writable folder, in one batch.
    Files { at_ms: u64, folder: String, created: u32, changed: u32, removed: u32, paths: Vec<String> },
    /// What the sandbox used.
    Sample {
        at_ms: u64,
        cpu_pct: f64,
        memory_bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory_limit_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pids: Option<u32>,
        net_in_bytes: u64,
        net_out_bytes: u64,
    },
    /// Something that happened to the sandbox: started, stopped, a port opened, a host allowed.
    Note { at_ms: u64, by: String, text: String },
}

impl Event {
    pub fn at_ms(&self) -> u64 {
        match self {
            Event::Command { at_ms, .. }
            | Event::Tool { at_ms, .. }
            | Event::Egress { at_ms, .. }
            | Event::Files { at_ms, .. }
            | Event::Sample { at_ms, .. }
            | Event::Note { at_ms, .. } => *at_ms,
        }
    }

    pub fn note(by: &str, text: impl Into<String>) -> Event {
        Event::Note { at_ms: super::now_ms(), by: by.into(), text: text.into() }
    }
}

/// Hides secrets in what's recorded: the values of the keys a sandbox was given, then anything
/// that looks like a secret.
#[derive(Default, Clone)]
pub struct Masker {
    values: Vec<String>,
}

impl Masker {
    pub fn new(values: impl IntoIterator<Item = String>) -> Masker {
        // Short values would mask ordinary words; real keys are long.
        let mut values: Vec<String> = values.into_iter().filter(|v| v.len() >= 8).collect();
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Masker { values }
    }

    pub fn text(&self, text: &str) -> String {
        let mut out = text.to_string();
        for value in &self.values {
            if out.contains(value.as_str()) {
                out = out.replace(value.as_str(), redact::MASK);
            }
        }
        out.lines().map(redact::line).collect::<Vec<_>>().join("\n")
    }

    /// Masks the values it was given and nothing else, for text that has to stay as it is otherwise,
    /// such as what an MCP server's tool returns.
    pub fn values_only(&self, text: &str) -> String {
        let mut out = text.to_string();
        for value in &self.values {
            if out.contains(value.as_str()) {
                out = out.replace(value.as_str(), redact::MASK);
            }
        }
        out
    }
}

/// A command's output as it's kept: its end, masked.
pub fn output_tail(masker: &Masker, stdout: &str, stderr: &str) -> Option<String> {
    let joined = match (stdout.trim_end(), stderr.trim_end()) {
        ("", "") => return None,
        (out, "") => out.to_string(),
        ("", err) => err.to_string(),
        (out, err) => format!("{out}\n{err}"),
    };
    let tail = if joined.len() > OUTPUT_TAIL {
        let mut start = joined.len() - OUTPUT_TAIL;
        while !joined.is_char_boundary(start) {
            start += 1;
        }
        format!("…{}", &joined[start..])
    } else {
        joined
    };
    Some(masker.text(&tail))
}

/// Held for each write, so batches from the recorder and commands from agents don't interleave.
static WRITE: Mutex<()> = Mutex::new(());

pub fn folder(data: &Path, id: &str) -> PathBuf {
    data.join(DIR).join(id)
}

fn path(data: &Path, id: &str) -> PathBuf {
    folder(data, id).join(FILE)
}

/// Adds events to a sandbox's record, keeping it within the size Settings sets.
pub fn append(data: &Path, id: &str, events: &[Event]) -> std::io::Result<()> {
    append_within(data, id, events, limit())
}

fn append_within(data: &Path, id: &str, events: &[Event], max_bytes: u64) -> std::io::Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let mut lines = String::new();
    for event in events {
        lines.push_str(&serde_json::to_string(event).map_err(std::io::Error::other)?);
        lines.push('\n');
    }
    let _held = WRITE.lock_safe();
    let file = path(data, id);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&file)?;
    out.write_all(lines.as_bytes())?;
    drop(out);
    if std::fs::metadata(&file).map(|m| m.len()).unwrap_or_default() > max_bytes {
        compact(&file, max_bytes)?;
    }
    Ok(())
}

/// Keeps the newest events of a record that grew past its limit, up to half of it.
fn compact(file: &Path, max_bytes: u64) -> std::io::Result<()> {
    let text = std::fs::read_to_string(file)?;
    let budget = (max_bytes / 2) as usize;
    let mut start = text.len();
    while start > 0 {
        let line = text.as_bytes()[..start - 1].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        if text.len() - line > budget {
            break;
        }
        start = line;
    }
    crate::persist::write_atomic(file, &text.as_bytes()[start..])
}

/// Every event recorded, oldest first. Lines that don't read are skipped.
pub fn read(data: &Path, id: &str) -> Vec<Event> {
    let Ok(text) = std::fs::read_to_string(path(data, id)) else { return Vec::new() };
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// Deletes a sandbox's record, with the folder that holds it.
pub fn remove(data: &Path, id: &str) {
    let _held = WRITE.lock_safe();
    let _ = std::fs::remove_dir_all(folder(data, id));
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostSummary {
    pub host: String,
    pub requests: u32,
    pub denied: u32,
    pub bytes: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub commands: u32,
    pub failed_commands: u32,
    pub tool_calls: u32,
    pub requests: u32,
    pub denied: u32,
    pub bytes: u64,
    /// The busiest hosts first.
    pub hosts: Vec<HostSummary>,
    pub files_changed: u32,
    pub peak_cpu_pct: Option<f64>,
    pub peak_memory_bytes: Option<u64>,
    pub first_ms: Option<u64>,
    pub last_ms: Option<u64>,
}

pub fn summarize(events: &[Event]) -> Summary {
    let mut s = Summary { first_ms: events.first().map(Event::at_ms), last_ms: events.last().map(Event::at_ms), ..Default::default() };
    let mut hosts: Vec<HostSummary> = Vec::new();
    for event in events {
        match event {
            Event::Command { exit_code, .. } => {
                s.commands += 1;
                if *exit_code != Some(0) {
                    s.failed_commands += 1;
                }
            }
            Event::Tool { .. } => s.tool_calls += 1,
            Event::Egress { host, allowed, bytes, .. } => {
                s.requests += 1;
                s.bytes += bytes;
                let entry = match hosts.iter_mut().find(|h| h.host == *host) {
                    Some(entry) => entry,
                    None => {
                        hosts.push(HostSummary { host: host.clone(), ..Default::default() });
                        hosts.last_mut().expect("just pushed")
                    }
                };
                entry.requests += 1;
                entry.bytes += bytes;
                if !allowed {
                    s.denied += 1;
                    entry.denied += 1;
                }
            }
            Event::Files { created, changed, removed, .. } => s.files_changed += created + changed + removed,
            Event::Sample { cpu_pct, memory_bytes, .. } => {
                s.peak_cpu_pct = Some(s.peak_cpu_pct.map_or(*cpu_pct, |p| p.max(*cpu_pct)));
                s.peak_memory_bytes = Some(s.peak_memory_bytes.map_or(*memory_bytes, |p| p.max(*memory_bytes)));
            }
            Event::Note { .. } => {}
        }
    }
    hosts.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.host.cmp(&b.host)));
    hosts.truncate(MAX_HOSTS);
    s.hosts = hosts;
    s
}

/// A time as the exports show it, in UTC.
pub fn stamp(ms: u64) -> String {
    let format = time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC");
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok().and_then(|t| t.format(&format).ok()).unwrap_or_else(|| ms.to_string())
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

fn seconds(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{:.1} s", ms as f64 / 1000.0) }
}

/// Text for a Markdown table cell or code span: no pipes, no backticks, one line.
fn cell(text: &str) -> String {
    text.replace('|', "&#124;").replace('`', "'").replace(['\r', '\n'], " ")
}

/// What the export says about the sandbox itself.
pub struct About<'a> {
    pub name: &'a str,
    pub id: &'a str,
    pub engine: &'a str,
    pub image: &'a str,
    pub kernel: &'a str,
}

pub fn export_json(about: &About, events: &[Event], now_ms: u64) -> Value {
    json!({
        "sandbox": { "name": about.name, "id": about.id, "engine": about.engine, "image": about.image, "kernel": about.kernel },
        "exportedMs": now_ms,
        "summary": summarize(events),
        "events": events,
    })
}

/// One line of the timeline, or nothing for events only the summary covers.
fn timeline_line(event: &Event) -> Option<String> {
    let when = stamp(event.at_ms());
    let time = when.split(' ').nth(1).unwrap_or_default().to_string();
    Some(match event {
        Event::Command { by, command, exit_code, duration_ms, .. } => {
            let code = exit_code.map_or_else(|| "no exit code".to_string(), |c| format!("exit {c}"));
            format!("- {time} `{}` by {}, {code}, {}", cell(command), cell(by), seconds(*duration_ms))
        }
        Event::Tool { by, tool, ok, consent, .. } => {
            let how = consent.as_deref().map(|c| format!(" ({})", cell(c))).unwrap_or_default();
            format!("- {time} {} called {tool}{how}{}", cell(by), if *ok { "" } else { ", which failed" })
        }
        Event::Egress { host, port, method, allowed, bytes, .. } => {
            let target = port.map_or_else(|| host.clone(), |p| format!("{host}:{p}"));
            if *allowed {
                format!("- {time} {method} {} allowed, {}", cell(&target), size(*bytes))
            } else {
                format!("- {time} {method} {} denied", cell(&target))
            }
        }
        Event::Files { folder, created, changed, removed, paths, .. } => {
            let total = created + changed + removed;
            let listed = paths.iter().take(5).map(|p| format!("`{}`", cell(p))).collect::<Vec<_>>().join(", ");
            let more = if total as usize > paths.len().min(5) { format!(" and {} more", total as usize - paths.len().min(5)) } else { String::new() };
            format!("- {time} {total} file changes in {}: {listed}{more}", cell(folder))
        }
        Event::Sample { .. } => return None,
        Event::Note { by, text, .. } => format!("- {time} {} ({})", cell(text), cell(by)),
    })
}

/// Who did an event and what it was, in a few words, for the command line. Samples have neither.
pub fn describe(event: &Event) -> Option<(String, String)> {
    Some(match event {
        Event::Command { by, command, exit_code, duration_ms, .. } => {
            let code = exit_code.map_or_else(|| "didn't finish".to_string(), |c| format!("exit {c}"));
            (by.clone(), format!("ran {command} ({code}, {})", seconds(*duration_ms)))
        }
        Event::Tool { by, tool, ok, .. } => (by.clone(), format!("called {tool}{}", if *ok { "" } else { ", which failed" })),
        Event::Egress { host, port, method, allowed, bytes, .. } => {
            let target = port.map_or_else(|| host.clone(), |p| format!("{host}:{p}"));
            ("gateway".into(), if *allowed { format!("{method} {target} allowed, {}", size(*bytes)) } else { format!("{method} {target} refused") })
        }
        Event::Files { folder, created, changed, removed, .. } => {
            ("files".into(), format!("{} changed in {folder} ({created} new, {changed} changed, {removed} removed)", created + changed + removed))
        }
        Event::Sample { .. } => return None,
        Event::Note { by, text, .. } => (by.clone(), text.clone()),
    })
}

pub fn export_markdown(about: &About, events: &[Event]) -> String {
    let s = summarize(events);
    let mut out = format!("# Flight record: {}\n\n", cell(about.name));
    out.push_str(&format!("Sandbox `{}` on {}, image `{}`, {}.\n", cell(about.id), about.engine, cell(about.image), about.kernel));
    match (s.first_ms, s.last_ms) {
        (Some(first), Some(last)) => out.push_str(&format!("Recorded from {} to {}.\n\n", stamp(first), stamp(last))),
        _ => out.push_str("Nothing has been recorded yet.\n\n"),
    }
    out.push_str("## Summary\n\n| What | Count |\n|---|---|\n");
    out.push_str(&format!("| Commands | {} ({} failed) |\n", s.commands, s.failed_commands));
    out.push_str(&format!("| Agent tool calls | {} |\n", s.tool_calls));
    out.push_str(&format!("| Requests through the gateway | {} ({} denied), {} |\n", s.requests, s.denied, size(s.bytes)));
    out.push_str(&format!("| Files changed | {} |\n", s.files_changed));
    if let Some(cpu) = s.peak_cpu_pct {
        out.push_str(&format!("| Peak CPU | {cpu:.0}% |\n"));
    }
    if let Some(memory) = s.peak_memory_bytes {
        out.push_str(&format!("| Peak memory | {} |\n", size(memory)));
    }
    if !s.hosts.is_empty() {
        out.push_str("\n## Hosts\n\n| Host | Requests | Denied | Data |\n|---|---|---|---|\n");
        for h in &s.hosts {
            out.push_str(&format!("| {} | {} | {} | {} |\n", cell(&h.host), h.requests, h.denied, size(h.bytes)));
        }
    }
    let lines: Vec<String> = events.iter().filter_map(timeline_line).collect();
    if !lines.is_empty() {
        out.push_str("\n## Timeline\n\nTimes are in UTC.\n\n");
        let skipped = lines.len().saturating_sub(MAX_TIMELINE);
        if skipped > 0 {
            out.push_str(&format!("The first {skipped} events are left out; the JSON export has them all.\n\n"));
        }
        let mut day = String::new();
        for (event, line) in events.iter().filter(|e| !matches!(e, Event::Sample { .. })).zip(&lines).skip(skipped) {
            let date = stamp(event.at_ms()).split(' ').next().unwrap_or_default().to_string();
            if date != day {
                out.push_str(&format!("{}### {date}\n\n", if day.is_empty() { "" } else { "\n" }));
                day = date;
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-flight-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn egress(at_ms: u64, host: &str, allowed: bool, bytes: u64) -> Event {
        Event::Egress {
            at_ms,
            host: host.into(),
            port: Some(443),
            method: "CONNECT".into(),
            allowed,
            status: if allowed { 200 } else { 403 },
            bytes,
            duration_ms: 12,
        }
    }

    #[test]
    fn a_record_appends_reads_back_and_stays_bounded() {
        let data = dir("bounded");
        append(&data, "1a2b3c4d", &[Event::note("You", "Started")]).unwrap();
        append(&data, "1a2b3c4d", &[egress(2, "github.com", true, 10)]).unwrap();
        let events = read(&data, "1a2b3c4d");
        assert_eq!(events.len(), 2);
        assert_eq!(events[1], egress(2, "github.com", true, 10));
        assert!(read(&data, "other").is_empty());

        let big: Vec<Event> = (0..40_000).map(|i| egress(i, "registry.npmjs.org", true, i)).collect();
        append_within(&data, "1a2b3c4d", &big, 4 << 20).unwrap();
        let len = std::fs::metadata(path(&data, "1a2b3c4d")).unwrap().len();
        assert!(len <= 2 << 20, "{len} bytes: trimmed to half its limit");
        let kept = read(&data, "1a2b3c4d");
        assert_eq!(kept.last(), big.last(), "the newest events stay");
        assert!(kept.len() < 40_002);
        assert!(kept.len() > 10_000, "only what's past the limit goes");

        std::fs::write(path(&data, "1a2b3c4d"), "{\"kind\":\"note\",\"atMs\":1,\"by\":\"You\",\"text\":\"x\"}\nnot json\n").unwrap();
        assert_eq!(read(&data, "1a2b3c4d").len(), 1, "a damaged line is skipped");
        remove(&data, "1a2b3c4d");
        assert!(!folder(&data, "1a2b3c4d").exists());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_smaller_limit_trims_records_already_past_it_and_none_is_trimmed_before_one_is_set() {
        assert_eq!(limit(), LIMIT_MB.1 << 20, "until the window says, only the largest size trims");
        let data = dir("limit");
        let big: Vec<Event> = (0..20_000).map(|i| egress(i, "registry.npmjs.org", true, i)).collect();
        append_within(&data, "big", &big, u64::MAX).unwrap();
        append_within(&data, "small", &big[..10], u64::MAX).unwrap();
        let small = std::fs::read(path(&data, "small")).unwrap();
        assert!(std::fs::metadata(path(&data, "big")).unwrap().len() > 1 << 20);

        set_limit(&data, 1);
        assert_eq!(limit(), 1 << 20);
        assert!(std::fs::metadata(path(&data, "big")).unwrap().len() <= 512 << 10);
        assert_eq!(read(&data, "big").last(), big.last(), "the newest events stay");
        assert_eq!(std::fs::read(path(&data, "small")).unwrap(), small, "a record within the limit is left as it is");
        set_limit(&data, 0);
        assert_eq!(limit(), 1 << 20, "a size under 1 MB is 1 MB");
        let _ = std::fs::remove_dir_all(&data);
    }

    /// The record as 0.12.0 writes it, every kind of event, with and without its optional fields.
    #[test]
    fn a_record_from_0_12_0_reads() {
        let data = dir("fixture");
        std::fs::create_dir_all(folder(&data, "c1a0de5b")).unwrap();
        std::fs::write(path(&data, "c1a0de5b"), include_str!("../../tests/fixtures/v0.12.0/flight.jsonl")).unwrap();
        let events = read(&data, "c1a0de5b");
        assert_eq!(events.len(), 11, "every line reads");
        assert!(matches!(&events[2], Event::Command { exit_code: Some(1), output: Some(o), .. } if o.contains("2 failed")));
        assert!(matches!(&events[3], Event::Command { exit_code: None, output: None, .. }), "a command that didn't finish");
        assert!(matches!(&events[5], Event::Tool { ok: false, consent: None, .. }));
        assert!(matches!(&events[7], Event::Egress { allowed: false, port: None, .. }));
        assert!(matches!(&events[8], Event::Files { created: 1, changed: 2, paths, .. } if paths.len() == 3));
        assert!(matches!(&events[10], Event::Sample { memory_limit_bytes: None, pids: None, .. }));
        let summary = summarize(&events);
        assert_eq!((summary.commands, summary.failed_commands, summary.requests, summary.denied), (3, 2, 2, 1));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn keys_and_secrets_are_masked_before_they_are_kept() {
        let masker = Masker::new(["sk-ant-api03-abcdefghijklmnop".to_string(), "short".to_string()]);
        let tail = output_tail(&masker, "key is sk-ant-api03-abcdefghijklmnop\nshort stays", "export DB_PASSWORD=hunter22").unwrap();
        assert!(!tail.contains("sk-ant-api03") && tail.contains(redact::MASK), "{tail}");
        assert!(tail.contains("short stays"), "short values aren't keys");
        assert!(!tail.contains("hunter22"), "{tail}");
        let long = "x".repeat(5_000);
        assert!(output_tail(&masker, &long, "").unwrap().chars().count() <= OUTPUT_TAIL + 1);
        assert_eq!(output_tail(&masker, " \n", ""), None);
    }

    #[test]
    fn the_summary_counts_what_happened() {
        let events = vec![
            Event::Command { at_ms: 1, by: "Copilot CLI".into(), command: "npm test".into(), exit_code: Some(1), duration_ms: 900, output: None },
            Event::Command { at_ms: 2, by: "You".into(), command: "ls".into(), exit_code: Some(0), duration_ms: 5, output: None },
            Event::Tool { at_ms: 3, by: "Copilot CLI".into(), tool: "exec_in_sandbox".into(), ok: true, consent: None },
            egress(4, "pypi.org", false, 0),
            egress(5, "registry.npmjs.org", true, 2048),
            egress(6, "registry.npmjs.org", true, 1024),
            Event::Files { at_ms: 7, folder: "/workspace".into(), created: 2, changed: 3, removed: 1, paths: vec!["src/a.ts".into()] },
            Event::Sample { at_ms: 8, cpu_pct: 40.0, memory_bytes: 100, memory_limit_bytes: None, pids: Some(3), net_in_bytes: 0, net_out_bytes: 0 },
            Event::Sample { at_ms: 9, cpu_pct: 12.5, memory_bytes: 300, memory_limit_bytes: None, pids: Some(3), net_in_bytes: 0, net_out_bytes: 0 },
        ];
        let s = summarize(&events);
        assert_eq!((s.commands, s.failed_commands, s.tool_calls), (2, 1, 1));
        assert_eq!((s.requests, s.denied, s.bytes, s.files_changed), (3, 1, 3072, 6));
        assert_eq!(s.hosts[0], HostSummary { host: "registry.npmjs.org".into(), requests: 2, denied: 0, bytes: 3072 });
        assert_eq!((s.peak_cpu_pct, s.peak_memory_bytes, s.first_ms, s.last_ms), (Some(40.0), Some(300), Some(1), Some(9)));
        assert_eq!(summarize(&[]), Summary::default());
    }

    #[test]
    fn exports_read_as_json_and_markdown() {
        let about = About { name: "claude | shop", id: "1a2b3c4d", engine: "Docker Engine", image: "node:22-bookworm", kernel: "gVisor (runsc)" };
        let day = 1_798_491_581_784;
        let events = vec![
            Event::note("You", "Started"),
            Event::Command { at_ms: day, by: "Claude Code".into(), command: "echo `whoami` | wc".into(), exit_code: Some(0), duration_ms: 1500, output: None },
            egress(day + 1, "pypi.org", false, 0),
            Event::Sample { at_ms: day + 2, cpu_pct: 3.0, memory_bytes: 1 << 30, memory_limit_bytes: None, pids: None, net_in_bytes: 0, net_out_bytes: 0 },
        ];
        let json = export_json(&about, &events, 5);
        assert_eq!(json["events"].as_array().unwrap().len(), 4);
        assert_eq!(json["summary"]["denied"], 1);
        assert_eq!(json["sandbox"]["kernel"], "gVisor (runsc)");
        let md = export_markdown(&about, &events);
        assert!(md.starts_with("# Flight record: claude &#124; shop\n"), "{md}");
        assert!(md.contains("| Requests through the gateway | 1 (1 denied), 0 B |"), "{md}");
        assert!(md.contains("| pypi.org | 1 | 1 | 0 B |"));
        assert!(md.contains("`echo 'whoami' &#124; wc` by Claude Code, exit 0, 1.5 s"), "a command can't break out of its code span: {md}");
        assert!(md.contains("CONNECT pypi.org:443 denied"));
        assert!(md.contains("| Peak memory | 1.0 GB |"));
        assert!(!md.contains("cpu"), "samples go in the summary, not the timeline");
        assert!(stamp(day).ends_with(" UTC") && stamp(day).starts_with("2026-"), "{}", stamp(day));
        assert!(export_markdown(&about, &[]).contains("Nothing has been recorded yet."));
    }
}
