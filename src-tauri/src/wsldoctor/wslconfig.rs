//! `.wslconfig`, in your profile folder: the settings WSL reads when it starts the VM every distro
//! shares. Quayside reads `memory` and `autoMemoryReclaim` from it and changes only those lines,
//! so comments, blank lines, the order of everything, every key it doesn't know, the line endings
//! and the encoding stay as they were. WSL reads the file as its VM starts, so a change applies
//! after `wsl --shutdown`. WSL Containers has settings of its own and doesn't read this file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    ai::fix::DiffLine,
    engine::error::{EngineError, EngineResult},
};

pub const FILE: &str = ".wslconfig";
const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

/// `%USERPROFILE%\.wslconfig`.
pub fn path() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(FILE))
}

/// How WSL gives cached memory back to Windows (`[experimental] autoMemoryReclaim`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Reclaim {
    Disabled,
    /// Slowly, as the cache goes unused.
    Gradual,
    /// All at once, after WSL has been idle a while. WSL's default, and what it does with a value
    /// it doesn't know.
    DropCache,
}

impl Reclaim {
    pub fn parse(value: &str) -> Reclaim {
        match value.trim().to_ascii_lowercase().as_str() {
            "disabled" => Reclaim::Disabled,
            "gradual" => Reclaim::Gradual,
            _ => Reclaim::DropCache,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Reclaim::Disabled => "disabled",
            Reclaim::Gradual => "gradual",
            Reclaim::DropCache => "dropCache",
        }
    }
}

/// What the file sets, for the page.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub path: String,
    pub exists: bool,
    /// `[wsl2] memory`, when it's set to a size WSL reads.
    pub memory_bytes: Option<u64>,
    /// `memory` as written, when set.
    pub memory_text: Option<String>,
    /// What WSL does: the file's choice, or its default when the file doesn't set one.
    pub reclaim: Reclaim,
    pub reclaim_set: bool,
    /// `[experimental] sparseVhd`: new distros get sparse disks.
    pub sparse_vhd: Option<bool>,
    /// This PC's memory: WSL's VM gets half of it unless `memory` says otherwise.
    pub host_memory_bytes: Option<u64>,
    /// Why the file couldn't be read or changed, when it couldn't.
    pub problem: Option<String>,
}

/// A change to make. Missing fields stay as they are.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    /// The VM's memory limit in bytes, or 0 to leave it to WSL (the line goes).
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    #[serde(default)]
    pub reclaim: Option<ReclaimChoice>,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReclaimChoice {
    /// Leave it to WSL: the line goes.
    Default,
    Disabled,
    Gradual,
    DropCache,
}

/// What saving a change would do to the file.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub path: String,
    /// The file doesn't exist yet, so saving creates it.
    pub creates: bool,
    pub diff: Vec<DiffLine>,
    /// The file as it is now, fingerprinted, so a save refuses a file that changed since.
    pub fingerprint: String,
    pub unchanged: bool,
}

// ───────────── Text ─────────────

/// The file's text and how it was stored, so a change goes back the same way.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub text: String,
    pub utf16: bool,
}

/// Reads the file. A file that's missing is empty; one that isn't UTF-8 or UTF-16 text is refused,
/// since changing it could break what's there.
pub fn read(path: &Path) -> EngineResult<Option<Stored>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(EngineError::Io(format!("Couldn't read {}: {e}", path.display()))),
    };
    decode(&bytes).map(Some).ok_or_else(|| EngineError::InvalidInput(format!("{} isn't UTF-8 or UTF-16 text, so Quayside leaves it alone.", path.display())))
}

pub fn decode(bytes: &[u8]) -> Option<Stored> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16(&units).ok().map(|text| Stored { text, utf16: true });
    }
    String::from_utf8(bytes.to_vec()).ok().map(|text| Stored { text, utf16: false })
}

pub fn encode(stored: &Stored) -> Vec<u8> {
    if stored.utf16 {
        let mut out = vec![0xFF, 0xFE];
        out.extend(stored.text.encode_utf16().flat_map(u16::to_le_bytes));
        out
    } else {
        stored.text.as_bytes().to_vec()
    }
}

/// `[name]`, with any spaces inside, as WSL reads section headers.
fn header(line: &str) -> Option<String> {
    let t = line.trim().trim_start_matches('\u{feff}');
    t.strip_prefix('[')?.strip_suffix(']').map(|n| n.trim().to_ascii_lowercase())
}

fn is_comment(line: &str) -> bool {
    let t = line.trim().trim_start_matches('\u{feff}');
    t.is_empty() || t.starts_with('#') || t.starts_with(';')
}

/// A key line's key and its value without an inline comment.
fn key_value(line: &str) -> Option<(&str, &str)> {
    if is_comment(line) || header(line).is_some() {
        return None;
    }
    let (key, rest) = line.split_once('=')?;
    let value = comment_at(rest).map_or(rest, |at| &rest[..at]);
    Some((key.trim().trim_start_matches('\u{feff}'), value.trim().trim_matches('"')))
}

/// Where an inline comment starts in a value: a `#` after whitespace.
fn comment_at(rest: &str) -> Option<usize> {
    rest.char_indices().find(|&(i, c)| c == '#' && i > 0 && rest[..i].ends_with([' ', '\t'])).map(|(i, _)| i)
}

/// A key's value in a section, as WSL would read it: keys and sections ignore case, and the last
/// line for a key wins.
pub fn get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current: Option<String> = None;
    let mut found = None;
    for line in text.lines() {
        if let Some(name) = header(line) {
            current = Some(name);
            continue;
        }
        if current.as_deref() == Some(&section.to_ascii_lowercase())
            && let Some((k, v)) = key_value(line)
            && k.eq_ignore_ascii_case(key)
        {
            found = Some(v.to_string());
        }
    }
    found
}

/// Sets `key` in `section` to `value`, or removes it for `None`, changing nothing else. Every line
/// for the key takes the new value, keeping its own spacing and comment; a key that isn't there yet
/// goes after the section's last setting, and a section that isn't there goes at the end.
pub fn set(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let wanted = section.to_ascii_lowercase();
    let mut current: Option<String> = None;
    let (mut start, mut after) = (None::<usize>, None::<usize>);
    let mut matches = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(name) = header(line) {
            current = Some(name);
            if current.as_deref() == Some(wanted.as_str()) && start.is_none() {
                start = Some(i);
                after = Some(i);
            }
            continue;
        }
        if current.as_deref() != Some(wanted.as_str()) {
            continue;
        }
        if !is_comment(line) && start.is_some_and(|s| lines[s..i].iter().filter(|l| header(l).is_some()).count() == 1) {
            after = Some(i);
        }
        if key_value(line).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)) {
            matches.push(i);
        }
    }
    match value {
        Some(value) if !matches.is_empty() => {
            for &i in &matches {
                lines[i] = with_value(&lines[i], value);
            }
        }
        Some(value) => match after {
            Some(i) => lines.insert(i + 1, format!("{key}={value}")),
            None => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{section}]"));
                lines.push(format!("{key}={value}"));
            }
        },
        None => {
            for &i in matches.iter().rev() {
                lines.remove(i);
            }
        }
    }
    let mut out = lines.join(newline);
    if !out.is_empty() && (text.is_empty() || text.ends_with('\n')) {
        out.push_str(newline);
    }
    out
}

/// A key line with its value replaced, keeping the key's spelling, the spacing around `=` and any
/// comment after the value.
fn with_value(line: &str, value: &str) -> String {
    let Some(eq) = line.find('=') else { return line.to_string() };
    let (left, rest) = (&line[..=eq], &line[eq + 1..]);
    let lead = &rest[..rest.len() - rest.trim_start().len()];
    let tail = comment_at(rest).map(|at| {
        let before = &rest[..at];
        &rest[before.trim_end().len()..]
    });
    format!("{left}{lead}{value}{}", tail.unwrap_or(""))
}

/// Applies a change to the file's text.
pub fn apply(text: &str, change: &Change) -> String {
    let mut out = text.to_string();
    if let Some(bytes) = change.memory_bytes {
        out = set(&out, "wsl2", "memory", (bytes > 0).then(|| format_size(bytes)).as_deref());
    }
    if let Some(choice) = change.reclaim {
        let value = match choice {
            ReclaimChoice::Default => None,
            ReclaimChoice::Disabled => Some(Reclaim::Disabled.as_str()),
            ReclaimChoice::Gradual => Some(Reclaim::Gradual.as_str()),
            ReclaimChoice::DropCache => Some(Reclaim::DropCache.as_str()),
        };
        out = set(&out, "experimental", "autoMemoryReclaim", value);
    }
    out
}

// ───────────── Sizes ─────────────

/// A size as WSL writes them: a number with an optional unit (B, KB, MB, GB, TB; the B can go),
/// each 1024 times the last.
pub fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_uppercase();
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let (number, unit) = (&t[..split], t[split..].trim());
    let number: f64 = number.parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0)?;
    let scale = match unit.trim_end_matches('B') {
        "" => 1u64,
        "K" => 1 << 10,
        "M" => MIB,
        "G" => GIB,
        "T" => 1 << 40,
        _ => return None,
    };
    Some((number * scale as f64).round() as u64)
}

/// The shortest way to write a size WSL reads: whole GB, else whole MB.
pub fn format_size(bytes: u64) -> String {
    if bytes.is_multiple_of(GIB) { format!("{}GB", bytes / GIB) } else { format!("{}MB", bytes.div_ceil(MIB)) }
}

/// Why a memory limit can't be used, if it can't: at least 1 GB, and no more than this PC has.
pub fn check_memory(bytes: u64, host: Option<u64>) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    if bytes < GIB {
        return Some("Give WSL at least 1 GB of memory.".into());
    }
    match host {
        Some(host) if bytes > host => Some(format!("This PC has {} GB of memory, so WSL can't have more than that.", host / GIB)),
        _ => None,
    }
}

// ───────────── The file ─────────────

pub fn view(path: &Path) -> View {
    let host = crate::engine::resources::host_memory();
    let mut v = View {
        path: path.display().to_string(),
        exists: path.is_file(),
        memory_bytes: None,
        memory_text: None,
        reclaim: Reclaim::DropCache,
        reclaim_set: false,
        sparse_vhd: None,
        host_memory_bytes: host,
        problem: None,
    };
    match read(path) {
        Ok(Some(stored)) => {
            v.memory_text = get(&stored.text, "wsl2", "memory");
            v.memory_bytes = v.memory_text.as_deref().and_then(parse_size);
            if let Some(r) = get(&stored.text, "experimental", "autoMemoryReclaim") {
                (v.reclaim, v.reclaim_set) = (Reclaim::parse(&r), true);
            }
            v.sparse_vhd = get(&stored.text, "experimental", "sparseVhd").map(|s| s.eq_ignore_ascii_case("true"));
        }
        Ok(None) => {}
        Err(e) => v.problem = Some(e.to_string()),
    }
    v
}

fn checked(change: &Change, host: Option<u64>) -> EngineResult<()> {
    if let Some(problem) = change.memory_bytes.and_then(|b| check_memory(b, host)) {
        return Err(EngineError::InvalidInput(problem));
    }
    Ok(())
}

/// What a change would do to the file, without writing it.
pub fn preview(path: &Path, change: &Change) -> EngineResult<Preview> {
    preview_on(path, change, crate::engine::resources::host_memory())
}

/// `preview` on a PC with `host` bytes of memory, which a memory limit can't be more than.
pub fn preview_on(path: &Path, change: &Change, host: Option<u64>) -> EngineResult<Preview> {
    checked(change, host)?;
    let stored = read(path)?;
    let before = stored.as_ref().map(|s| s.text.clone()).unwrap_or_default();
    let after = apply(&before, change);
    Ok(Preview {
        path: path.display().to_string(),
        creates: stored.is_none(),
        diff: crate::ai::fix::diff(&before, &after, 3),
        fingerprint: crate::ai::fix::fingerprint(&before),
        unchanged: before == after,
    })
}

/// Writes a change, as `preview` showed it. Refuses when the file changed since the preview.
pub fn save(path: &Path, change: &Change, fingerprint: &str) -> EngineResult<View> {
    save_on(path, change, fingerprint, crate::engine::resources::host_memory())
}

/// `save` on a PC with `host` bytes of memory.
pub fn save_on(path: &Path, change: &Change, fingerprint: &str, host: Option<u64>) -> EngineResult<View> {
    checked(change, host)?;
    let stored = read(path)?;
    let before = stored.as_ref().map(|s| s.text.clone()).unwrap_or_default();
    if crate::ai::fix::fingerprint(&before) != fingerprint {
        return Err(EngineError::InvalidInput(format!("{} changed since Quayside read it. Look at the change again, then save.", path.display())));
    }
    let after = Stored { text: apply(&before, change), utf16: stored.as_ref().is_some_and(|s| s.utf16) };
    if after.text != before {
        crate::persist::write_atomic(path, &encode(&after)).map_err(|e| EngineError::Io(format!("Couldn't write {}: {e}", path.display())))?;
    }
    Ok(view(path))
}
