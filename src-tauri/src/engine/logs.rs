//! Reads container log lines the way a person would. Each line is checked for a structured shape
//! (JSON, logfmt, syslog) or a plain-text convention (.NET console, Python, nginx, glog, Go
//! panics...), so the UI gets a level, a message and fields instead of text to re-parse. ANSI
//! colors become style runs over the plain text, and lines that continue an entry (stack traces,
//! the indented body of a .NET console entry) are marked so the UI can fold them into the entry
//! above. Everything here runs once per line inside the logs batching loop, so it stays cheap:
//! early-outs on the first byte, hand-written scanners, no regexes.

use std::{borrow::Cow, fmt};

use serde::{Deserialize, Serialize, Serializer, de};
use time::OffsetDateTime;

use super::parse::parse_rfc3339;

// ───────────── Payload ─────────────

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Json,
    Logfmt,
    Syslog,
    #[default]
    Text,
}

impl Format {
    fn is_text(&self) -> bool {
        *self == Format::Text
    }
}

/// An ANSI color: one of the 256 indexed colors (0–15 are the themable ones) or a 24-bit color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Index(u8),
    Rgb(u8, u8, u8),
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Color::Index(n) => s.serialize_u8(*n),
            Color::Rgb(r, g, b) => s.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}")),
        }
    }
}

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const INVERSE: u8 = 16;
pub const STRIKE: u8 = 32;

/// Styled text from `s` to `e`, in UTF-16 code units of the plain text so the UI can slice it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct StyleRun {
    pub s: u32,
    pub e: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<Color>,
    #[serde(skip_serializing_if = "is_zero")]
    pub a: u8,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One line of container output. Only `stream`, `timestamp` and `text` are always present;
/// everything a line doesn't have is left out of the payload.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub stream: &'static str,
    pub timestamp: Option<String>,
    /// The line as written, without ANSI codes: what search matches and copy copies.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<Level>,
    #[serde(skip_serializing_if = "Format::is_text")]
    pub format: Format,
    /// The library or convention that wrote it, when it's recognizable: "Serilog", "pino", ".NET".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flavor: Option<&'static str>,
    /// The human message, when it isn't simply `text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(String, String)>,
    #[serde(skip_serializing_if = "is_false")]
    pub fields_truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<StyleRun>,
    /// Continues the previous entry on the same stream (a stack frame, an indented body line).
    #[serde(skip_serializing_if = "is_false")]
    pub cont: bool,
    /// Its place in a log view's buffer (`logquery::views`), so the view's query results can name it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// While the view has a query: whether the entry this line starts or continues matches it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<bool>,
    /// Not a line: the follow skipped this many lines here to keep up, keeping the newest
    /// (`logquery::Outbox`). The window shows it as a row of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u64>,
}

const MAX_FIELDS: usize = 50;
const MAX_FIELD_BYTES: usize = 4096;
const MAX_RUNS: usize = 512;
const MAX_LEAVES: usize = 256;
/// A line that could start a new entry only joins the one above if it came this soon after it.
const RECENT_MS: i64 = 1000;
const TRACEBACK: &str = "Traceback (most recent call last):";

// ───────────── Streams ─────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    None,
    /// After a .NET console header: indented lines are its body.
    Dotnet,
    /// Inside a Python traceback's frames.
    PyTrace,
    /// Just after a Python exception line: chained tracebacks may follow.
    PyAfter,
    /// After a Go panic: goroutine dumps follow.
    GoPanic,
    /// Inside a Java, .NET or JavaScript stack trace.
    Trace,
}

/// Per-stream state for one follow session: stdout and stderr each get one, so a continuation
/// always joins an entry from its own pipe.
#[derive(Default)]
pub struct LogStream {
    /// A .NET console header (`info: Category[0]`) waiting for its indented message line.
    pending: Option<LogLine>,
    pending_aged: bool,
    mode: Mode,
    has_prev: bool,
    last_level: Option<Level>,
    prev_time: Option<OffsetDateTime>,
}

impl LogStream {
    /// Reads one raw line (engine timestamp prefix, ANSI codes and all) into `out`.
    pub fn push(&mut self, stream: &'static str, raw: &str, out: &mut Vec<LogLine>) {
        let (stamp, rest) = split_timestamp(raw);
        let time = stamp.map(|(_, t)| t);
        let timestamp = stamp.map(|(s, _)| s.to_string());
        let (text, styles) = decode_ansi(rest);
        let recent = match (self.prev_time, time) {
            (Some(a), Some(b)) => (b - a).whole_milliseconds() <= i128::from(RECENT_MS),
            _ => true,
        };
        if time.is_some() {
            self.prev_time = time;
        }

        if let Some(mut head) = self.pending.take() {
            self.pending_aged = false;
            self.mode = Mode::Dotnet;
            if starts_indented(&text) && !text.trim().is_empty() {
                head.message = Some(text.trim().to_string());
                head.text.push('\n');
                head.text.push_str(&text);
                out.push(head);
                return;
            }
            out.push(head);
        }

        if self.has_prev && self.continues(&text, recent) {
            out.push(LogLine { stream, timestamp, text, styles, cont: true, ..LogLine::default() });
            return;
        }

        let parsed = parse(&text);
        self.has_prev = true;
        self.last_level = parsed.level;
        self.mode = parsed.mode;
        let line = LogLine {
            stream,
            timestamp,
            text,
            level: parsed.level,
            format: parsed.format,
            flavor: parsed.flavor,
            message: parsed.message,
            fields: parsed.fields.list,
            fields_truncated: parsed.fields.truncated,
            styles,
            cont: false,
            seq: None,
            q: None,
            skipped: None,
        };
        if parsed.awaits_body {
            self.pending = Some(line);
        } else {
            out.push(line);
        }
    }

    /// Called on every batching tick. A held header goes out on the second tick, so its body line
    /// has had a full tick to arrive even when the tick lands between the two.
    pub fn tick(&mut self, out: &mut Vec<LogLine>) {
        if self.pending.is_none() {
            return;
        }
        if self.pending_aged {
            out.extend(self.pending.take());
            self.pending_aged = false;
        } else {
            self.pending_aged = true;
        }
    }

    /// Releases anything held back, when the stream ends.
    pub fn finish(&mut self, out: &mut Vec<LogLine>) {
        out.extend(self.pending.take());
    }

    fn continues(&mut self, text: &str, recent: bool) -> bool {
        let indented = starts_indented(text);
        let trimmed = text.trim_start();
        match self.mode {
            Mode::Dotnet if indented => return true,
            Mode::PyTrace => {
                if indented {
                    return true;
                }
                if !text.is_empty() {
                    // The exception line ends the frames.
                    self.mode = Mode::PyAfter;
                    return true;
                }
            }
            Mode::PyAfter => {
                if trimmed.is_empty()
                    || text.starts_with("During handling of the above exception")
                    || text.starts_with("The above exception was the direct cause")
                {
                    return true;
                }
                if text.starts_with(TRACEBACK) {
                    self.mode = Mode::PyTrace;
                    return true;
                }
            }
            Mode::GoPanic => {
                if text.is_empty()
                    || text.starts_with("goroutine ")
                    || text.starts_with('\t')
                    || text.starts_with("created by ")
                    || text.starts_with("[signal ")
                    || text.starts_with("exit status ")
                    || is_go_frame(text)
                {
                    return true;
                }
            }
            Mode::Trace if (indented && !trimmed.is_empty()) || trimmed.starts_with("Caused by:") => return true,
            _ => {}
        }
        self.mode = Mode::None;

        // Frames and markers that only ever continue an entry.
        if indented && !trimmed.is_empty() {
            if trimmed.starts_with("File \"") {
                self.mode = Mode::PyTrace;
                return true;
            }
            if text.starts_with('\t')
                || trimmed.starts_with("at ")
                || trimmed.starts_with("--- End of")
                || (trimmed.starts_with("... ") && (trimmed.ends_with(" more") || trimmed.contains("frames omitted")))
            {
                self.mode = Mode::Trace;
                return true;
            }
        }
        if trimmed.starts_with("Caused by:") || trimmed.starts_with("--- End of inner exception") {
            self.mode = Mode::Trace;
            return true;
        }
        // Lines that may start an entry of their own join the one above only if it just happened.
        if !recent {
            return false;
        }
        // `logging.exception` writes its message and then the traceback. After anything quieter
        // than a warning, a traceback is an uncaught crash and gets an entry of its own.
        if text.starts_with(TRACEBACK) && self.last_level >= Some(Level::Warn) {
            self.mode = Mode::PyTrace;
            return true;
        }
        if self.last_level >= Some(Level::Warn) && is_exception_header(text) {
            self.mode = Mode::Trace;
            return true;
        }
        matches!(scan_prefix(text), Some(Scan::Detail))
    }
}

fn starts_indented(text: &str) -> bool {
    text.starts_with([' ', '\t'])
}

/// Splits the engine's RFC 3339 timestamp (from `logs --timestamps`) off a raw line.
fn split_timestamp(line: &str) -> (Option<(&str, OffsetDateTime)>, &str) {
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    if first.len() >= 20
        && first.as_bytes()[0].is_ascii_digit()
        && let Some(t) = parse_rfc3339(first)
    {
        return (Some((first, t)), rest);
    }
    (None, line)
}

// ───────────── ANSI ─────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Style {
    fg: Option<Color>,
    bg: Option<Color>,
    attrs: u8,
}

/// Strips escape sequences and control characters, turning SGR codes into style runs over the
/// plain text. Cursor movement, erase and OSC sequences (titles, hyperlinks) are dropped.
pub fn decode_ansi(input: &str) -> (String, Vec<StyleRun>) {
    if !input.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f) {
        return (input.to_string(), Vec::new());
    }
    let mut out = String::with_capacity(input.len());
    let mut runs = Vec::new();
    let mut style = Style::default();
    let mut open = (0u32, Style::default());
    let mut pos = 0u32;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut last = None;
                    for n in chars.by_ref() {
                        if ('@'..='~').contains(&n) {
                            last = Some(n);
                            break;
                        }
                        params.push(n);
                    }
                    if last == Some('m') {
                        apply_sgr(&mut style, &params);
                    }
                }
                Some(']') => {
                    while let Some(n) = chars.next() {
                        if n == '\u{7}' {
                            break;
                        }
                        if n == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+' | '#' | '%') => {
                    chars.next();
                }
                _ => {}
            },
            c if (c < ' ' && c != '\t') || c == '\u{7f}' => {}
            c => {
                if style != open.1 {
                    close_run(&mut runs, open, pos);
                    open = (pos, style);
                }
                out.push(c);
                pos += c.len_utf16() as u32;
            }
        }
    }
    close_run(&mut runs, open, pos);
    (out, runs)
}

fn close_run(runs: &mut Vec<StyleRun>, (start, style): (u32, Style), end: u32) {
    if start < end && style != Style::default() && runs.len() < MAX_RUNS {
        runs.push(StyleRun { s: start, e: end, fg: style.fg, bg: style.bg, a: style.attrs });
    }
}

fn apply_sgr(style: &mut Style, params: &str) {
    if params.is_empty() {
        *style = Style::default();
        return;
    }
    let groups: Vec<&str> = params.split(';').collect();
    let num = |s: Option<&&str>| s.and_then(|s| s.parse::<u16>().ok());
    let mut i = 0;
    while i < groups.len() {
        let group = groups[i];
        if group.contains(':') {
            // ITU form: 38:5:n, 38:2:[colorspace]:r:g:b, 4:3 (curly underline)
            let sub: Vec<u16> = group.split(':').map(|x| x.parse().unwrap_or(0)).collect();
            match sub[0] {
                38 | 48 => {
                    let color = match sub.get(1) {
                        Some(5) => sub.get(2).map(|n| Color::Index(*n as u8)),
                        Some(2) => {
                            let v = &sub[2..];
                            let rgb = if v.len() >= 4 { &v[1..4] } else { v };
                            (rgb.len() == 3).then(|| Color::Rgb(rgb[0] as u8, rgb[1] as u8, rgb[2] as u8))
                        }
                        _ => None,
                    };
                    if sub[0] == 38 {
                        style.fg = color;
                    } else {
                        style.bg = color;
                    }
                }
                4 if sub.get(1) == Some(&0) => style.attrs &= !UNDERLINE,
                4 => style.attrs |= UNDERLINE,
                n => apply_code(style, n),
            }
            i += 1;
            continue;
        }
        let n: u16 = group.parse().unwrap_or(0);
        if n == 38 || n == 48 {
            let (color, used) = match num(groups.get(i + 1)) {
                Some(5) => (num(groups.get(i + 2)).map(|n| Color::Index(n as u8)), 3),
                Some(2) => {
                    let rgb = (num(groups.get(i + 2)), num(groups.get(i + 3)), num(groups.get(i + 4)));
                    let color = match rgb {
                        (Some(r), Some(g), Some(b)) => Some(Color::Rgb(r as u8, g as u8, b as u8)),
                        _ => None,
                    };
                    (color, 5)
                }
                _ => (None, 1),
            };
            if n == 38 {
                style.fg = color;
            } else {
                style.bg = color;
            }
            i += used;
            continue;
        }
        apply_code(style, n);
        i += 1;
    }
}

fn apply_code(style: &mut Style, n: u16) {
    match n {
        0 => *style = Style::default(),
        1 => style.attrs |= BOLD,
        2 => style.attrs |= DIM,
        3 => style.attrs |= ITALIC,
        4 | 21 => style.attrs |= UNDERLINE,
        7 => style.attrs |= INVERSE,
        9 => style.attrs |= STRIKE,
        22 => style.attrs &= !(BOLD | DIM),
        23 => style.attrs &= !ITALIC,
        24 => style.attrs &= !UNDERLINE,
        27 => style.attrs &= !INVERSE,
        29 => style.attrs &= !STRIKE,
        30..=37 => style.fg = Some(Color::Index((n - 30) as u8)),
        39 => style.fg = None,
        40..=47 => style.bg = Some(Color::Index((n - 40) as u8)),
        49 => style.bg = None,
        90..=97 => style.fg = Some(Color::Index((n - 90 + 8) as u8)),
        100..=107 => style.bg = Some(Color::Index((n - 100 + 8) as u8)),
        _ => {}
    }
}

// ───────────── Recognition ─────────────

#[derive(Default)]
struct Fields {
    list: Vec<(String, String)>,
    bytes: usize,
    truncated: bool,
}

impl Fields {
    fn push(&mut self, key: impl Into<String>, value: impl Into<String>) {
        if self.truncated {
            return;
        }
        if self.list.len() >= MAX_FIELDS {
            self.truncated = true;
            return;
        }
        let key = key.into();
        let mut value = value.into();
        let budget = MAX_FIELD_BYTES.saturating_sub(self.bytes + key.len());
        if budget == 0 {
            self.truncated = true;
            return;
        }
        if value.len() > budget {
            let mut cut = budget.saturating_sub('…'.len_utf8());
            while !value.is_char_boundary(cut) {
                cut -= 1;
            }
            value.truncate(cut);
            value.push('…');
            self.truncated = true;
        }
        self.bytes += key.len() + value.len();
        self.list.push((key, value));
    }
}

#[derive(Default)]
struct Parsed {
    level: Option<Level>,
    format: Format,
    flavor: Option<&'static str>,
    message: Option<String>,
    fields: Fields,
    mode: Mode,
    /// A .NET console header whose message is on the next line.
    awaits_body: bool,
}

/// Recognizes one line of text (already without its engine timestamp and ANSI codes).
fn parse(text: &str) -> Parsed {
    match text.as_bytes().first() {
        Some(b'{') => {
            if let Some(p) = parse_json(text) {
                return p;
            }
        }
        Some(b'<') => {
            if let Some(p) = parse_syslog(text) {
                return p;
            }
        }
        _ => {}
    }
    if let Some(p) = parse_logfmt(text) {
        return p;
    }
    parse_text(text)
}

/// A level's name in any of the spellings loggers use: `warn`, `WRN`, `warning`, `err`, `crit`.
pub(crate) fn level_word(word: &str) -> Option<Level> {
    if word.is_empty() || word.len() > 13 {
        return None;
    }
    Some(match word.to_ascii_lowercase().as_str() {
        "fatal" | "ftl" | "crit" | "crt" | "critical" | "panic" | "emerg" | "emergency" | "alert" => Level::Fatal,
        "error" | "err" | "eror" | "fail" | "failure" | "severe" => Level::Error,
        "warn" | "warning" | "wrn" => Level::Warn,
        "info" | "inf" | "information" | "informational" | "notice" => Level::Info,
        "debug" | "dbug" | "dbg" | "debg" => Level::Debug,
        "trace" | "trce" | "trc" | "verbose" | "vrb" => Level::Trace,
        _ => return None,
    })
}

/// pino and Bunyan: 10 trace, 20 debug, 30 info, 40 warn, 50 error, 60 fatal.
fn numeric_level(n: f64) -> Option<Level> {
    if !(10.0..=60.0).contains(&n) {
        return None;
    }
    Some(match n as u32 {
        0..=10 => Level::Trace,
        11..=20 => Level::Debug,
        21..=30 => Level::Info,
        31..=40 => Level::Warn,
        41..=50 => Level::Error,
        _ => Level::Fatal,
    })
}

/// syslog severities: 0 emerg, 1 alert, 2 crit, 3 err, 4 warning, 5 notice, 6 info, 7 debug.
fn syslog_level(severity: u64) -> Level {
    match severity {
        0..=2 => Level::Fatal,
        3 => Level::Error,
        4 => Level::Warn,
        5 | 6 => Level::Info,
        _ => Level::Debug,
    }
}

/// OpenTelemetry severity numbers: 1–4 trace, 5–8 debug, 9–12 info, 13–16 warn, 17–20 error, 21–24 fatal.
fn otel_level(n: u64) -> Option<Level> {
    Some(match n {
        1..=4 => Level::Trace,
        5..=8 => Level::Debug,
        9..=12 => Level::Info,
        13..=16 => Level::Warn,
        17..=20 => Level::Error,
        21..=24 => Level::Fatal,
        _ => return None,
    })
}

// ───── JSON ─────

/// A JSON value that keeps object keys in the order they were written.
enum J {
    Null,
    Bool(bool),
    Num(serde_json::Number),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl<'de> Deserialize<'de> for J {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(JVisitor)
    }
}

struct JVisitor;

impl<'de> de::Visitor<'de> for JVisitor {
    type Value = J;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<J, E> {
        Ok(J::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<J, E> {
        Ok(J::Num(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<J, E> {
        Ok(J::Num(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<J, E> {
        Ok(serde_json::Number::from_f64(v).map_or(J::Null, J::Num))
    }
    fn visit_str<E>(self, v: &str) -> Result<J, E> {
        Ok(J::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<J, E> {
        Ok(J::Str(v))
    }
    fn visit_unit<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_none<E>(self) -> Result<J, E> {
        Ok(J::Null)
    }
    fn visit_some<D: de::Deserializer<'de>>(self, d: D) -> Result<J, D::Error> {
        J::deserialize(d)
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<J, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(J::Arr(items))
    }
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<J, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = map.next_entry::<String, J>()? {
            entries.push(entry);
        }
        Ok(J::Obj(entries))
    }
}

impl fmt::Display for J {
    /// Compact JSON.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            J::Null => f.write_str("null"),
            J::Bool(b) => write!(f, "{b}"),
            J::Num(n) => write!(f, "{n}"),
            J::Str(s) => f.write_str(&serde_json::to_string(s).map_err(|_| fmt::Error)?),
            J::Arr(items) => {
                f.write_str("[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
            J::Obj(entries) => {
                f.write_str("{")?;
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{}:{v}", serde_json::to_string(k).map_err(|_| fmt::Error)?)?;
                }
                f.write_str("}")
            }
        }
    }
}

impl J {
    /// How a value reads in a field list: strings bare, everything else as compact JSON.
    fn text(&self) -> String {
        match self {
            J::Str(s) => s.clone(),
            other => other.to_string(),
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            J::Num(n) => n.as_f64(),
            J::Str(s) => s.parse().ok(),
            _ => None,
        }
    }
}

fn get<'a>(obj: &'a [(String, J)], key: &str) -> Option<&'a J> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Nested objects flattened into dotted keys, in written order. Arrays stay whole.
fn flatten<'a>(prefix: &str, obj: &'a [(String, J)], out: &mut Vec<(String, &'a J)>) {
    for (k, v) in obj {
        if out.len() >= MAX_LEAVES {
            return;
        }
        let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
        match v {
            J::Obj(inner) if !inner.is_empty() => flatten(&key, inner, out),
            _ => out.push((key, v)),
        }
    }
}

const LEVEL_KEYS: &[&str] = &[
    "@l", "level", "lvl", "log.level", "LogLevel", "loglevel", "log_level", "levelname", "severity", "Severity", "Level", "PRIORITY",
];
const MESSAGE_KEYS: &[&str] = &["@m", "msg", "message", "Message", "MESSAGE", "body", "event", "short_message"];

fn json_level(key: &str, value: &J) -> Option<Level> {
    match (key, value) {
        ("PRIORITY", v) => v.number().map(|n| syslog_level(n as u64)),
        ("level" | "lvl", J::Num(n)) => n.as_f64().and_then(numeric_level),
        (_, J::Str(s)) => level_word(s),
        _ => None,
    }
}

fn parse_json(text: &str) -> Option<Parsed> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with('}') {
        return None;
    }
    let J::Obj(obj) = serde_json::from_str::<J>(trimmed).ok()? else {
        return None;
    };
    let has = |k: &str| obj.iter().any(|(key, _)| key == k);
    if has("severityText") || has("severityNumber") || (has("body") && (has("attributes") || has("traceId") || has("timeUnixNano"))) {
        return Some(parse_otel(&obj));
    }

    let mut flat = Vec::new();
    flatten("", &obj, &mut flat);
    let find = |k: &str| flat.iter().position(|(key, _)| key == k);
    let mut used = Vec::new();

    let mut level = None;
    let mut level_key = "";
    for &key in LEVEL_KEYS {
        if let Some(i) = find(key)
            && let Some(l) = json_level(key, flat[i].1)
        {
            level = Some(l);
            level_key = key;
            used.push(i);
            break;
        }
    }
    let mut message = None;
    for &key in MESSAGE_KEYS {
        if let Some(i) = find(key)
            && let J::Str(s) = flat[i].1
        {
            message = Some(s.clone());
            used.push(i);
            break;
        }
    }
    let clef = has("@t") || has("@mt") || has("@m");
    if let Some(i) = find("@mt") {
        if message.is_none()
            && let J::Str(template) = flat[i].1
        {
            message = Some(render_template(template, &obj));
        }
        used.push(i);
    }
    if clef && level.is_none() {
        // CLEF leaves out @l for Information.
        level = Some(Level::Info);
    }
    if let Some(m) = &message {
        // The .NET JSON formatter repeats the message and its template inside State.
        for (i, (k, v)) in flat.iter().enumerate() {
            if k.ends_with("{OriginalFormat}") || (k == "State.Message" && matches!(v, J::Str(s) if s == m)) {
                used.push(i);
            }
        }
    }

    let level_value = find(level_key).map(|i| flat[i].1);
    let flavor = if clef {
        Some("Serilog")
    } else if has("LogLevel") && has("Category") {
        Some(".NET")
    } else if has("__REALTIME_TIMESTAMP") || has("_SYSTEMD_UNIT") || (has("MESSAGE") && has("PRIORITY")) {
        Some("journald")
    } else if has("@timestamp") && (find("log.level").is_some() || find("ecs.version").is_some()) {
        Some("ECS")
    } else if matches!(level_value, Some(J::Num(_))) && level_key == "level" {
        Some(if has("v") && has("name") { "Bunyan" } else { "pino" })
    } else if has("ts") && has("caller") {
        Some("zap")
    } else if has("levelname") {
        Some("Python")
    } else if has("time") && has("msg") && level_key == "level" {
        match level_value {
            Some(J::Str(s)) if s.bytes().all(|b| b.is_ascii_uppercase()) => Some("slog"),
            Some(J::Str(_)) => Some("logrus"),
            _ => None,
        }
    } else {
        None
    };

    let mut fields = Fields::default();
    for (i, (k, v)) in flat.into_iter().enumerate() {
        if !used.contains(&i) {
            fields.push(k, v.text());
        }
    }
    Some(Parsed { level, format: Format::Json, flavor, message, fields, ..Parsed::default() })
}

/// OTLP's AnyValue (`{"stringValue": "x"}`) or a plain value.
fn any_value(v: &J) -> String {
    match v {
        J::Obj(kv) if kv.len() == 1 && kv[0].0.ends_with("Value") => kv[0].1.text(),
        other => other.text(),
    }
}

fn parse_otel(obj: &[(String, J)]) -> Parsed {
    let mut level = match get(obj, "severityText") {
        Some(J::Str(s)) => level_word(s),
        _ => None,
    };
    if level.is_none() {
        level = get(obj, "severityNumber").and_then(J::number).and_then(|n| otel_level(n as u64));
    }
    let message = get(obj, "body").map(any_value);
    let mut fields = Fields::default();
    for (k, v) in obj {
        match (k.as_str(), v) {
            ("severityText" | "severityNumber" | "body", _) => {}
            ("attributes", J::Arr(items)) => {
                for item in items {
                    if let J::Obj(kv) = item
                        && let (Some(J::Str(key)), Some(value)) = (get(kv, "key"), get(kv, "value"))
                    {
                        fields.push(key.clone(), any_value(value));
                    }
                }
            }
            ("attributes", J::Obj(inner)) => {
                let mut flat = Vec::new();
                flatten("", inner, &mut flat);
                for (key, value) in flat {
                    fields.push(key, value.text());
                }
            }
            (_, J::Obj(inner)) if !inner.is_empty() => {
                let mut flat = Vec::new();
                flatten(k, inner, &mut flat);
                for (key, value) in flat {
                    fields.push(key, value.text());
                }
            }
            _ => fields.push(k.clone(), v.text()),
        }
    }
    Parsed { level, format: Format::Json, flavor: Some("OpenTelemetry"), message, fields, ..Parsed::default() }
}

/// Fills a Serilog message template (`"User {UserId} signed in"`) from the event's properties.
fn render_template(template: &str, props: &[(String, J)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("{{") {
            out.push('{');
            rest = r;
            continue;
        }
        if let Some(r) = rest.strip_prefix("}}") {
            out.push('}');
            rest = r;
            continue;
        }
        if rest.starts_with('{')
            && let Some(end) = rest.find('}')
        {
            let token = rest[1..end].trim_start_matches(['@', '$']);
            let name = token.split([':', ',']).next().unwrap_or("");
            if let Some(value) = get(props, name) {
                out.push_str(&value.text());
                rest = &rest[end + 1..];
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

// ───── logfmt ─────

/// `key=value key2="quoted value"` pairs, or None if anything on the line isn't a pair.
fn logfmt_pairs(text: &str) -> Option<Vec<(&str, Cow<'_, str>)>> {
    let s = text.trim();
    let b = s.as_bytes();
    let mut pairs = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        while i < b.len() && !matches!(b[i], b'=' | b' ' | b'\t' | b'"') {
            i += 1;
        }
        if i == start || i >= b.len() || b[i] != b'=' {
            return None;
        }
        let key = &s[start..i];
        i += 1;
        let value = if i < b.len() && b[i] == b'"' {
            i += 1;
            let mut v = Vec::new();
            let mut closed = false;
            while i < b.len() {
                match b[i] {
                    b'\\' if i + 1 < b.len() => {
                        match b[i + 1] {
                            b'n' => v.push(b'\n'),
                            b't' => v.push(b'\t'),
                            b'"' | b'\\' => v.push(b[i + 1]),
                            other => v.extend([b'\\', other]),
                        }
                        i += 2;
                    }
                    b'"' => {
                        closed = true;
                        i += 1;
                        break;
                    }
                    other => {
                        v.push(other);
                        i += 1;
                    }
                }
            }
            if !closed || (i < b.len() && b[i] != b' ' && b[i] != b'\t') {
                return None;
            }
            Cow::Owned(String::from_utf8(v).ok()?)
        } else {
            let start = i;
            while i < b.len() && b[i] != b' ' && b[i] != b'\t' {
                if b[i] == b'"' {
                    return None;
                }
                i += 1;
            }
            Cow::Borrowed(&s[start..i])
        };
        pairs.push((key, value));
    }
    Some(pairs)
}

fn parse_logfmt(text: &str) -> Option<Parsed> {
    let first = text.split_ascii_whitespace().next()?;
    if !first.contains('=') || first.starts_with('=') || text.bytes().filter(|&b| b == b'=').count() < 2 {
        return None;
    }
    let pairs = logfmt_pairs(text)?;
    if pairs.len() < 2 {
        return None;
    }
    let level_at = pairs.iter().position(|(k, _)| matches!(*k, "level" | "lvl" | "severity" | "log.level"));
    let message_at = pairs.iter().position(|(k, _)| matches!(*k, "msg" | "message"));
    if level_at.is_none() && message_at.is_none() {
        return None;
    }
    let level = level_at.and_then(|i| level_word(&pairs[i].1));
    let message = message_at.map(|i| pairs[i].1.to_string());
    let mut fields = Fields::default();
    for (i, (k, v)) in pairs.into_iter().enumerate() {
        if Some(i) != message_at && (Some(i) != level_at || level.is_none()) {
            fields.push(k, v);
        }
    }
    Some(Parsed { level, format: Format::Logfmt, message, fields, ..Parsed::default() })
}

// ───── syslog ─────

const FACILITIES: [&str; 24] = [
    "kern", "user", "mail", "daemon", "auth", "syslog", "lpr", "news", "uucp", "cron", "authpriv", "ftp", "ntp", "security", "console",
    "solaris-cron", "local0", "local1", "local2", "local3", "local4", "local5", "local6", "local7",
];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// RFC 5424, RFC 3164, or an sd-daemon priority prefix (`<3>message`).
fn parse_syslog(text: &str) -> Option<Parsed> {
    let rest = text.strip_prefix('<')?;
    let close = rest.find('>')?;
    let digits = &rest[..close];
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pri: u16 = digits.parse().ok()?;
    if pri > 191 {
        return None;
    }
    let body = &rest[close + 1..];
    let level = Some(syslog_level(u64::from(pri % 8)));
    let facility = FACILITIES[usize::from(pri / 8)];
    if let Some(after) = body.strip_prefix("1 ")
        && let Some(mut p) = rfc5424(after, facility)
    {
        p.level = level;
        return Some(p);
    }
    if let Some(mut p) = rfc3164(body, facility) {
        p.level = level;
        return Some(p);
    }
    (pri <= 7).then(|| Parsed { level, format: Format::Syslog, flavor: Some("sd-daemon"), message: Some(body.to_string()), ..Parsed::default() })
}

fn rfc5424(after: &str, facility: &str) -> Option<Parsed> {
    let mut parts = after.splitn(6, ' ');
    let (time, host, app, procid, msgid) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let mut rest = parts.next().unwrap_or("");
    if time != "-" && parse_rfc3339(time).is_none() {
        return None;
    }
    let mut fields = Fields::default();
    fields.push("facility", facility);
    for (key, value) in [("timestamp", time), ("hostname", host), ("app", app), ("procid", procid), ("msgid", msgid)] {
        if value != "-" {
            fields.push(key, value);
        }
    }
    if let Some(r) = rest.strip_prefix('-') {
        rest = r;
    } else if rest.starts_with('[') {
        while let Some(element) = rest.strip_prefix('[') {
            let id_end = element.find([' ', ']'])?;
            let id = &element[..id_end];
            let mut r = &element[id_end..];
            loop {
                r = r.trim_start_matches(' ');
                if let Some(after) = r.strip_prefix(']') {
                    r = after;
                    break;
                }
                let eq = r.find('=')?;
                let name = &r[..eq];
                let quoted = r[eq + 1..].strip_prefix('"')?;
                let mut value = String::new();
                let mut chars = quoted.char_indices();
                let mut end = None;
                while let Some((at, c)) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some((_, n)) = chars.next() {
                                if !matches!(n, '"' | '\\' | ']') {
                                    value.push('\\');
                                }
                                value.push(n);
                            }
                        }
                        '"' => {
                            end = Some(at);
                            break;
                        }
                        c => value.push(c),
                    }
                }
                fields.push(format!("{id}.{name}"), value);
                r = &quoted[end? + 1..];
            }
            rest = r;
        }
    } else {
        return None;
    }
    let message = rest.strip_prefix(' ').unwrap_or(rest).trim_start_matches('\u{feff}');
    Some(Parsed { format: Format::Syslog, flavor: Some("RFC 5424"), message: Some(message.to_string()), fields, ..Parsed::default() })
}

fn rfc3164(body: &str, facility: &str) -> Option<Parsed> {
    // "Oct 11 22:14:15 " — the day may be space-padded.
    let b = body.as_bytes();
    if b.len() < 16 || !MONTHS.contains(&body.get(..3)?) || b[3] != b' ' || b[15] != b' ' {
        return None;
    }
    let (day, clock) = (body.get(4..6)?, body.get(7..15)?);
    if !day.trim_start().bytes().all(|c| c.is_ascii_digit())
        || !clock.bytes().enumerate().all(|(i, c)| if i == 2 || i == 5 { c == b':' } else { c.is_ascii_digit() })
    {
        return None;
    }
    let mut fields = Fields::default();
    fields.push("facility", facility);
    fields.push("timestamp", &body[..15]);
    let mut rest = &body[16..];
    let first = rest.split(' ').next().unwrap_or("");
    // The hostname is optional: a first word ending in ':' or holding a [pid] is the tag.
    if !first.is_empty() && !first.ends_with(':') && !first.contains('[') {
        fields.push("hostname", first);
        rest = rest[first.len()..].trim_start();
    }
    let message = match rest.find(": ") {
        Some(colon) if !rest[..colon].contains(' ') => {
            let tag = &rest[..colon];
            match tag.split_once('[') {
                Some((app, pid)) => {
                    fields.push("app", app);
                    fields.push("procid", pid.trim_end_matches(']'));
                }
                None => fields.push("app", tag),
            }
            &rest[colon + 2..]
        }
        _ => rest,
    };
    Some(Parsed { format: Format::Syslog, flavor: Some("RFC 3164"), message: Some(message.to_string()), fields, ..Parsed::default() })
}

// ───── Plain text ─────

enum Scan {
    Level(Level),
    /// A PostgreSQL DETAIL/HINT/STATEMENT line: more about the entry above.
    Detail,
}

fn parse_text(text: &str) -> Parsed {
    let text_level = |level: Level, flavor: Option<&'static str>, mode: Mode| Parsed { level: Some(level), flavor, mode, ..Parsed::default() };

    if let Some(p) = dotnet_console(text) {
        return p;
    }
    if text.starts_with(TRACEBACK) {
        return text_level(Level::Error, Some("Python"), Mode::PyTrace);
    }
    if text.starts_with("panic: ") || text.starts_with("fatal error: ") {
        return text_level(Level::Fatal, Some("Go"), Mode::GoPanic);
    }
    if text.starts_with("Unhandled exception. ") {
        return text_level(Level::Fatal, Some(".NET"), Mode::Trace);
    }
    if let Some(level) = python_logging(text) {
        return text_level(level, Some("Python"), Mode::None);
    }
    if let Some(level) = glog(text) {
        return text_level(level, Some("glog"), Mode::None);
    }
    if let Some(level) = redis(text) {
        return text_level(level, Some("Redis"), Mode::None);
    }
    if let Some(Scan::Level(level)) = scan_prefix(text) {
        let nginx = text.len() > 10 && text.as_bytes()[4] == b'/' && text.as_bytes()[7] == b'/' && text.contains(" [");
        return text_level(level, nginx.then_some("nginx"), Mode::None);
    }
    if let Some(level) = level_assignment(text) {
        return text_level(level, None, Mode::None);
    }
    let mode = if is_exception_header(text) { Mode::Trace } else { Mode::None };
    Parsed { mode, ..Parsed::default() }
}

/// The .NET console logger: `info: Category[EventId]`, with the message indented on the next
/// line (or after the header, with the single-line formatter).
fn dotnet_console(text: &str) -> Option<Parsed> {
    let level = match text.get(..6)? {
        "trce: " => Level::Trace,
        "dbug: " => Level::Debug,
        "info: " => Level::Info,
        "warn: " => Level::Warn,
        "fail: " => Level::Error,
        "crit: " => Level::Fatal,
        _ => return None,
    };
    let rest = &text[6..];
    let (header, message) = match rest.find("] ") {
        Some(i) => (&rest[..=i], Some(rest[i + 2..].trim())),
        None => (rest.trim_end(), None),
    };
    let category = header.strip_suffix(']').and_then(|h| h.rsplit_once('[')).filter(|(category, id)| {
        !category.is_empty() && !category.contains(' ') && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
    });
    let Some((category, event_id)) = category else {
        // Not .NET: other loggers write `info: message` too.
        return Some(Parsed { level: Some(level), ..Parsed::default() });
    };
    let mut fields = Fields::default();
    fields.push("category", category);
    fields.push("eventId", event_id);
    Some(Parsed {
        level: Some(level),
        flavor: Some(".NET"),
        message: message.map(str::to_string),
        fields,
        mode: Mode::Dotnet,
        awaits_body: message.is_none(),
        ..Parsed::default()
    })
}

/// Python's default logging format: `ERROR:root:message`.
fn python_logging(text: &str) -> Option<Level> {
    let (word, rest) = text.split_once(':')?;
    let level = match word {
        "CRITICAL" => Level::Fatal,
        "ERROR" => Level::Error,
        "WARNING" => Level::Warn,
        "INFO" => Level::Info,
        "DEBUG" => Level::Debug,
        _ => return None,
    };
    let (logger, _) = rest.split_once(':')?;
    (!logger.is_empty() && !logger.contains(' ')).then_some(level)
}

/// glog and klog: `E1218 10:00:00.123456    1 main.go:42] message`.
fn glog(text: &str) -> Option<Level> {
    let b = text.as_bytes();
    if b.len() < 22 || !b[1..5].iter().all(u8::is_ascii_digit) || b[5] != b' ' || !b[6].is_ascii_digit() || b[8] != b':' {
        return None;
    }
    if !text.get(..64).unwrap_or(text).contains("] ") {
        return None;
    }
    match b[0] {
        b'I' => Some(Level::Info),
        b'W' => Some(Level::Warn),
        b'E' => Some(Level::Error),
        b'F' => Some(Level::Fatal),
        _ => None,
    }
}

/// Redis: `1:M 18 Dec 2026 21:36:40.162 # message`, where the mark is the level.
fn redis(text: &str) -> Option<Level> {
    let mut words = text.splitn(7, ' ');
    let role = words.next()?;
    let (pid, kind) = role.split_once(':')?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) || !matches!(kind, "M" | "S" | "C" | "X") {
        return None;
    }
    let (day, month, _year, _clock, mark) = (words.next()?, words.next()?, words.next()?, words.next()?, words.next()?);
    if !day.bytes().all(|b| b.is_ascii_digit()) || !MONTHS.contains(&month) {
        return None;
    }
    match mark {
        "." => Some(Level::Debug),
        "-" => Some(Level::Trace),
        "*" => Some(Level::Info),
        "#" => Some(Level::Warn),
        _ => None,
    }
}

/// Finds a level word at the start of a line, past timestamps, pids and bracketed context:
/// `2026-12-18 10:00:00 ERROR ...`, `[10:00:00 INF] ...`, `... UTC [1] LOG:  ...`. A level word in
/// the middle of a sentence never counts: the scan stops at the first ordinary word.
fn scan_prefix(text: &str) -> Option<Scan> {
    for token in text.split_ascii_whitespace().take(8) {
        if let Some(found) = token_level(token) {
            return Some(found);
        }
        if !skippable(token) {
            return None;
        }
    }
    None
}

fn token_level(token: &str) -> Option<Scan> {
    let bracketed = token.starts_with(['[', '(', '<']) || token.ends_with([']', ')', '>']);
    let core = token.trim_matches(['[', ']', '(', ')', '<', '>']);
    let (core, colon) = match core.find(':') {
        Some(i) => (&core[..i], true),
        None => (core.trim_end_matches(','), false),
    };
    // "production.ERROR:" (Monolog) names a channel first.
    let core = core.rsplit('.').next().unwrap_or(core);
    if core.is_empty() || !core.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let upper = core.bytes().all(|b| b.is_ascii_uppercase());
    if !(upper || bracketed || colon) {
        return None;
    }
    if upper && colon {
        match core {
            "DETAIL" | "HINT" | "STATEMENT" | "CONTEXT" | "QUERY" | "LOCATION" => return Some(Scan::Detail),
            "LOG" => return Some(Scan::Level(Level::Info)),
            _ => {}
        }
    }
    // Three-letter forms (INF, ERR, WRN) only in capitals or brackets, never as a lowercase word.
    if core.len() <= 3 && !upper && !bracketed {
        return None;
    }
    level_word(core).map(Scan::Level)
}

fn skippable(token: &str) -> bool {
    if token.starts_with(['[', '(', '<']) || token.ends_with([']', ')', '>']) {
        return true;
    }
    if matches!(token, "-" | "--" | "---" | "|" | "UTC" | "GMT" | "Z") {
        return true;
    }
    if MONTHS.contains(&token) || matches!(token, "Mon" | "Tue" | "Wed" | "Thu" | "Fri" | "Sat" | "Sun") {
        return true;
    }
    token.bytes().any(|b| b.is_ascii_digit()) && token.bytes().all(|b| b.is_ascii_digit() || b":.-/,+TZ#_".contains(&b))
}

/// `level=error` (or `lvl=`) anywhere on an otherwise unstructured line.
fn level_assignment(text: &str) -> Option<Level> {
    for key in ["level=", "lvl="] {
        let mut from = 0;
        while let Some(at) = text[from..].find(key) {
            let start = from + at;
            if start == 0 || text.as_bytes()[start - 1] == b' ' {
                let value = text[start + key.len()..].split(' ').next().unwrap_or("").trim_matches('"');
                if let Some(level) = level_word(value) {
                    return Some(level);
                }
            }
            from = start + key.len();
        }
    }
    None
}

/// `java.lang.IllegalStateException: boom`, `System.InvalidOperationException`.
fn is_exception_header(text: &str) -> bool {
    let head = text.split(": ").next().unwrap_or(text).trim_end();
    if head.is_empty() || head.contains(' ') || !head.contains('.') || head.starts_with('.') {
        return false;
    }
    if !head.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$' | b'`')) {
        return false;
    }
    let last = head.rsplit('.').next().unwrap_or("");
    ["Exception", "Error", "Throwable", "Fault"].iter().any(|s| last.ends_with(s))
}

/// A Go stack frame's function line: `main.main()`, `net/http.(*conn).serve(0xc000...)`.
fn is_go_frame(text: &str) -> bool {
    let Some(open) = text.find('(') else { return false };
    let name = &text[..open];
    text.ends_with(')') && !name.is_empty() && !name.contains(' ') && (name.contains('.') || name == "panic")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> LogLine {
        let mut stream = LogStream::default();
        let mut out = Vec::new();
        stream.push("stdout", text, &mut out);
        stream.finish(&mut out);
        assert_eq!(out.len(), 1, "{text}");
        out.remove(0)
    }

    fn feed(lines: &[&str]) -> Vec<LogLine> {
        let mut stream = LogStream::default();
        let mut out = Vec::new();
        for line in lines {
            stream.push("stdout", line, &mut out);
        }
        stream.finish(&mut out);
        out
    }

    fn field<'a>(line: &'a LogLine, key: &str) -> Option<&'a str> {
        line.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    // ───── JSON ─────

    #[test]
    fn pino_and_bunyan() {
        let l = one(r#"{"level":30,"time":1734540000000,"pid":7,"hostname":"api","msg":"server listening","port":8080}"#);
        assert_eq!((l.level, l.format, l.flavor), (Some(Level::Info), Format::Json, Some("pino")));
        assert_eq!(l.message.as_deref(), Some("server listening"));
        let keys: Vec<_> = l.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["time", "pid", "hostname", "port"], "written order, without level and msg");

        let l = one(r#"{"name":"shop","hostname":"h","pid":1,"level":50,"msg":"payment failed","time":"2026-12-18T10:00:00.000Z","v":0}"#);
        assert_eq!((l.level, l.flavor), (Some(Level::Error), Some("Bunyan")));
        assert_eq!(one(r#"{"level":60,"msg":"x"}"#).level, Some(Level::Fatal));
        assert_eq!(one(r#"{"level":20,"msg":"x"}"#).level, Some(Level::Debug));
    }

    #[test]
    fn serilog_clef_renders_its_template() {
        let l = one(
            r#"{"@t":"2026-12-18T10:00:00.1234567Z","@mt":"User {UserId} signed in from {@Client} in {Elapsed:0.00} ms {{literal}}","@l":"Warning","UserId":42,"Client":{"Ip":"10.0.0.1"},"Elapsed":12.5,"SourceContext":"Shop.Auth"}"#,
        );
        assert_eq!((l.level, l.flavor), (Some(Level::Warn), Some("Serilog")));
        assert_eq!(l.message.as_deref(), Some(r#"User 42 signed in from {"Ip":"10.0.0.1"} in 12.5 ms {literal}"#));
        assert_eq!(field(&l, "Client.Ip"), Some("10.0.0.1"));
        assert_eq!(field(&l, "@mt"), None);

        let l = one(r#"{"@t":"2026-12-18T10:00:00Z","@m":"Order 7 shipped","@i":"a1b2c3d4"}"#);
        assert_eq!(l.level, Some(Level::Info), "CLEF omits @l for Information");
        assert_eq!(l.message.as_deref(), Some("Order 7 shipped"));

        let l = one(r#"{"@t":"2026-12-18T10:00:00Z","@mt":"Unhandled {Missing}","@l":"Error","@x":"System.Exception: boom\n   at Program.Main()"}"#);
        assert_eq!(l.level, Some(Level::Error));
        assert_eq!(l.message.as_deref(), Some("Unhandled {Missing}"), "unknown properties stay as written");
        assert_eq!(field(&l, "@x"), Some("System.Exception: boom\n   at Program.Main()"));
    }

    #[test]
    fn ecs_flattens_nested_objects() {
        let l = one(
            r#"{"@timestamp":"2026-12-18T10:00:00.000Z","log":{"level":"error","logger":"shop.api"},"message":"upstream timed out","http":{"request":{"method":"GET"},"response":{"status_code":504}},"ecs":{"version":"8.11.0"},"tags":["a","b"]}"#,
        );
        assert_eq!((l.level, l.flavor), (Some(Level::Error), Some("ECS")));
        assert_eq!(l.message.as_deref(), Some("upstream timed out"));
        assert_eq!(field(&l, "http.request.method"), Some("GET"));
        assert_eq!(field(&l, "http.response.status_code"), Some("504"));
        assert_eq!(field(&l, "tags"), Some(r#"["a","b"]"#));
        assert_eq!(field(&l, "log.logger"), Some("shop.api"));
        assert_eq!(field(&l, "log.level"), None);
    }

    #[test]
    fn go_loggers() {
        let slog = one(r#"{"time":"2026-12-18T10:00:00.123Z","level":"WARN","msg":"cache miss","key":"user:42"}"#);
        assert_eq!((slog.level, slog.flavor, slog.message.as_deref()), (Some(Level::Warn), Some("slog"), Some("cache miss")));
        let zap = one(r#"{"level":"error","ts":1734516000.123,"caller":"api/main.go:42","msg":"dial failed","error":"connection refused"}"#);
        assert_eq!((zap.level, zap.flavor), (Some(Level::Error), Some("zap")));
        assert_eq!(field(&zap, "error"), Some("connection refused"));
        let logrus = one(r#"{"level":"warning","msg":"retrying","time":"2026-12-18T10:00:00Z","attempt":2}"#);
        assert_eq!((logrus.level, logrus.flavor), (Some(Level::Warn), Some("logrus")));
    }

    #[test]
    fn dotnet_json_console() {
        let l = one(
            r#"{"Timestamp":"2026-12-18T10:00:00.000Z","EventId":14,"LogLevel":"Information","Category":"Microsoft.Hosting.Lifetime","Message":"Now listening on: http://[::]:8080","State":{"Message":"Now listening on: http://[::]:8080","address":"http://[::]:8080","{OriginalFormat}":"Now listening on: {address}"}}"#,
        );
        assert_eq!((l.level, l.flavor), (Some(Level::Info), Some(".NET")));
        assert_eq!(l.message.as_deref(), Some("Now listening on: http://[::]:8080"));
        let keys: Vec<_> = l.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["Timestamp", "EventId", "Category", "State.address"]);
    }

    #[test]
    fn opentelemetry_log_records() {
        let l = one(
            r#"{"timeUnixNano":"1734516000000000000","severityNumber":17,"severityText":"","body":{"stringValue":"checkout failed"},"attributes":[{"key":"http.route","value":{"stringValue":"/cart"}},{"key":"retries","value":{"intValue":"3"}}],"traceId":"5b8efff798038103d269b633813fc60c","spanId":"eee19b7ec3c1b174"}"#,
        );
        assert_eq!((l.level, l.flavor), (Some(Level::Error), Some("OpenTelemetry")));
        assert_eq!(l.message.as_deref(), Some("checkout failed"));
        assert_eq!(field(&l, "http.route"), Some("/cart"));
        assert_eq!(field(&l, "retries"), Some("3"));
        assert_eq!(field(&l, "traceId"), Some("5b8efff798038103d269b633813fc60c"));

        let l = one(r#"{"severityText":"WARN","body":"disk almost full","attributes":{"disk":{"free":"2%"}}}"#);
        assert_eq!((l.level, l.message.as_deref(), field(&l, "disk.free")), (Some(Level::Warn), Some("disk almost full"), Some("2%")));
    }

    #[test]
    fn journald_and_generic_json() {
        let l = one(
            r#"{"__CURSOR":"s=1","__REALTIME_TIMESTAMP":"1734516000000000","PRIORITY":"3","_SYSTEMD_UNIT":"nginx.service","MESSAGE":"bind() failed"}"#,
        );
        assert_eq!((l.level, l.flavor, l.message.as_deref()), (Some(Level::Error), Some("journald"), Some("bind() failed")));
        assert_eq!(field(&l, "_SYSTEMD_UNIT"), Some("nginx.service"));

        let l = one(r#"{"severity":"CRITICAL","message":"out of memory"}"#);
        assert_eq!((l.level, l.message.as_deref(), l.flavor), (Some(Level::Fatal), Some("out of memory"), None));
        let l = one(r#"{"levelname":"ERROR","name":"worker","message":"job failed"}"#);
        assert_eq!((l.level, l.flavor), (Some(Level::Error), Some("Python")));

        // JSON data that isn't a log record: still fields, no level or message.
        let l = one(r#"{"orders":3,"status":"ok"}"#);
        assert_eq!((l.format, l.level, l.message.as_deref()), (Format::Json, None, None));
        assert_eq!(l.fields.len(), 2);
        // Not JSON after all.
        assert_eq!(one("{not json}").format, Format::Text);
        assert_eq!(one(r#"{"a":1} trailing"#).format, Format::Text);
    }

    #[test]
    fn fields_are_capped() {
        let many: Vec<String> = (0..60).map(|i| format!(r#""k{i}":{i}"#)).collect();
        let l = one(&format!(r#"{{"msg":"x",{}}}"#, many.join(",")));
        assert_eq!(l.fields.len(), MAX_FIELDS);
        assert!(l.fields_truncated);

        let big = "x".repeat(10_000);
        let l = one(&format!(r#"{{"msg":"x","payload":"{big}","after":1}}"#));
        assert!(l.fields_truncated);
        assert_eq!(l.fields.len(), 1);
        assert!(l.fields[0].1.len() <= MAX_FIELD_BYTES && l.fields[0].1.ends_with('…'));
    }

    // ───── logfmt ─────

    #[test]
    fn logfmt_lines() {
        let l = one(r#"time="2026-12-18T10:00:00Z" level=warning msg="Health check for container 1234 error: timeout" container=1234 retry=true"#);
        assert_eq!((l.level, l.format), (Some(Level::Warn), Format::Logfmt));
        assert_eq!(l.message.as_deref(), Some("Health check for container 1234 error: timeout"));
        assert_eq!(field(&l, "time"), Some("2026-12-18T10:00:00Z"));
        assert_eq!(field(&l, "retry"), Some("true"));
        let l = one(r#"ts=2026-12-18T10:00:00Z caller=main.go:12 msg="say \"hi\"" empty="#);
        assert_eq!((l.level, l.message.as_deref(), field(&l, "empty")), (None, Some(r#"say "hi""#), Some("")));

        // Prose with a few assignments, or pairs without a level or message, aren't logfmt.
        assert_eq!(one("Starting server port=8080 env=prod").format, Format::Text);
        assert_eq!(one("a=1 b=2 c=3").format, Format::Text);
        assert_eq!(one(r#"level=info msg="unterminated"#).format, Format::Text);
        assert_eq!(one("level=info").format, Format::Text);
    }

    // ───── syslog ─────

    #[test]
    fn syslog_5424() {
        let l = one(
            r#"<165>1 2003-10-11T22:14:15.003Z mymachine.example.com evntslog - ID47 [exampleSDID@32473 iut="3" eventSource="Application" eventID="1011"][examplePriority@32473 class="high"] An application event log entry"#,
        );
        assert_eq!((l.level, l.format, l.flavor), (Some(Level::Info), Format::Syslog, Some("RFC 5424")));
        assert_eq!(l.message.as_deref(), Some("An application event log entry"));
        assert_eq!(field(&l, "facility"), Some("local4"));
        assert_eq!(field(&l, "hostname"), Some("mymachine.example.com"));
        assert_eq!(field(&l, "procid"), None);
        assert_eq!(field(&l, "exampleSDID@32473.eventSource"), Some("Application"));
        assert_eq!(field(&l, "examplePriority@32473.class"), Some("high"));

        let l = one(r#"<11>1 - - app 42 - - boom"#);
        assert_eq!((l.level, l.message.as_deref(), field(&l, "procid")), (Some(Level::Error), Some("boom"), Some("42")));
    }

    #[test]
    fn syslog_3164_and_sd_daemon() {
        let l = one("<34>Oct 11 22:14:15 mymachine su: 'su root' failed for lonvick on /dev/pts/8");
        assert_eq!((l.level, l.flavor), (Some(Level::Fatal), Some("RFC 3164")));
        assert_eq!(l.message.as_deref(), Some("'su root' failed for lonvick on /dev/pts/8"));
        assert_eq!((field(&l, "hostname"), field(&l, "app")), (Some("mymachine"), Some("su")));
        let l = one("<30>Dec  8 09:01:02 sshd[812]: Accepted publickey for dev");
        assert_eq!((l.level, field(&l, "hostname"), field(&l, "app"), field(&l, "procid")), (Some(Level::Info), None, Some("sshd"), Some("812")));

        let l = one("<3>Failed to start unit");
        assert_eq!((l.level, l.flavor, l.message.as_deref()), (Some(Level::Error), Some("sd-daemon"), Some("Failed to start unit")));
        assert_eq!(one("<4>disk nearly full").level, Some(Level::Warn));
        assert_eq!(one("<7>verbose detail").level, Some(Level::Debug));

        for text in ["<html><body>", "<999>nope", "<12>no header here", "<>empty"] {
            let l = one(text);
            assert_eq!((l.format, l.level), (Format::Text, None), "{text}");
        }
    }

    // ───── Plain text ─────

    #[test]
    fn dotnet_console_joins_header_and_message() {
        let lines = feed(&[
            "2026-12-18T21:37:02.587755585Z warn: Microsoft.AspNetCore.DataProtection.Repositories.FileSystemXmlRepository[60]",
            "2026-12-18T21:37:02.587773748Z       Storing keys in a directory '/home/app/.aspnet/DataProtection-Keys' that may not be persisted.",
            "2026-12-18T21:37:02.679896728Z info: Aspire.Dashboard.DashboardWebApplication[0]",
            "2026-12-18T21:37:02.679897411Z       Aspire Dashboard",
            "2026-12-18T21:37:02.679898082Z       ",
            "2026-12-18T21:37:02.679898728Z             - Dashboard:  http://localhost:18888",
            "2026-12-18T21:37:02.679902055Z info: Microsoft.Hosting.Lifetime[0] Application started.",
        ]);
        assert_eq!(lines.len(), 5);
        let warn = &lines[0];
        assert_eq!((warn.level, warn.flavor), (Some(Level::Warn), Some(".NET")));
        assert_eq!(warn.message.as_deref(), Some("Storing keys in a directory '/home/app/.aspnet/DataProtection-Keys' that may not be persisted."));
        assert!(warn.text.starts_with("warn: ") && warn.text.contains('\n'));
        assert_eq!(field(warn, "category"), Some("Microsoft.AspNetCore.DataProtection.Repositories.FileSystemXmlRepository"));
        assert_eq!(field(warn, "eventId"), Some("60"));
        assert_eq!(lines[1].message.as_deref(), Some("Aspire Dashboard"));
        assert!(lines[2].cont && lines[3].cont, "the rest of the body continues the entry");
        assert_eq!(lines[4].message.as_deref(), Some("Application started."), "single-line formatter");
        assert_eq!(lines[4].timestamp.as_deref(), Some("2026-12-18T21:37:02.679902055Z"));

        // winston writes `info: message` too, which isn't a .NET header.
        let l = one("info: Server started on port 3000");
        assert_eq!((l.level, l.flavor, l.message), (Some(Level::Info), None, None));
    }

    #[test]
    fn held_header_goes_out_on_the_second_tick() {
        let mut stream = LogStream::default();
        let mut out = Vec::new();
        stream.push("stdout", "fail: Shop.Checkout[7]", &mut out);
        stream.tick(&mut out);
        assert!(out.is_empty(), "the body line may still be on its way");
        stream.tick(&mut out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].level, out[0].message.as_deref()), (Some(Level::Error), None));
        stream.push("stdout", "      Payment declined", &mut out);
        assert!(out[1].cont);
    }

    #[test]
    fn plain_text_levels() {
        let cases: &[(&str, Option<Level>, Option<&str>)] = &[
            ("ERROR:root:payment failed", Some(Level::Error), Some("Python")),
            ("WARNING:urllib3.connectionpool:Retrying", Some(Level::Warn), Some("Python")),
            ("INFO:     Uvicorn running on http://0.0.0.0:8000", Some(Level::Info), None),
            ("2026/12/18 10:00:00 [error] 29#29: *1 open() \"/usr/share/nginx/html/nope\" failed", Some(Level::Error), Some("nginx")),
            ("2026/12/18 10:00:00 [notice] 1#1: using the \"epoll\" event method", Some(Level::Info), Some("nginx")),
            ("E1218 10:00:00.123456       1 controller.go:42] sync failed", Some(Level::Error), Some("glog")),
            ("I1218 10:00:00.123456       1 main.go:10] starting", Some(Level::Info), Some("glog")),
            ("panic: runtime error: index out of range [3] with length 2", Some(Level::Fatal), Some("Go")),
            ("Unhandled exception. System.InvalidOperationException: boom", Some(Level::Fatal), Some(".NET")),
            ("2026-12-18 21:36:42.039 UTC [1] LOG:  database system is ready to accept connections", Some(Level::Info), None),
            ("2026-12-18 21:36:42.039 UTC [60] ERROR:  relation \"nope\" does not exist at character 15", Some(Level::Error), None),
            ("2026-12-18 21:36:42.039 UTC [60] FATAL:  password authentication failed", Some(Level::Fatal), None),
            ("1:M 18 Dec 2026 21:36:40.163 # WARNING: Redis does not require authentication", Some(Level::Warn), Some("Redis")),
            ("1:M 18 Dec 2026 21:36:40.163 * Ready to accept connections tcp", Some(Level::Info), Some("Redis")),
            ("[10:00:00 INF] Request finished in 12ms", Some(Level::Info), None),
            ("[10:00:00 ERR] Request failed", Some(Level::Error), None),
            ("2026-12-18T10:00:00.123Z  INFO 1 --- [main] c.e.shop.ShopApplication : Started", Some(Level::Info), None),
            ("10:00:00.123 [main] ERROR com.example.App - boom", Some(Level::Error), None),
            ("[2026-12-18 10:00:00] production.ERROR: Undefined index", Some(Level::Error), None),
            ("2026-12-18T10:00:00.000000Z 0 [Warning] [MY-011068] [Server] deprecated", Some(Level::Warn), None),
            ("WARN Disk usage above 90%", Some(Level::Warn), None),
            ("[ERROR] Could not connect", Some(Level::Error), None),
            ("Error: listen EADDRINUSE: address already in use :::3000", Some(Level::Error), None),
            ("<ERROR> something", Some(Level::Error), None),
            ("Retrying request level=warn attempt=2 of 3 total", Some(Level::Warn), None),
            ("Traceback (most recent call last):", Some(Level::Error), Some("Python")),
        ];
        for (text, level, flavor) in cases {
            let l = one(text);
            assert_eq!((l.level, l.flavor), (*level, *flavor), "{text}");
            assert_eq!((l.format, l.message.as_deref()), (Format::Text, None), "{text}");
        }
    }

    #[test]
    fn a_level_word_in_a_sentence_is_not_a_level() {
        for text in [
            "Connected to error-tracking service",
            "2026-12-18 10:00:00 user error happened while saving",
            "The ERROR count is 0",
            "job 3000: sent order confirmation #4000 in 86 ms",
            "172.22.0.2 - - [18/Dec/2026:23:11:54 +0000] \"GET /error HTTP/1.1\" 404 153 \"-\" \"Wget\" \"-\"",
            "2026-12-18T23:16:51.231Z GET /errors 500 21ms",
            "error connecting to the database",
            "Information about the build follows",
            "err on the side of caution",
            "PostgreSQL init process complete; ready for start up.",
            "",
        ] {
            assert_eq!(one(text).level, None, "{text}");
        }
    }

    // ───── Continuations ─────

    #[test]
    fn java_stack_traces_join_their_error() {
        let lines = feed(&[
            "2026-12-18T10:00:00.000Z 10:00:00.000 [http-1] ERROR c.e.OrderController - Request failed",
            "2026-12-18T10:00:00.001Z java.lang.IllegalStateException: Cart is empty",
            "2026-12-18T10:00:00.001Z \tat com.example.Cart.checkout(Cart.java:42)",
            "2026-12-18T10:00:00.001Z \tat com.example.OrderController.place(OrderController.java:17)",
            "2026-12-18T10:00:00.001Z Caused by: java.sql.SQLException: timeout",
            "2026-12-18T10:00:00.001Z \t... 23 more",
            "2026-12-18T10:00:01.000Z 10:00:01.000 [http-2] INFO c.e.OrderController - Next request",
        ]);
        let cont: Vec<bool> = lines.iter().map(|l| l.cont).collect();
        assert_eq!(cont, [false, true, true, true, true, true, false]);
        assert_eq!(lines[0].level, Some(Level::Error));
    }

    #[test]
    fn exception_headers_only_join_warnings_and_errors() {
        let lines = feed(&["INFO Starting", "System.InvalidOperationException: thrown on purpose", "   at Program.<Main>$(String[] args)"]);
        assert_eq!(lines.iter().map(|l| l.cont).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn dotnet_exceptions_stay_in_their_entry() {
        let lines = feed(&[
            "fail: Microsoft.AspNetCore.Server.Kestrel[13]",
            "      Connection id \"0HN\", Request id \"0HN:1\": An unhandled exception was thrown by the application.",
            "      System.InvalidOperationException: boom",
            "         at Shop.Api.CartEndpoints.Checkout() in /src/Cart.cs:line 12",
            "         --- End of inner exception stack trace ---",
            "info: Microsoft.Hosting.Lifetime[0]",
        ]);
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0].level, Some(Level::Error));
        assert!(lines[1].cont && lines[2].cont && lines[3].cont);
        assert!(!lines[4].cont);
    }

    #[test]
    fn python_tracebacks() {
        let lines = feed(&[
            "2026-12-18T10:00:00.000Z ERROR:app:checkout failed",
            "2026-12-18T10:00:00.001Z Traceback (most recent call last):",
            "2026-12-18T10:00:00.001Z   File \"/app/worker.py\", line 12, in <module>",
            "2026-12-18T10:00:00.001Z     process(order)",
            "2026-12-18T10:00:00.001Z KeyError: 'sku'",
            "2026-12-18T10:00:00.001Z ",
            "2026-12-18T10:00:00.001Z During handling of the above exception, another exception occurred:",
            "2026-12-18T10:00:00.001Z ",
            "2026-12-18T10:00:00.001Z Traceback (most recent call last):",
            "2026-12-18T10:00:00.001Z   File \"/app/worker.py\", line 14, in <module>",
            "2026-12-18T10:00:00.001Z ValueError: bad order",
            "2026-12-18T10:00:00.002Z job 3001: sent order confirmation",
        ]);
        assert_eq!(lines.iter().filter(|l| !l.cont).count(), 2);
        assert!(!lines.last().unwrap().cont);

        // An uncaught traceback long after the last line starts its own entry, as an error.
        let lines = feed(&[
            "2026-12-18T10:00:00.000Z job 1 done",
            "2026-12-18T10:00:09.000Z Traceback (most recent call last):",
            "2026-12-18T10:00:09.000Z   File \"/app/worker.py\", line 3, in <module>",
            "2026-12-18T10:00:09.000Z RuntimeError: lost connection",
        ]);
        assert_eq!(lines.iter().map(|l| l.cont).collect::<Vec<_>>(), [false, false, true, true]);
        assert_eq!(lines[1].level, Some(Level::Error));

        // Even right after an info line, a traceback is a crash, not part of that line.
        let lines = feed(&[
            "2026-12-18T10:00:00.000Z INFO:app:job 1 done",
            "2026-12-18T10:00:00.001Z Traceback (most recent call last):",
            "2026-12-18T10:00:00.001Z   File \"/app/worker.py\", line 3, in <module>",
            "2026-12-18T10:00:00.001Z RuntimeError: lost connection",
        ]);
        assert_eq!(lines.iter().map(|l| l.cont).collect::<Vec<_>>(), [false, false, true, true]);
        assert_eq!(lines[1].level, Some(Level::Error));
    }

    #[test]
    fn go_panics() {
        let lines = feed(&[
            "panic: runtime error: invalid memory address or nil pointer dereference",
            "[signal SIGSEGV: segmentation violation code=0x1 addr=0x0 pc=0x47f1a5]",
            "",
            "goroutine 1 [running]:",
            "main.(*Server).handle(0x0, {0x4c1b60?, 0xc000012345?})",
            "\t/app/main.go:42 +0x25",
            "main.main()",
            "\t/app/main.go:12 +0x1d",
            "exit status 2",
        ]);
        assert_eq!(lines[0].level, Some(Level::Fatal));
        assert!(lines[1..].iter().all(|l| l.cont));
    }

    #[test]
    fn postgres_details_follow_their_error() {
        let lines = feed(&[
            "2026-12-18T10:00:00.000Z 2026-12-18 10:00:00.000 UTC [60] ERROR:  relation \"nope\" does not exist at character 15",
            "2026-12-18T10:00:00.000Z 2026-12-18 10:00:00.000 UTC [60] STATEMENT:  select * from nope",
        ]);
        assert_eq!(lines.iter().map(|l| l.cont).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn the_first_line_never_continues() {
        assert!(!one("    at Object.<anonymous> (/app/index.js:3:9)").cont);
    }

    /// Captured from `wslc logs --timestamps` on WSL Containers 3.1.0.
    #[test]
    fn a_real_mixed_stream() {
        let lines = feed(&[
            "2026-12-18T23:37:12.453459393Z \u{1b}[32minfo\u{1b}[0m: \u{1b}[1mready\u{1b}[0m on port 8080",
            r#"2026-12-18T23:37:12.453542691Z {"level":30,"time":1734540000000,"pid":7,"hostname":"api","msg":"server listening","port":8080}"#,
            r#"2026-12-18T23:37:12.453547812Z {"@t":"2026-12-18T10:00:00Z","@mt":"User {UserId} signed in","@l":"Warning","UserId":42}"#,
            r#"2026-12-18T23:37:12.453549082Z time="2026-12-18T10:00:00Z" level=error msg="dial tcp: connection refused" addr=db:5432"#,
            "2026-12-18T23:37:12.453550028Z <3>Failed to start unit",
            "2026-12-18T23:37:12.453550886Z fail: Shop.Checkout[7]",
            "2026-12-18T23:37:12.453551582Z       Payment declined for order 7",
            "2026-12-18T23:37:12.453552242Z       System.InvalidOperationException: card expired",
            "2026-12-18T23:37:12.453552876Z          at Shop.Checkout.Pay() in /src/Checkout.cs:line 42",
            "2026-12-18T23:37:12.453553536Z ERROR:root:checkout failed",
            "2026-12-18T23:37:12.453554168Z Traceback (most recent call last):",
            "2026-12-18T23:37:12.453554793Z   File \"/app/worker.py\", line 12, in <module>",
            "2026-12-18T23:37:12.453555598Z KeyError: 'sku'",
            "2026-12-18T23:37:12.453556246Z plain line with the word error in it",
        ]);
        let summary: Vec<_> = lines.iter().map(|l| (l.cont, l.level, l.format, l.message.as_deref())).collect();
        assert_eq!(
            summary,
            [
                (false, Some(Level::Info), Format::Text, None),
                (false, Some(Level::Info), Format::Json, Some("server listening")),
                (false, Some(Level::Warn), Format::Json, Some("User 42 signed in")),
                (false, Some(Level::Error), Format::Logfmt, Some("dial tcp: connection refused")),
                (false, Some(Level::Error), Format::Syslog, Some("Failed to start unit")),
                (false, Some(Level::Error), Format::Text, Some("Payment declined for order 7")),
                (true, None, Format::Text, None),
                (true, None, Format::Text, None),
                (false, Some(Level::Error), Format::Text, None),
                (true, None, Format::Text, None),
                (true, None, Format::Text, None),
                (true, None, Format::Text, None),
                (false, None, Format::Text, None),
            ]
        );
        assert_eq!(lines[0].text, "info: ready on port 8080");
        assert_eq!(lines[0].styles.len(), 2);
    }

    // ───── ANSI ─────

    #[test]
    fn ansi_colors_become_style_runs() {
        let (text, runs) = decode_ansi("\u{1b}[32minfo\u{1b}[39m: \u{1b}[1;31mfailed\u{1b}[0m done\r");
        assert_eq!(text, "info: failed done");
        assert_eq!(
            runs,
            [
                StyleRun { s: 0, e: 4, fg: Some(Color::Index(2)), bg: None, a: 0 },
                StyleRun { s: 6, e: 12, fg: Some(Color::Index(1)), bg: None, a: BOLD },
            ]
        );

        let (text, runs) = decode_ansi("\u{1b}[38;5;208mA\u{1b}[48;2;10;20;30mB\u{1b}[38:2::1:2:3mC\u{1b}[22;39;49m\u{1b}[94;100mD\u{1b}[m");
        assert_eq!(text, "ABCD");
        assert_eq!(runs[0].fg, Some(Color::Index(208)));
        assert_eq!((runs[1].fg, runs[1].bg), (Some(Color::Index(208)), Some(Color::Rgb(10, 20, 30))));
        assert_eq!(runs[2].fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!((runs[3].fg, runs[3].bg), (Some(Color::Index(12)), Some(Color::Index(8))));

        let (_, runs) = decode_ansi("\u{1b}[2;3;4;7;9mx\u{1b}[23;24;27;29my\u{1b}[0m");
        assert_eq!((runs[0].a, runs[1].a), (DIM | ITALIC | UNDERLINE | INVERSE | STRIKE, DIM));
    }

    #[test]
    fn ansi_offsets_count_utf16_and_drop_other_sequences() {
        let (text, runs) = decode_ansi("🚢 \u{1b}[31mré\u{1b}[0m\u{1b}[2K\u{1b}]8;;https://example.com\u{7}link\u{1b}]8;;\u{1b}\\ \u{1b}(B\u{8}ok");
        assert_eq!(text, "🚢 rélink ok");
        assert_eq!((runs[0].s, runs[0].e), (3, 5));
        assert_eq!(decode_ansi("plain").1, []);
    }

    #[test]
    fn payload_leaves_out_what_a_line_does_not_have() {
        let json = serde_json::to_value(one("2026-12-18T10:00:00.000000001Z hello")).unwrap();
        assert_eq!(json, serde_json::json!({ "stream": "stdout", "timestamp": "2026-12-18T10:00:00.000000001Z", "text": "hello" }));
        let json = serde_json::to_value(one("\u{1b}[31m{\"level\":\"error\",\"msg\":\"x\",\"k\":1}\u{1b}[0m")).unwrap();
        assert_eq!(json["format"], "json");
        assert_eq!(json["level"], "error");
        assert_eq!(json["fields"], serde_json::json!([["k", "1"]]));
        assert_eq!(json["styles"], serde_json::json!([{ "s": 0, "e": 33, "fg": 1 }]));
        assert_eq!(serde_json::to_value(Color::Rgb(255, 0, 16)).unwrap(), "#ff0010");
        // An engine line that is only a timestamp is an empty line, not a timestamp.
        assert_eq!(one("2026-12-18T10:00:00.000000001Z").text, "");
    }
}
