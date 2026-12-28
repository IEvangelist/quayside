//! The query language's words: tokens with their place in the query, and the parser that turns them
//! into an expression. `src/lib/logquery.ts` splits a query into the same tokens for the field's
//! highlighting and suggestions; `tokens.json` holds the cases both sides are tested against.
//!
//! Places are counted in UTF-16 code units, as the UI's strings index them.

use serde::Serialize;

/// The longest query, in characters.
pub const MAX_CHARS: usize = 2000;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A bare word, matched anywhere in an entry.
    Word,
    /// A quoted phrase.
    Phrase,
    /// The name before an operator.
    Field,
    Op,
    /// What follows an operator, maybe empty.
    Value,
    /// `-` before a term or a group.
    Not,
    Or,
    And,
    Open,
    Close,
    /// `@-15m`, `@-1h..-30m`.
    Time,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub at: u32,
    pub len: u32,
    /// What it says: a phrase or quoted value without its quotes and escapes.
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quoted: bool,
    /// A quote that never closes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
}

/// What's wrong with a query, and where, so the field can underline it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct QueryError {
    pub message: String,
    pub at: u32,
    pub len: u32,
}

impl QueryError {
    pub fn new(message: impl Into<String>, at: u32, len: u32) -> Self {
        Self { message: message.into(), at, len }
    }

    fn at(message: impl Into<String>, token: &Token) -> Self {
        Self::new(message, token.at, token.len.max(1))
    }
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `:` the field holds the value.
    Has,
    /// `=` the field is the value.
    Is,
    /// `!=`
    IsNot,
    /// `~` a regular expression.
    Like,
    /// `!~`
    NotLike,
    Gt,
    Ge,
    Lt,
    Le,
}

impl Op {
    fn parse(text: &str) -> Option<Op> {
        Some(match text {
            ":" => Op::Has,
            "=" => Op::Is,
            "!=" => Op::IsNot,
            "~" => Op::Like,
            "!~" => Op::NotLike,
            ">" => Op::Gt,
            ">=" => Op::Ge,
            "<" => Op::Lt,
            "<=" => Op::Le,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Op::Has => ":",
            Op::Is => "=",
            Op::IsNot => "!=",
            Op::Like => "~",
            Op::NotLike => "!~",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::Lt => "<",
            Op::Le => "<=",
        }
    }

    pub fn compares(self) -> bool {
        matches!(self, Op::Gt | Op::Ge | Op::Lt | Op::Le)
    }
}

/// A query, parsed. Terms keep where they were written, for errors found while compiling.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    Text { text: String, at: u32, len: u32 },
    Field { field: String, op: Op, value: String, quoted: bool, at: u32, len: u32, value_at: u32, value_len: u32 },
    Time { text: String, at: u32, len: u32 },
}

// ───────────── Lexer ─────────────

struct Chars {
    chars: Vec<char>,
    /// Where each char starts, in UTF-16 units, with the total at the end.
    at: Vec<u32>,
}

impl Chars {
    fn new(input: &str) -> Self {
        let chars: Vec<char> = input.chars().collect();
        let mut at = Vec::with_capacity(chars.len() + 1);
        let mut pos = 0u32;
        for c in &chars {
            at.push(pos);
            pos += c.len_utf16() as u32;
        }
        at.push(pos);
        Self { chars, at }
    }

    fn get(&self, i: usize) -> Option<char> {
        self.chars.get(i).copied()
    }

    fn text(&self, from: usize, to: usize) -> String {
        self.chars[from..to].iter().collect()
    }

    fn token(&self, kind: Kind, from: usize, to: usize, text: String) -> Token {
        Token { kind, at: self.at[from], len: self.at[to] - self.at[from], text, quoted: false, open: false }
    }

    /// Where a term that starts at `from` ends: at whitespace, or at a `)` that closes nothing in it.
    fn term_end(&self, from: usize) -> usize {
        let mut depth = 0u32;
        let mut i = from;
        while let Some(c) = self.get(i) {
            if c.is_whitespace() {
                break;
            }
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            i += 1;
        }
        i
    }

    /// A quoted string from the `"` at `from`: its text without escapes, where it ends, and whether it closed.
    fn quoted(&self, from: usize) -> (String, usize, bool) {
        let mut text = String::new();
        let mut i = from + 1;
        while let Some(c) = self.get(i) {
            if c == '\\' && matches!(self.get(i + 1), Some('"' | '\\')) {
                text.push(self.chars[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                return (text, i + 1, true);
            }
            text.push(c);
            i += 1;
        }
        (text, i, false)
    }

    /// The operator at `i`, and how many chars it takes.
    fn op(&self, i: usize) -> Option<(&'static str, usize)> {
        let two = match (self.get(i), self.get(i + 1)) {
            (Some('>'), Some('=')) => Some(">="),
            (Some('<'), Some('=')) => Some("<="),
            (Some('!'), Some('=')) => Some("!="),
            (Some('!'), Some('~')) => Some("!~"),
            _ => None,
        };
        if let Some(op) = two {
            return Some((op, 2));
        }
        let one = match self.get(i)? {
            ':' => ":",
            '=' => "=",
            '~' => "~",
            '>' => ">",
            '<' => "<",
            _ => return None,
        };
        Some((one, 1))
    }

    fn starts_with(&self, i: usize, text: &str) -> bool {
        text.chars().enumerate().all(|(n, c)| self.get(i + n) == Some(c))
    }
}

pub fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '_' | '@' | '$')
}

pub fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '@' | '$' | '/')
}

/// Splits a query into tokens. Never fails: an unclosed quote is a token marked `open`, and the
/// parser says what's wrong.
pub fn lex(input: &str) -> Vec<Token> {
    let s = Chars::new(input);
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = s.get(i) {
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                out.push(s.token(Kind::Open, i, i + 1, "(".into()));
                i += 1;
            }
            ')' => {
                out.push(s.token(Kind::Close, i, i + 1, ")".into()));
                i += 1;
            }
            '-' if s.get(i + 1).is_some_and(|n| !n.is_whitespace() && n != '-' && n != ')') => {
                out.push(s.token(Kind::Not, i, i + 1, "-".into()));
                i += 1;
            }
            '"' => {
                let (text, end, closed) = s.quoted(i);
                // A quoted name before an operator is a field with spaces in its name.
                if closed && let Some((op, width)) = s.op(end) {
                    let mut field = s.token(Kind::Field, i, end, text);
                    field.quoted = true;
                    out.push(field);
                    out.push(s.token(Kind::Op, end, end + width, op.into()));
                    i = value(&s, end + width, &mut out);
                    continue;
                }
                let mut phrase = s.token(Kind::Phrase, i, end, text);
                phrase.quoted = true;
                phrase.open = !closed;
                out.push(phrase);
                i = end;
            }
            '@' if s.get(i + 1).is_some_and(|n| matches!(n, '-' | '+') || n.is_ascii_digit()) => {
                let end = s.term_end(i);
                out.push(s.token(Kind::Time, i, end, s.text(i, end)));
                i = end;
            }
            _ => i = term(&s, i, &mut out),
        }
    }
    out
}

/// A field and its operator and value, or a word.
fn term(s: &Chars, from: usize, out: &mut Vec<Token>) -> usize {
    let mut name_end = from;
    if s.get(from).is_some_and(is_name_start) {
        name_end += 1;
        while s.get(name_end).is_some_and(is_name_char) {
            name_end += 1;
        }
    }
    if name_end > from
        && let Some((op, width)) = s.op(name_end)
    {
        let after = name_end + width;
        // `http://…` and `C:\…` are words, not fields.
        let path = op == ":" && (s.starts_with(after, "//") || s.get(after) == Some('\\'));
        if !path {
            out.push(s.token(Kind::Field, from, name_end, s.text(from, name_end)));
            out.push(s.token(Kind::Op, name_end, after, op.into()));
            return value(s, after, out);
        }
    }
    let end = s.term_end(from);
    let text = s.text(from, end);
    let kind = match text.as_str() {
        "OR" => Kind::Or,
        "AND" => Kind::And,
        _ => Kind::Word,
    };
    out.push(s.token(kind, from, end, text));
    end
}

/// The value after an operator: quoted, or up to the end of the term. Empty when nothing follows.
fn value(s: &Chars, from: usize, out: &mut Vec<Token>) -> usize {
    if s.get(from) == Some('"') {
        let (text, end, closed) = s.quoted(from);
        let mut token = s.token(Kind::Value, from, end, text);
        token.quoted = true;
        token.open = !closed;
        out.push(token);
        return end;
    }
    let end = s.term_end(from);
    out.push(s.token(Kind::Value, from, end, s.text(from, end)));
    end
}

// ───────────── Parser ─────────────

struct Parser<'a> {
    tokens: &'a [Token],
    i: usize,
    /// Where the query ends, for errors about something missing at the end.
    end: u32,
}

/// Parses a query. An empty one (only whitespace) is `None`: everything matches.
pub fn parse(input: &str) -> Result<Option<Expr>, QueryError> {
    let end = input.encode_utf16().count() as u32;
    if input.chars().count() > MAX_CHARS {
        return Err(QueryError::new("A query can be up to 2,000 characters.", 0, end));
    }
    let tokens = lex(input);
    if tokens.is_empty() {
        return Ok(None);
    }
    let mut p = Parser { tokens: &tokens, i: 0, end };
    let expr = p.any()?;
    if let Some(t) = p.peek() {
        // `any` stops only at a `)` it didn't open.
        return Err(QueryError::at("This ) has no ( before it.", t));
    }
    Ok(Some(expr))
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.i)
    }

    fn next(&mut self) -> Option<&Token> {
        let t = self.tokens.get(self.i);
        self.i += 1;
        t
    }

    fn any(&mut self) -> Result<Expr, QueryError> {
        let mut sides = vec![self.all()?];
        while let Some(t) = self.peek().filter(|t| t.kind == Kind::Or) {
            let or = t.clone();
            self.i += 1;
            match self.peek() {
                None | Some(Token { kind: Kind::Or | Kind::Close, .. }) => return Err(QueryError::at("OR needs something on each side.", &or)),
                _ => sides.push(self.all()?),
            }
        }
        Ok(if sides.len() == 1 { sides.remove(0) } else { Expr::Any(sides) })
    }

    fn all(&mut self) -> Result<Expr, QueryError> {
        let mut terms = Vec::new();
        while let Some(t) = self.peek() {
            match t.kind {
                Kind::Or | Kind::Close => break,
                Kind::And => {
                    let and = t.clone();
                    self.i += 1;
                    if terms.is_empty() || matches!(self.peek(), None | Some(Token { kind: Kind::Or | Kind::Close | Kind::And, .. })) {
                        return Err(QueryError::at("AND needs something on each side.", &and));
                    }
                }
                _ => terms.push(self.unary()?),
            }
        }
        match terms.len() {
            0 => Err(match self.peek() {
                Some(t) if t.kind == Kind::Close => QueryError::at("This ) has no ( before it.", t),
                Some(t) => QueryError::at(format!("{} needs something on each side.", t.text), t),
                None => QueryError::new("Something is missing at the end.", self.end, 0),
            }),
            1 => Ok(terms.remove(0)),
            _ => Ok(Expr::All(terms)),
        }
    }

    fn unary(&mut self) -> Result<Expr, QueryError> {
        let Some(t) = self.peek().cloned() else { return Err(QueryError::new("Something is missing at the end.", self.end, 0)) };
        if t.kind == Kind::Not {
            self.i += 1;
            return match self.peek() {
                None | Some(Token { kind: Kind::Or | Kind::And | Kind::Close, .. }) => Err(QueryError::at("Put a word or a field after -.", &t)),
                _ => Ok(Expr::Not(Box::new(self.unary()?))),
            };
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Expr, QueryError> {
        let Some(t) = self.next().cloned() else { return Err(QueryError::new("Something is missing at the end.", self.end, 0)) };
        match t.kind {
            Kind::Open => {
                match self.peek() {
                    None => return Err(QueryError::at("Add a ) to close this group.", &t)),
                    Some(n) if n.kind == Kind::Close => return Err(QueryError::new("Put something between ( and ).", t.at, 2)),
                    _ => {}
                }
                let inner = self.any()?;
                match self.next() {
                    Some(Token { kind: Kind::Close, .. }) => Ok(inner),
                    _ => Err(QueryError::at("Add a ) to close this group.", &t)),
                }
            }
            Kind::Word => Ok(Expr::Text { text: t.text.clone(), at: t.at, len: t.len }),
            Kind::Phrase => {
                if t.open {
                    return Err(QueryError::at("Add a \" to close this phrase.", &t));
                }
                if t.text.trim().is_empty() {
                    return Err(QueryError::at("Put words between the quotes.", &t));
                }
                Ok(Expr::Text { text: t.text.clone(), at: t.at, len: t.len })
            }
            Kind::Field => {
                let op = self.next().cloned();
                let value = self.next().cloned();
                let (Some(op), Some(value)) = (op, value) else { return Err(QueryError::at("Add an operator and a value.", &t)) };
                if value.open {
                    return Err(QueryError::at("Add a \" to close this value.", &value));
                }
                if value.text.is_empty() && !value.quoted {
                    let name = if t.quoted { format!("\"{}\"", t.text) } else { t.text.clone() };
                    return Err(QueryError::new(format!("Add a value after {name}{}.", op.text), op.at, op.len));
                }
                Ok(Expr::Field {
                    field: t.text.clone(),
                    op: Op::parse(&op.text).unwrap_or(Op::Has),
                    value: value.text.clone(),
                    quoted: value.quoted,
                    at: t.at,
                    len: value.at + value.len - t.at,
                    value_at: value.at,
                    value_len: value.len,
                })
            }
            Kind::Time => Ok(Expr::Time { text: t.text.clone(), at: t.at, len: t.len }),
            Kind::Close => Err(QueryError::at("This ) has no ( before it.", &t)),
            Kind::Or | Kind::And => Err(QueryError::at(format!("{} needs something on each side.", t.text), &t)),
            Kind::Not | Kind::Op | Kind::Value => Err(QueryError::at("Something is out of place here.", &t)),
        }
    }
}

/// How long ago a time range starts and ends, in milliseconds: `@-15m` is (15 minutes, None),
/// `@-1h..-30m` is (1 hour, Some(30 minutes)). The start is always the earlier one.
pub fn time_range(text: &str) -> Option<(i64, Option<i64>)> {
    let body = text.strip_prefix('@')?;
    let (from, to) = match body.split_once("..") {
        Some((a, b)) => (a, Some(b)),
        None => (body, None),
    };
    let from = ago(from)?;
    let to = match to {
        Some(t) => Some(ago(t)?),
        None => None,
    };
    Some(match to {
        Some(t) if t > from => (t, Some(from)),
        other => (from, other),
    })
}

/// `-15m`, `15m`, `1h30m` or `now` as milliseconds ago. A bare number is minutes.
fn ago(part: &str) -> Option<i64> {
    let part = part.trim();
    if part.eq_ignore_ascii_case("now") {
        return Some(0);
    }
    let part = part.strip_prefix('-').unwrap_or(part);
    if part.is_empty() {
        return None;
    }
    let mut total: i64 = 0;
    let mut number: Option<i64> = None;
    for c in part.chars() {
        if let Some(d) = c.to_digit(10) {
            number = Some(number.unwrap_or(0).checked_mul(10)?.checked_add(i64::from(d))?);
            continue;
        }
        let unit: i64 = match c {
            's' => 1_000,
            'm' => 60_000,
            'h' => 3_600_000,
            'd' => 86_400_000,
            'w' => 7 * 86_400_000,
            _ => return None,
        };
        total = total.checked_add(number.take()?.checked_mul(unit)?)?;
    }
    if let Some(n) = number {
        total = total.checked_add(n.checked_mul(60_000)?)?;
    }
    (total <= 366 * 86_400_000).then_some(total)
}
