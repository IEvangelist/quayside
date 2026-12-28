//! Queries compiled to predicates over entries. A query becomes leaves (one per term) and a
//! boolean tree over them. An entry's leaves are worked out into a bitmask (`hits`), so a stack
//! trace that arrives a line at a time only checks the leaves a continuation line can change,
//! never the whole entry again.

use regex::{Regex, RegexBuilder};

use super::lang::{self, Expr, Op, QueryError};
use crate::engine::logs::{Format, Level, LogLine, level_word};

/// The most terms one query can have: an entry's leaves fit one `u64`.
pub const MAX_TERMS: usize = 64;
const MAX_PATTERN: usize = 500;

/// An entry as a query sees it: its line, the continuation lines folded into it, when it was
/// written and the name of what wrote it (a container, or a service in a merged view).
#[derive(Clone, Copy)]
pub struct EntryRef<'a> {
    pub line: &'a LogLine,
    pub more: &'a [String],
    pub time: Option<i64>,
    pub source: &'a str,
}

// ───────────── Matching text ─────────────

/// Text to find in any case.
#[derive(Clone, Debug)]
pub struct Needle {
    lower: String,
    ascii: bool,
}

impl Needle {
    pub fn new(text: &str) -> Self {
        let ascii = text.is_ascii();
        Self { lower: if ascii { text.to_ascii_lowercase() } else { text.to_lowercase() }, ascii }
    }

    pub fn found_in(&self, hay: &str) -> bool {
        if self.ascii { contains_ascii_ci(hay.as_bytes(), self.lower.as_bytes()) } else { hay.to_lowercase().contains(&self.lower) }
    }

    fn equals(&self, value: &str) -> bool {
        if self.ascii { value.eq_ignore_ascii_case(&self.lower) } else { value.to_lowercase() == self.lower }
    }
}

/// `needle` (lowercase ASCII) in `hay`, ignoring ASCII case. Bytes of other characters never equal
/// an ASCII byte in UTF-8, so this is right for any text.
fn contains_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    let Some((&first, rest)) = needle.split_first() else { return true };
    if hay.len() < needle.len() {
        return false;
    }
    let upper = first.to_ascii_uppercase();
    let last = hay.len() - needle.len();
    let mut i = 0;
    while i <= last {
        let b = hay[i];
        if (b == first || b == upper) && hay[i + 1..i + needle.len()].eq_ignore_ascii_case(rest) {
            return true;
        }
        i += 1;
    }
    false
}

/// A plain number: digits with an optional sign, fraction and exponent. Units and words aren't numbers.
pub fn number(text: &str) -> Option<f64> {
    let t = text.trim();
    let first = *t.as_bytes().first()?;
    if !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.')) {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// `*` matches any run of characters; everything else matches itself, in any case.
#[derive(Clone, Debug)]
pub struct Glob {
    parts: Vec<String>,
    start: bool,
    end: bool,
}

impl Glob {
    fn new(pattern: &str) -> Self {
        let lower = pattern.to_lowercase();
        Self { start: !lower.starts_with('*'), end: !lower.ends_with('*'), parts: lower.split('*').filter(|p| !p.is_empty()).map(str::to_string).collect() }
    }

    fn matches(&self, value: &str) -> bool {
        let value = value.to_lowercase();
        let mut rest = value.as_str();
        for (i, part) in self.parts.iter().enumerate() {
            let last = i + 1 == self.parts.len();
            if i == 0 && self.start {
                let Some(after) = rest.strip_prefix(part.as_str()) else { return false };
                rest = after;
                if last && self.end {
                    return rest.is_empty();
                }
                continue;
            }
            if last && self.end {
                return rest.ends_with(part.as_str());
            }
            match rest.find(part.as_str()) {
                Some(at) => rest = &rest[at + part.len()..],
                None => return false,
            }
        }
        true
    }
}

/// What a field's value has to be.
#[derive(Clone, Debug)]
pub enum Test {
    /// Holds the text, or equals the number when both are numbers.
    Has(Needle, Option<f64>),
    /// Is the text in any case, or equals the number when both are numbers.
    Is(Needle, Option<f64>),
    Glob(Glob),
    Regex(Regex),
    Cmp(Op, f64),
}

impl Test {
    fn matches(&self, value: &str) -> bool {
        match self {
            Test::Has(needle, n) => match (n, number(value)) {
                (Some(a), Some(b)) => *a == b,
                _ => needle.found_in(value),
            },
            Test::Is(needle, n) => match (n, number(value)) {
                (Some(a), Some(b)) => *a == b,
                _ => needle.equals(value.trim()),
            },
            Test::Glob(glob) => glob.matches(value),
            Test::Regex(re) => re.is_match(value),
            Test::Cmp(op, n) => number(value).is_some_and(|v| compare(*op, v.partial_cmp(n))),
        }
    }
}

fn compare(op: Op, order: Option<std::cmp::Ordering>) -> bool {
    use std::cmp::Ordering::*;
    matches!((op, order), (Op::Gt, Some(Greater)) | (Op::Ge, Some(Greater | Equal)) | (Op::Lt, Some(Less)) | (Op::Le, Some(Less | Equal)))
}

// ───────────── Leaves ─────────────

#[derive(Clone, Debug)]
pub enum Name {
    /// The entry's message, or its line when it has none.
    Message,
    /// The raw line, and each continuation line.
    Text,
    Format,
    Field(String),
}

#[derive(Clone, Debug)]
pub enum Leaf {
    /// A word or phrase anywhere: the line, its message, its fields' names and values, its trace.
    Text(Needle),
    /// A field. `name:value` also finds `name:value` written in an entry without that field.
    Field {
        name: Name,
        test: Test,
        fallback: Option<Needle>,
    },
    Level {
        op: Op,
        level: Level,
    },
    /// Written from `from` to `to`, milliseconds since 1970.
    Time {
        from: i64,
        to: i64,
    },
    Stream {
        stderr: bool,
    },
    /// The container or service it came from, or a field of the same name.
    Source {
        test: Test,
        field: String,
    },
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::Json => "json",
        Format::Logfmt => "logfmt",
        Format::Syslog => "syslog",
        Format::Text => "text",
    }
}

/// Runs `test` on every value of the field `name`: the exact dotted name, then in any case, then by
/// its last part. Says whether the entry has the field at all, and whether a value passed.
fn on_field(line: &LogLine, name: &str, mut test: impl FnMut(&str) -> bool) -> (bool, bool) {
    let rounds: [&dyn Fn(&str) -> bool; 3] =
        [&|k: &str| k == name, &|k: &str| k.eq_ignore_ascii_case(name), &|k: &str| k.rsplit('.').next().is_some_and(|last| last.eq_ignore_ascii_case(name))];
    for matches_key in rounds {
        let mut found = false;
        for (k, v) in &line.fields {
            if matches_key(k) {
                found = true;
                if test(v) {
                    return (true, true);
                }
            }
        }
        if found {
            return (true, false);
        }
    }
    (false, false)
}

fn text_hit(needle: &Needle, e: &EntryRef) -> bool {
    let line = e.line;
    needle.found_in(&line.text)
        || line.message.as_deref().is_some_and(|m| needle.found_in(m))
        || line.fields.iter().any(|(k, v)| needle.found_in(k) || needle.found_in(v))
        || e.more.iter().any(|m| needle.found_in(m))
}

impl Leaf {
    fn hit(&self, e: &EntryRef) -> bool {
        match self {
            Leaf::Text(needle) => text_hit(needle, e),
            Leaf::Field { name, test, fallback } => match name {
                Name::Message => test.matches(e.line.message.as_deref().unwrap_or(&e.line.text)),
                Name::Text => test.matches(&e.line.text) || e.more.iter().any(|m| test.matches(m)),
                Name::Format => test.matches(format_name(e.line.format)),
                Name::Field(n) => {
                    let (found, hit) = on_field(e.line, n, |v| test.matches(v));
                    hit || fallback.as_ref().is_some_and(|f| if found { e.more.iter().any(|m| f.found_in(m)) } else { text_hit(f, e) })
                }
            },
            Leaf::Level { op, level } => match (op, e.line.level) {
                (Op::IsNot, l) => l != Some(*level),
                (Op::Has | Op::Is, l) => l == Some(*level),
                (op, Some(l)) => compare(*op, Some(l.cmp(level))),
                (_, None) => false,
            },
            Leaf::Time { from, to } => e.time.is_some_and(|t| t >= *from && t <= *to),
            Leaf::Stream { stderr } => (e.line.stream == "stderr") == *stderr,
            Leaf::Source { test, field } => test.matches(e.source) || on_field(e.line, field, |v| test.matches(v)).1,
        }
    }

    /// Whether a continuation line makes this leaf true.
    fn cont_hit(&self, text: &str) -> bool {
        match self {
            Leaf::Text(needle) => needle.found_in(text),
            Leaf::Field { name: Name::Text, test, .. } => test.matches(text),
            Leaf::Field { name: Name::Field(_), fallback: Some(f), .. } => f.found_in(text),
            _ => false,
        }
    }

    fn grows(&self) -> bool {
        matches!(self, Leaf::Text(_) | Leaf::Field { name: Name::Text, .. } | Leaf::Field { name: Name::Field(_), fallback: Some(_), .. })
    }
}

#[derive(Clone, Debug)]
enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    Leaf(usize),
}

impl Node {
    fn eval(&self, leaf: &impl Fn(usize) -> bool) -> bool {
        match self {
            Node::All(nodes) => nodes.iter().all(|n| n.eval(leaf)),
            Node::Any(nodes) => nodes.iter().any(|n| n.eval(leaf)),
            Node::Not(node) => !node.eval(leaf),
            Node::Leaf(i) => leaf(*i),
        }
    }
}

/// A query ready to run.
#[derive(Clone, Debug)]
pub struct Compiled {
    leaves: Vec<Leaf>,
    tree: Node,
    /// Leaves a continuation line can make true.
    grows: u64,
    has_time: bool,
    /// The query as written.
    pub text: String,
}

impl Compiled {
    /// Every leaf worked out for an entry.
    pub fn hits(&self, e: &EntryRef) -> u64 {
        let mut hits = 0u64;
        for (i, leaf) in self.leaves.iter().enumerate() {
            if leaf.hit(e) {
                hits |= 1 << i;
            }
        }
        hits
    }

    /// The hits once one more continuation line joins the entry.
    pub fn cont_hits(&self, hits: u64, text: &str) -> u64 {
        let mut out = hits;
        let mut left = self.grows & !hits;
        while left != 0 {
            let i = left.trailing_zeros() as usize;
            left &= left - 1;
            if self.leaves[i].cont_hit(text) {
                out |= 1 << i;
            }
        }
        out
    }

    pub fn holds(&self, hits: u64) -> bool {
        self.tree.eval(&|i| hits & (1 << i) != 0)
    }

    /// Whether an entry matches, working out only the leaves it needs.
    pub fn matches(&self, e: &EntryRef) -> bool {
        self.tree.eval(&|i| self.leaves[i].hit(e))
    }

    /// Whether it limits entries by when they were written (`@-15m`).
    pub fn has_time(&self) -> bool {
        self.has_time
    }
}

// ───────────── Compiling ─────────────

/// Compiles a query, with time ranges counted back from `now` (milliseconds since 1970). An empty
/// query is `None`, which matches everything.
pub fn compile(query: &str, now: i64) -> Result<Option<Compiled>, QueryError> {
    let Some(expr) = lang::parse(query)? else { return Ok(None) };
    let mut b = Builder { leaves: Vec::new(), now, has_time: false };
    let tree = b.node(&expr)?;
    let grows = b.leaves.iter().enumerate().filter(|(_, l)| l.grows()).fold(0u64, |m, (i, _)| m | 1 << i);
    Ok(Some(Compiled { leaves: b.leaves, tree, grows, has_time: b.has_time, text: query.trim().to_string() }))
}

struct Builder {
    leaves: Vec<Leaf>,
    now: i64,
    has_time: bool,
}

impl Builder {
    fn leaf(&mut self, leaf: Leaf, at: u32, len: u32) -> Result<Node, QueryError> {
        if self.leaves.len() >= MAX_TERMS {
            return Err(QueryError::new("A query can have up to 64 terms.", at, len));
        }
        self.leaves.push(leaf);
        Ok(Node::Leaf(self.leaves.len() - 1))
    }

    fn node(&mut self, expr: &Expr) -> Result<Node, QueryError> {
        Ok(match expr {
            Expr::All(list) => Node::All(list.iter().map(|e| self.node(e)).collect::<Result<_, _>>()?),
            Expr::Any(list) => Node::Any(list.iter().map(|e| self.node(e)).collect::<Result<_, _>>()?),
            Expr::Not(inner) => Node::Not(Box::new(self.node(inner)?)),
            Expr::Text { text, at, len } => self.leaf(Leaf::Text(Needle::new(text)), *at, *len)?,
            Expr::Time { text, at, len } => {
                let Some((from, to)) = lang::time_range(text) else {
                    return Err(QueryError::new("Write a time range like @-15m, @-2h or @-1h..-30m.", *at, *len));
                };
                self.has_time = true;
                // A range that runs to now stays open, so lines arriving later still match.
                let to = to.filter(|t| *t > 0).map_or(i64::MAX, |t| self.now - t);
                self.leaf(Leaf::Time { from: self.now - from, to }, *at, *len)?
            }
            Expr::Field { field, op, value, quoted, at, len, value_at, value_len } => {
                let value_err = |message: String| QueryError::new(message, *value_at, (*value_len).max(1));
                let whole_err = |message: String| QueryError::new(message, *at, *len);
                let lower = field.to_ascii_lowercase();
                let negate = matches!(op, Op::IsNot | Op::NotLike);
                let leaf = match lower.as_str() {
                    "level" => {
                        if matches!(op, Op::Like | Op::NotLike) {
                            return Err(whole_err("level takes =, :, !=, <, <=, > or >=.".into()));
                        }
                        let Some(level) = level_word(value) else {
                            return Err(value_err("level takes trace, debug, info, warn, error or fatal.".into()));
                        };
                        // `!=` is worked out by the leaf itself, so entries without a level count as "not debug".
                        let leaf = self.leaf(Leaf::Level { op: *op, level }, *at, *len)?;
                        return Ok(leaf);
                    }
                    "stream" => {
                        if !matches!(op, Op::Has | Op::Is | Op::IsNot) {
                            return Err(whole_err("stream takes =, : or !=.".into()));
                        }
                        let stderr = match value.to_ascii_lowercase().as_str() {
                            "stderr" | "err" => true,
                            "stdout" | "out" => false,
                            _ => return Err(value_err("stream is stdout or stderr.".into())),
                        };
                        Leaf::Stream { stderr }
                    }
                    "service" | "source" | "container" => {
                        if op.compares() {
                            return Err(whole_err(format!("{field} is a name, so it takes =, :, !=, ~ or !~.")));
                        }
                        Leaf::Source { test: self.test(field, *op, value, *quoted, &value_err)?, field: lower.clone() }
                    }
                    _ => {
                        let name = match lower.as_str() {
                            "message" | "msg" => Name::Message,
                            "text" | "line" => Name::Text,
                            "format" => Name::Format,
                            _ => Name::Field(field.clone()),
                        };
                        let fallback = (*op == Op::Has && !*quoted && matches!(name, Name::Field(_))).then(|| Needle::new(&format!("{field}:{value}")));
                        Leaf::Field { name, test: self.test(field, *op, value, *quoted, &value_err)?, fallback }
                    }
                };
                let node = self.leaf(leaf, *at, *len)?;
                if negate { Node::Not(Box::new(node)) } else { node }
            }
        })
    }

    fn test(&self, field: &str, op: Op, value: &str, quoted: bool, err: &impl Fn(String) -> QueryError) -> Result<Test, QueryError> {
        Ok(match op {
            Op::Has | Op::Is | Op::IsNot if !quoted && value.contains('*') => Test::Glob(Glob::new(value)),
            Op::Has => Test::Has(Needle::new(value), number(value)),
            Op::Is | Op::IsNot => Test::Is(Needle::new(value), number(value)),
            Op::Like | Op::NotLike => {
                if value.chars().count() > MAX_PATTERN {
                    return Err(err("A regular expression can be up to 500 characters.".into()));
                }
                let built = RegexBuilder::new(value).case_insensitive(true).size_limit(1 << 20).dfa_size_limit(1 << 20).build();
                match built {
                    Ok(re) => Test::Regex(re),
                    Err(regex::Error::CompiledTooBig(_)) => return Err(err("This regular expression is too large.".into())),
                    Err(e) => {
                        let text = e.to_string();
                        let why = text.lines().rev().find_map(|l| l.trim().strip_prefix("error: ")).unwrap_or("it doesn't read as one").to_string();
                        return Err(err(format!("This isn't a regular expression Quayside can read: {why}.")));
                    }
                }
            }
            Op::Gt | Op::Ge | Op::Lt | Op::Le => match number(value) {
                Some(n) => Test::Cmp(op, n),
                None => {
                    let op = op.as_str();
                    return Err(err(format!("Use a number after {field}{op}, like {field}{op}500.")));
                }
            },
        })
    }
}

// ───────────── Times ─────────────

/// An RFC 3339 timestamp, as engines write them with `logs --timestamps`, in milliseconds since
/// 1970. Reads digits in place: this runs once per line.
pub fn time_ms(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let mut n = 0i64;
        for &c in b.get(from..to)? {
            if !c.is_ascii_digit() {
                return None;
            }
            n = n * 10 + i64::from(c - b'0');
        }
        Some(n)
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut i = 19;
    let mut millis = 0i64;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            if i - start < 3 {
                millis = millis * 10 + i64::from(b[i] - b'0');
            }
            i += 1;
        }
        if i == start {
            return None;
        }
        for _ in (i - start).min(3)..3 {
            millis *= 10;
        }
    }
    let offset = match b.get(i) {
        Some(b'Z' | b'z') => 0,
        Some(&sign @ (b'+' | b'-')) if b.get(i + 3) == Some(&b':') => {
            let minutes = num(i + 1, i + 3)? * 60 + num(i + 4, i + 6)?;
            if sign == b'-' { -minutes } else { minutes }
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second - offset * 60) * 1_000 + millis)
}

/// Days since 1970-01-01 for a date in the proleptic Gregorian calendar (Howard Hinnant's).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
