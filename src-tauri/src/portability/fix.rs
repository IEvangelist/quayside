//! Fixes Quayside makes to a compose file for the portability checks. Like Add Watch Rules
//! (`watch::propose`), a fix is a text edit, not a YAML round trip, so comments, quoting and layout
//! stay as they are. The edited file is parsed again and only offered when it reads back as the same
//! app with just the fixed settings changed. The window shows the diff first, the file is written
//! only if it hasn't changed since, and an undo puts it back while it still holds what Quayside
//! wrote. Both land on the change timeline when it's on.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::Serialize;

use super::subject;
use crate::{
    ai::fix::{DiffLine, diff, fingerprint},
    engine::{
        compose::{self, Project},
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
    timeline::{self, Actor},
};

/// A fix, from the id a finding gives it.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// `remove:<service>:<setting>`: takes the setting out of the service.
    Remove { service: String, field: String },
    /// `relative:<service>:<n>`: writes the service's nth Windows bind path relative to the file.
    Relative { service: String, index: usize },
    /// `loopback:<service>`: publishes the service's ports on 127.0.0.1.
    Loopback { service: String },
}

/// Settings a removal may take out: the ones that stop a service on some engine.
const REMOVABLE: [&str; 7] = ["privileged", "init", "read_only", "security_opt", "sysctls", "devices", "platform"];

impl Fix {
    pub fn parse(id: &str) -> Result<Fix, String> {
        let bad = || format!("“{}” isn't a fix Quayside knows.", id.chars().filter(|c| !c.is_control()).take(80).collect::<String>());
        let parts: Vec<&str> = id.split(':').collect();
        let name_ok = |s: &str| !s.is_empty() && s.len() <= 120 && !s.chars().any(char::is_control);
        match parts.as_slice() {
            ["remove", service, field] if name_ok(service) && REMOVABLE.contains(field) => {
                Ok(Fix::Remove { service: service.to_string(), field: field.to_string() })
            }
            ["relative", service, n] if name_ok(service) => n.parse().map(|index| Fix::Relative { service: service.to_string(), index }).map_err(|_| bad()),
            ["loopback", service] if name_ok(service) => Ok(Fix::Loopback { service: service.to_string() }),
            _ => Err(bad()),
        }
    }

    fn service(&self) -> &str {
        match self {
            Fix::Remove { service, .. } | Fix::Relative { service, .. } | Fix::Loopback { service } => service,
        }
    }

    /// What it does, as the preview lists it.
    fn title(&self) -> String {
        match self {
            Fix::Remove { service, field } => format!("Remove {} from {service}", shown(field)),
            Fix::Relative { service, .. } => format!("Write {service}'s Windows path relative to the compose file"),
            Fix::Loopback { service } => format!("Publish {service}'s ports on 127.0.0.1"),
        }
    }

    /// What it did, as the timeline and the toast say it.
    fn done(&self) -> String {
        match self {
            Fix::Remove { service, field } => format!("Removed {} from {service}", shown(field)),
            Fix::Relative { service, .. } => format!("Wrote {service}'s Windows path relative to the compose file"),
            Fix::Loopback { service } => format!("Published {service}'s ports on 127.0.0.1"),
        }
    }
}

fn shown(field: &str) -> String {
    match field {
        "privileged" | "init" | "read_only" => format!("{field}: true"),
        other => other.to_string(),
    }
}

/// One fix in a preview: whether Quayside can make it, and why not when it can't.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FixLine {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// What a set of fixes would change, before anything is written.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub file: String,
    /// A fingerprint of the file this was made from, so applying can tell if it changed since.
    pub hash: String,
    pub fixes: Vec<FixLine>,
    pub diff: Vec<DiffLine>,
    /// Set when nothing can be written, with why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    #[serde(skip)]
    text: Option<String>,
    #[serde(skip)]
    before: String,
    #[serde(skip)]
    app: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub file: String,
    /// What it did, in a sentence.
    pub title: String,
    pub fixed: usize,
    /// Hands the change back to `undo`.
    pub undo: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Undone {
    pub file: String,
    pub title: String,
}

// ───────────── Reading the file's text ─────────────

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_content(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.starts_with('#')
}

/// A mapping line's key and what follows its colon. Not for sequence items.
fn key_of(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    if t.starts_with('-') || t.starts_with('#') {
        return None;
    }
    let (key, rest) = t.split_once(':')?;
    Some((key.trim().trim_matches(['"', '\'']).to_string(), rest.trim().to_string()))
}

/// Where one service sits in the file: its line, the end of its block, and its keys' indent.
struct Block {
    end: usize,
    keys: usize,
    start: usize,
}

fn service_block(lines: &[String], name: &str) -> Result<Block, String> {
    if lines.iter().any(|l| l.starts_with('\t')) {
        return Err("The file is indented with tabs, so Quayside won't edit it.".into());
    }
    let start = lines
        .iter()
        .position(|l| indent_of(l) == 0 && key_of(l).is_some_and(|(k, rest)| k == "services" && (rest.is_empty() || rest.starts_with('#'))))
        .ok_or("Quayside couldn't find a services: section written as a block, so it won't edit the file.")?;
    let end = (start + 1..lines.len()).find(|&i| is_content(&lines[i]) && indent_of(&lines[i]) == 0).unwrap_or(lines.len());
    let service_indent = lines[start + 1..end].iter().find(|l| is_content(l)).map(|l| indent_of(l)).ok_or("The services: section is empty.")?;
    let at = (start + 1..end)
        .find(|&i| indent_of(&lines[i]) == service_indent && key_of(&lines[i]).is_some_and(|(k, _)| k == name))
        .ok_or_else(|| format!("Quayside couldn't find {name} in this file; it may come from another one."))?;
    let rest = key_of(&lines[at]).map(|(_, r)| r).unwrap_or_default();
    let anchor_only = rest.starts_with('&') && rest.split_whitespace().nth(1).is_none_or(|w| w.starts_with('#'));
    if !(rest.is_empty() || rest.starts_with('#') || anchor_only) {
        return Err(format!("{name} is written on one line, so Quayside can't change it safely."));
    }
    let body_end = (at + 1..end).find(|&i| is_content(&lines[i]) && indent_of(&lines[i]) <= service_indent).unwrap_or(end);
    let keys = (at + 1..body_end).find(|&i| is_content(&lines[i])).map(|i| indent_of(&lines[i])).ok_or_else(|| format!("{name} has nothing under it."))?;
    Ok(Block { end: body_end, keys, start: at })
}

/// The line of a key directly under a service.
fn key_line(lines: &[String], block: &Block, key: &str) -> Option<usize> {
    (block.start + 1..block.end).find(|&i| indent_of(&lines[i]) == block.keys && key_of(&lines[i]).is_some_and(|(k, _)| k == key))
}

/// Where a key's value ends: the lines under it, and a sequence written at the key's own indent.
fn value_end(lines: &[String], at: usize, end: usize) -> usize {
    let indent = indent_of(&lines[at]);
    let mut last = at;
    for (i, line) in lines.iter().enumerate().take(end).skip(at + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let deeper = indent_of(line) > indent || (indent_of(line) == indent && line.trim_start().starts_with("- "));
        if !deeper {
            break;
        }
        last = i;
    }
    last + 1
}

/// A YAML scalar as written on one line: its text without quotes, and how it was quoted.
fn unquote(token: &str) -> (String, Option<char>) {
    let t = token.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return (t[1..t.len() - 1].replace("\\\\", "\u{1}").replace("\\\"", "\"").replace('\u{1}', "\\"), Some('"'));
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return (t[1..t.len() - 1].replace("''", "'"), Some('\''));
    }
    (t.to_string(), None)
}

/// A sequence item's value on its own line, without a trailing comment: where it starts and ends.
fn item_token(line: &str) -> Option<(usize, usize)> {
    let dash = line.find("- ")?;
    if line[..dash].trim() != "" {
        return None;
    }
    let start = dash + 2 + (line[dash + 2..].len() - line[dash + 2..].trim_start().len());
    let rest = &line[start..];
    let len = match rest.chars().next()? {
        q @ ('"' | '\'') => {
            let mut close = None;
            let bytes = rest.as_bytes();
            let mut i = 1;
            while i < bytes.len() {
                if q == '"' && bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q as u8 {
                    if q == '\'' && bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    close = Some(i);
                    break;
                }
                i += 1;
            }
            close? + 1
        }
        _ => rest.find(" #").unwrap_or(rest.len()),
    };
    Some((start, start + rest[..len].trim_end().len()))
}

/// The sequence items under a key: each item's first line and the end of its lines.
fn items(lines: &[String], at: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut dash: Option<usize> = None;
    for (i, line) in lines.iter().enumerate().take(end).skip(at + 1) {
        if !is_content(line) {
            continue;
        }
        let t = line.trim_start();
        let here = indent_of(line);
        if t.starts_with("- ") || t == "-" {
            if dash.is_none() {
                dash = Some(here);
            }
            if Some(here) == dash {
                if let Some(last) = out.last_mut() {
                    last.1 = i;
                }
                out.push((i, end));
                continue;
            }
        }
    }
    if let Some(last) = out.last_mut() {
        // An item's lines end at its last line with something on it.
        let mut stop = last.0 + 1;
        for (i, line) in lines.iter().enumerate().take(end).skip(last.0 + 1) {
            if is_content(line) {
                stop = i + 1;
            }
        }
        last.1 = stop;
    }
    out
}

/// A drive letter's colon isn't a separator: `C:\data:/data` is `C:\data` and `/data`.
fn split_bind(raw: &str) -> Option<(String, String)> {
    let split = match raw.as_bytes() {
        [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => raw[2..].split_once(':').map(|(s, r)| (format!("{}{s}", &raw[..2]), r.to_string())),
        _ => raw.split_once(':').map(|(s, r)| (s.to_string(), r.to_string())),
    }?;
    Some(split)
}

// ───────────── Making a fix ─────────────

fn remove(lines: &mut Vec<String>, service: &str, field: &str) -> Result<(), String> {
    let block = service_block(lines, service)?;
    let at =
        key_line(lines, &block, field).ok_or_else(|| format!("Quayside couldn't find {field} under {service} in this file; it may come from another one."))?;
    let end = value_end(lines, at, block.end);
    lines.drain(at..end);
    Ok(())
}

/// Keys the long form of a mount starts with, which tell it from `- C:\data:/data`.
const MOUNT_KEYS: [&str; 8] = ["type", "source", "target", "read_only", "bind", "volume", "tmpfs", "consistency"];

/// Where the value of `key:` sits on a line (which may start an item with `- `), without a comment.
fn after_key(line: &str, key: &str) -> Option<(usize, usize)> {
    let mut start = line.len() - line.trim_start().len();
    if line[start..].starts_with("- ") {
        start += 2;
        start += line[start..].len() - line[start..].trim_start().len();
    }
    let prefix = format!("{key}:");
    if !line[start..].starts_with(&prefix) {
        return None;
    }
    let mut from = start + prefix.len();
    from += line[from..].len() - line[from..].trim_start().len();
    let to = line[from..].find(" #").map_or(line.len(), |p| from + p);
    Some((from, from + line[from..to].trim_end().len()))
}

fn relative(lines: &mut [String], service: &str, index: usize, dir: &str) -> Result<(), String> {
    let block = service_block(lines, service)?;
    let at = key_line(lines, &block, "volumes").ok_or_else(|| format!("Quayside couldn't find {service}'s volumes in this file."))?;
    let end = value_end(lines, at, block.end);
    let mut found = 0;
    for (first, last) in items(lines, at, end) {
        let Some(token) = item_token(&lines[first]) else { continue };
        let long = key_of(&lines[first][token.0..token.1]).is_some_and(|(k, _)| MOUNT_KEYS.contains(&k.as_str()));
        let (line_at, span, source) = if long {
            let kind = (first..last).find_map(|i| after_key(&lines[i], "type").map(|(a, b)| unquote(&lines[i][a..b]).0));
            let source = (first..last).find_map(|i| after_key(&lines[i], "source").map(|span| (i, span)));
            match (kind.as_deref(), source) {
                (Some("bind"), Some((i, (a, b)))) => (i, (a, b), unquote(&lines[i][a..b]).0),
                _ => continue,
            }
        } else {
            match split_bind(&unquote(&lines[first][token.0..token.1]).0) {
                Some((source, _)) => (first, token, source),
                None => continue,
            }
        };
        if !crate::preflight::is_windows_path(&source) {
            continue;
        }
        if found < index {
            found += 1;
            continue;
        }
        if !subject::inside(&source, dir) {
            return Err(format!("{source} isn't inside the app's folder, so there's no relative path for it."));
        }
        let rest = source.replace('\\', "/").get(dir.replace('\\', "/").trim_end_matches('/').len()..).map(str::to_string);
        let Some(rest) = rest else { return Err(format!("Quayside couldn't work out a relative path for {source}.")) };
        let line = lines[line_at].clone();
        let quoted = unquote(&line[span.0..span.1]).1;
        let written = if quoted == Some('"') { source.replace('\\', "\\\\") } else { source.clone() };
        let Some(pos) = line[span.0..span.1].find(&written) else {
            return Err(format!("Quayside couldn't find {source} as written in {service}'s volumes."));
        };
        let mut next = line.clone();
        next.replace_range(span.0 + pos..span.0 + pos + written.len(), &format!(".{rest}"));
        lines[line_at] = next;
        return Ok(());
    }
    Err(format!("Quayside couldn't find that Windows path in {service}'s volumes."))
}

fn loopback(lines: &mut Vec<String>, service: &str) -> Result<usize, String> {
    let block = service_block(lines, service)?;
    let at =
        key_line(lines, &block, "ports").ok_or_else(|| format!("Quayside couldn't find {service}'s ports in this file; they may come from another one."))?;
    let rest = key_of(&lines[at]).map(|(_, r)| r).unwrap_or_default();
    if rest.starts_with('[') {
        return Err(format!("{service}'s ports are written on one line, so Quayside can't change them safely."));
    }
    let end = value_end(lines, at, block.end);
    let mut changed = 0;
    let mut inserts: Vec<(usize, String)> = Vec::new();
    for (first, last) in items(lines, at, end) {
        let Some((s, e)) = item_token(&lines[first]) else { continue };
        let line = lines[first].clone();
        let token = &line[s..e];
        if key_of(token).is_some_and(|(k, _)| matches!(k.as_str(), "target" | "published" | "host_ip" | "protocol" | "mode" | "name" | "app_protocol")) {
            // The long form: add host_ip unless it has one.
            let has_ip = (first..last).any(|i| lines[i].trim_start().trim_start_matches("- ").starts_with("host_ip:"));
            if !has_ip {
                let indent = s;
                let after = (first..last).rev().find(|&i| is_content(&lines[i])).unwrap_or(first);
                inserts.push((after + 1, format!("{}host_ip: 127.0.0.1", " ".repeat(indent))));
                changed += 1;
            }
            continue;
        }
        let (value, quote) = unquote(token);
        let (spec, protocol) = value.split_once('/').map(|(a, b)| (a.to_string(), format!("/{b}"))).unwrap_or((value.clone(), String::new()));
        if spec.contains('-') || spec.is_empty() {
            continue;
        }
        let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
        let next = match parts.as_slice() {
            [container] => format!("127.0.0.1::{container}{protocol}"),
            [container, host] => format!("127.0.0.1:{host}:{container}{protocol}"),
            _ => continue,
        };
        let q = quote.unwrap_or('"');
        let mut edited = line.clone();
        edited.replace_range(s..e, &format!("{q}{next}{q}"));
        lines[first] = edited;
        changed += 1;
    }
    for (at, line) in inserts.into_iter().rev() {
        lines.insert(at, line);
    }
    if changed == 0 {
        return Err(format!("All of {service}'s ports already have an address."));
    }
    Ok(changed)
}

/// The project as it should read after the fixes that applied.
fn expected(before: &Project, fixes: &[&Fix]) -> Project {
    let mut p = before.clone();
    for fix in fixes {
        let Some(s) = p.services.iter_mut().find(|s| s.name == fix.service()) else { continue };
        match fix {
            Fix::Remove { field, .. } => match field.as_str() {
                "privileged" => s.options.privileged = false,
                "init" => s.options.init = false,
                "read_only" => s.options.read_only = false,
                "security_opt" => s.options.security_opt.clear(),
                "sysctls" => s.options.sysctls.clear(),
                "devices" => s.options.devices.clear(),
                "platform" => s.extras.platform = None,
                _ => {}
            },
            Fix::Relative { .. } => {}
            Fix::Loopback { .. } => {
                for port in &mut s.ports {
                    if port.host_ip.as_deref().is_none_or(str::is_empty) {
                        port.host_ip = Some("127.0.0.1".into());
                    }
                }
            }
        }
    }
    p
}

/// Whether two readings describe the same app.
fn same(a: &Project, b: &Project) -> bool {
    a.name == b.name && a.services == b.services && a.networks == b.networks && a.volumes == b.volumes && a.skipped == b.skipped && a.warnings == b.warnings
}

/// What the fixes would do to the file's text, checked by reading the result back.
fn plan(file: &Path, source: &str, ids: &[String], reparse: impl Fn(&str) -> Option<Project>) -> Result<Preview, String> {
    let before = reparse(source).ok_or("Quayside can't read this compose file, so it won't change it.")?;
    let newline = if source.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = source.split('\n').map(|l| l.trim_end_matches('\r').to_string()).collect();
    let mut made: Vec<Fix> = Vec::new();
    let mut outcomes: Vec<Option<FixLine>> = vec![None; ids.len()];
    // A relative fix counts its service's Windows paths in the text as it stands, so the later
    // paths change first and the earlier ones keep their places.
    let mut order: Vec<usize> = (0..ids.len()).collect();
    order.sort_by_key(|&i| match Fix::parse(&ids[i]) {
        Ok(Fix::Relative { index, .. }) => std::cmp::Reverse(index),
        _ => std::cmp::Reverse(usize::MAX),
    });
    for i in order {
        let id = &ids[i];
        let outcome = Fix::parse(id).and_then(|fix| {
            if made.contains(&fix) {
                return Ok(fix);
            }
            let mut next = lines.clone();
            match &fix {
                Fix::Remove { service, field } => remove(&mut next, service, field)?,
                Fix::Relative { service, index } => relative(&mut next, service, *index, &before.dir)?,
                Fix::Loopback { service } => {
                    loopback(&mut next, service)?;
                }
            }
            lines = next;
            made.push(fix.clone());
            Ok(fix)
        });
        outcomes[i] = Some(match outcome {
            Ok(fix) => FixLine { id: id.clone(), title: fix.title(), refused: None },
            Err(reason) => FixLine { id: id.clone(), title: Fix::parse(id).map(|f| f.title()).unwrap_or_else(|_| id.clone()), refused: Some(reason) },
        });
    }
    let fixes: Vec<FixLine> = outcomes.into_iter().flatten().collect();
    let hash = fingerprint(source);
    let shown = file.to_string_lossy().into_owned();
    let refused = |reason: String| Preview {
        file: shown.clone(),
        hash: hash.clone(),
        fixes: fixes.clone(),
        diff: Vec::new(),
        blocked: Some(reason),
        text: None,
        before: source.to_string(),
        app: before.name.clone(),
    };
    if made.is_empty() {
        let reason = fixes.iter().find_map(|f| f.refused.clone()).unwrap_or_else(|| "There's nothing to change.".into());
        return Ok(refused(reason));
    }
    let text = lines.join(newline);
    let after = reparse(&text).ok_or("The changed file wouldn't read as a compose file, so Quayside left it alone.")?;
    let made_refs: Vec<&Fix> = made.iter().collect();
    let want = expected(&before, &made_refs);
    // A relative path resolves to the same folder, so only the file's words change.
    let relative_ok = made.iter().filter(|f| matches!(f, Fix::Relative { .. })).all(|f| {
        let count = |p: &Project| subject::from_project(p).workloads.iter().find(|w| w.name == f.service()).map_or(0, |w| w.windows_binds.len());
        count(&after) < count(&before)
    });
    if !same(&want, &after) || !relative_ok {
        return Ok(refused("Quayside couldn't make these changes without changing something else in the file.".into()));
    }
    Ok(Preview { file: shown, hash, fixes, diff: diff(source, &text, 2), blocked: None, text: Some(text), before: source.to_string(), app: before.name })
}

fn read(file: &Path) -> EngineResult<(PathBuf, String)> {
    if !crate::mounts::may_touch(&file.to_string_lossy()) {
        return Err(EngineError::InvalidInput("Quayside doesn't change compose files on network shares.".into()));
    }
    let file = compose::find_file(file)?;
    let source = std::fs::read_to_string(&file).map_err(|e| EngineError::Io(format!("Quayside couldn't read {}: {e}", file.display())))?;
    Ok((file, source))
}

/// What the fixes would change in the compose file, without writing anything.
pub fn preview(file: &Path, ids: &[String]) -> EngineResult<Preview> {
    if ids.is_empty() || ids.len() > 50 {
        return Err(EngineError::InvalidInput("Choose between 1 and 50 fixes.".into()));
    }
    let (file, source) = read(file)?;
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let vars = compose::variables(&dir);
    plan(&file, &source, ids, |text| compose::parse_lenient(text, &file, &dir, &vars).ok().map(|(p, _)| p)).map_err(EngineError::InvalidInput)
}

/// A change Quayside made, kept so it can be undone. Only in memory: what was there before may
/// hold secrets, so it never goes to disk.
struct Kept {
    token: String,
    path: PathBuf,
    app: String,
    before: String,
    written: String,
    title: String,
}

static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
/// How many changes can be undone.
const KEEP: usize = 20;

fn record(app: &str, path: &Path, before: &str, after: &str, title: &str) {
    if let Some(engine) = timeline::followed().filter(|_| timeline::recording()) {
        timeline::file_edited(engine, app, path, Some(before), Some(after), title, Actor::You, None);
    }
}

/// Makes the fixes, if the file is still the one they were previewed on.
pub fn apply(file: &Path, ids: &[String], hash: &str) -> EngineResult<Applied> {
    let preview = preview(file, ids)?;
    if preview.hash != hash {
        return Err(EngineError::InvalidInput("The compose file changed since Quayside showed these changes. Look them over again.".into()));
    }
    let text = preview.text.clone().ok_or_else(|| EngineError::InvalidInput(preview.blocked.clone().unwrap_or_else(|| "There's nothing to change.".into())))?;
    let path = PathBuf::from(&preview.file);
    crate::persist::write_atomic(&path, text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save the compose file: {e}")))?;
    let made: Vec<Fix> = preview.fixes.iter().filter(|f| f.refused.is_none()).filter_map(|f| Fix::parse(&f.id).ok()).collect();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let title = match made.as_slice() {
        [one] => format!("{} in {name}", one.done()),
        many => format!("Made {} changes for other engines in {name}", many.len()),
    };
    record(&preview.app, &path, &preview.before, &text, &title);
    let token = format!("{:016x}", crate::telemetry::random_u64());
    let mut kept = KEPT.lock_safe();
    kept.push(Kept {
        token: token.clone(),
        path: path.clone(),
        app: preview.app.clone(),
        before: preview.before.clone(),
        written: fingerprint(&text),
        title: title.clone(),
    });
    let extra = kept.len().saturating_sub(KEEP);
    kept.drain(..extra);
    Ok(Applied { file: preview.file, title, fixed: made.len(), undo: token })
}

/// Puts the file back as it was before a fix, if nothing changed it since.
pub fn undo(token: &str) -> EngineResult<Undone> {
    let mut kept = KEPT.lock_safe();
    let at = kept
        .iter()
        .position(|k| k.token == token)
        .ok_or_else(|| EngineError::InvalidInput("Quayside no longer has that change, so it can't undo it.".into()))?;
    let k = &kept[at];
    let name = k.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let now = std::fs::read_to_string(&k.path).map_err(|_| EngineError::InvalidInput(format!("{name} isn't where it was, so there's nothing to undo.")))?;
    if fingerprint(&now) != k.written {
        return Err(EngineError::InvalidInput(format!("{name} changed since Quayside fixed it, so Quayside left it as it is.")));
    }
    crate::persist::write_atomic(&k.path, k.before.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't save {name}: {e}")))?;
    let title = format!("Undid “{}”", k.title);
    record(&k.app, &k.path, &now, &k.before, &title);
    let done = Undone { file: k.path.to_string_lossy().into_owned(), title };
    kept.remove(at);
    Ok(done)
}

// ───────────── Commands ─────────────

/// What the chosen fixes would change in an app's compose file.
#[crate::telemetry::command]
pub fn portability_fix_preview(file: String, fixes: Vec<String>) -> EngineResult<Preview> {
    preview(Path::new(&file), &fixes)
}

/// Makes the chosen fixes, if the file hasn't changed since their preview.
#[crate::telemetry::command]
pub fn portability_fix_apply(file: String, fixes: Vec<String>, hash: String) -> EngineResult<Applied> {
    apply(Path::new(&file), &fixes, &hash)
}

/// Undoes a fix, if nothing changed the file since.
#[crate::telemetry::command]
pub fn portability_fix_undo(undo: String) -> EngineResult<Undone> {
    self::undo(&undo)
}

#[cfg(test)]
pub(super) fn plan_text(file: &Path, source: &str, ids: &[String], reparse: impl Fn(&str) -> Option<Project>) -> Result<(Preview, Option<String>), String> {
    plan(file, source, ids, reparse).map(|p| {
        let text = p.text.clone();
        (p, text)
    })
}
