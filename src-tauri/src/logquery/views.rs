//! Log views: the lines an open Logs tab holds, kept here as well, so a query runs where the lines
//! were read instead of in the window. The tab names its view with an id of its own; each follow
//! it starts (a container, a service, a pod's container) feeds the view as a source.
//!
//! Every line gets a sequence number (`seq`) when it passes through. Continuation lines fold into
//! the entry above on their own source and stream, as the window folds them. While the view has a
//! query, each line also says whether its entry matches (`q`); setting a query answers with a
//! bitmap of the entries already held, by sequence number, so the window never sends lines back.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use super::{
    eval::{Compiled, EntryRef, time_ms},
    lang::QueryError,
    outbox::Allowance,
};
use crate::{
    engine::{
        error::{EngineError, EngineResult},
        logs::LogLine,
    },
    locks::LockExt,
};

/// Views kept at once; past this the one left alone longest goes.
const MAX_VIEWS: usize = 24;
/// A view nothing feeds goes after this long untouched.
const IDLE: Duration = Duration::from_secs(300);
/// What a view keeps when nothing has said: the Logs tab's default.
pub const DEFAULT_KEEP: usize = 50_000;
const KEEP_RANGE: (usize, usize) = (1_000, 1_000_000);
/// Continuation lines kept per entry; a runaway trace stops growing here.
const MAX_MORE: usize = 2_000;
/// How far back a continuation line looks for its entry, as the window does.
const LOOKBACK: usize = 400;

/// Which view a follow feeds, and what its source is called there.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FeedSpec {
    /// The view's id, made by the window.
    pub id: String,
    /// The source's id: a container ID, or a pod and container.
    pub source: String,
    /// What `service:` matches: a service's name in an app's logs, a container's on its own.
    pub name: String,
    /// The most entries the view keeps, as the Logs tab does.
    pub keep: u32,
}

/// An entry the view holds. Its line keeps no styles: queries and summaries never read them.
pub struct Entry {
    pub seq: u64,
    pub line: LogLine,
    pub more: Vec<String>,
    more_seq: Vec<u64>,
    pub time: Option<i64>,
    hits: u64,
    pub matched: bool,
}

impl Entry {
    pub fn view<'a>(&'a self, source: &'a str) -> EntryRef<'a> {
        EntryRef { line: &self.line, more: &self.more, time: self.time, source }
    }

    pub fn lines(&self) -> usize {
        1 + self.more.len()
    }
}

pub struct Source {
    id: String,
    pub name: String,
    pub entries: VecDeque<Entry>,
    /// The entry each stream's continuation lines join (stdout, stderr).
    open: [Option<u64>; 2],
}

pub struct View {
    keep: usize,
    next: u64,
    pub sources: Vec<Source>,
    len: usize,
    query: Option<Arc<Compiled>>,
    touched: Instant,
    feeds: usize,
    /// Its tab closed while a follow still fed it; it goes when the last feed does.
    closing: bool,
    /// What its follows may still send the window this tick, between them.
    allowance: Allowance,
}

/// What a query found among the entries a view holds.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Matches {
    /// Set when the query doesn't read; the view keeps the query it had.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<QueryError>,
    /// No query: everything shows.
    pub cleared: bool,
    /// The bitmap covers lines `base` to `through`; later lines carry their own `q`.
    pub base: u64,
    pub through: u64,
    /// One bit per line, from `base`, least significant first, as base64.
    pub bits: String,
    /// Entries and lines that match.
    pub entries: u32,
    pub lines: u32,
    /// Entries and lines held.
    pub total: u32,
    pub total_lines: u32,
    pub took_ms: f64,
}

impl View {
    pub(crate) fn new(keep: usize) -> Self {
        let now = Instant::now();
        Self { keep, next: 1, sources: Vec::new(), len: 0, query: None, touched: now, feeds: 0, closing: false, allowance: Allowance::new(now) }
    }

    pub(crate) fn source(&mut self, id: &str, name: &str) -> usize {
        if let Some(i) = self.sources.iter().position(|s| s.id == id) {
            self.sources[i].name = name.to_string();
            return i;
        }
        self.sources.push(Source { id: id.to_string(), name: name.to_string(), entries: VecDeque::new(), open: [None, None] });
        self.sources.len() - 1
    }

    /// Takes a batch on its way to the window: numbers each line, folds it in, and marks whether
    /// its entry matches the query. A marker for skipped lines passes through untouched.
    pub fn push(&mut self, source: usize, batch: &mut [LogLine]) {
        let View { next, sources, len, query, .. } = self;
        let src = &mut sources[source];
        for line in batch.iter_mut() {
            if line.skipped.is_some() {
                continue;
            }
            let seq = *next;
            *next += 1;
            line.seq = Some(seq);
            let stream = usize::from(line.stream == "stderr");
            if line.cont
                && let Some(open) = src.open[stream]
                && let Some(entry) = src.entries.iter_mut().rev().take(LOOKBACK).find(|e| e.seq == open)
            {
                if entry.more.len() < MAX_MORE {
                    entry.more.push(line.text.clone());
                    entry.more_seq.push(seq);
                }
                if let Some(q) = query.as_deref() {
                    entry.hits = q.cont_hits(entry.hits, &line.text);
                    entry.matched = q.holds(entry.hits);
                    line.q = Some(entry.matched);
                }
                continue;
            }
            let kept = LogLine { styles: Vec::new(), seq: None, q: None, cont: false, ..line.clone() };
            let mut entry =
                Entry { seq, time: kept.timestamp.as_deref().and_then(time_ms), line: kept, more: Vec::new(), more_seq: Vec::new(), hits: 0, matched: true };
            if let Some(q) = query.as_deref() {
                entry.hits = q.hits(&entry.view(&src.name));
                entry.matched = q.holds(entry.hits);
                line.q = Some(entry.matched);
            }
            src.entries.push_back(entry);
            src.open[stream] = Some(seq);
            *len += 1;
        }
        self.trim();
        self.touched = Instant::now();
    }

    /// Drops the oldest entries, across sources, past what the view keeps.
    fn trim(&mut self) {
        while self.len > self.keep {
            let oldest = self.sources.iter().enumerate().filter_map(|(i, s)| s.entries.front().map(|e| (e.seq, i))).min();
            let Some((_, i)) = oldest else { break };
            let src = &mut self.sources[i];
            if let Some(gone) = src.entries.pop_front() {
                for open in &mut src.open {
                    if *open == Some(gone.seq) {
                        *open = None;
                    }
                }
                self.len -= 1;
            }
        }
    }

    /// Sets the view's query (`None` shows everything) and says what matches among what it holds.
    pub fn set_query(&mut self, query: Option<Arc<Compiled>>) -> Matches {
        let started = Instant::now();
        self.query = query.clone();
        self.touched = Instant::now();
        let through = self.next - 1;
        let base = self.sources.iter().filter_map(|s| s.entries.front().map(|e| e.seq)).min().unwrap_or(self.next);
        let width = (through + 1).saturating_sub(base) as usize;
        let mut bits = vec![0u8; width.div_ceil(8)];
        let mut set = |seq: u64| {
            if seq >= base && seq <= through {
                let i = (seq - base) as usize;
                bits[i / 8] |= 1 << (i % 8);
            }
        };
        let mut out = Matches { cleared: query.is_none(), base, through, ..Matches::default() };
        for src in &mut self.sources {
            let name = src.name.as_str();
            for e in src.entries.iter_mut() {
                out.total += 1;
                out.total_lines += e.lines() as u32;
                e.matched = match &query {
                    Some(q) => {
                        e.hits = q.hits(&EntryRef { line: &e.line, more: &e.more, time: e.time, source: name });
                        q.holds(e.hits)
                    }
                    None => true,
                };
                if e.matched {
                    out.entries += 1;
                    out.lines += e.lines() as u32;
                    set(e.seq);
                    e.more_seq.iter().for_each(|s| set(*s));
                }
            }
        }
        out.bits = if query.is_some() { base64::engine::general_purpose::STANDARD.encode(&bits) } else { String::new() };
        out.took_ms = started.elapsed().as_secs_f64() * 1000.0;
        out
    }

    pub fn query(&self) -> Option<&Arc<Compiled>> {
        self.query.as_ref()
    }

    /// Forgets every line, keeping the query and the numbering.
    fn clear(&mut self) {
        for src in &mut self.sources {
            src.entries.clear();
            src.open = [None, None];
        }
        self.len = 0;
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Every entry with its source's name, oldest source first.
    pub fn entries(&self) -> impl Iterator<Item = (&Entry, &str)> {
        self.sources.iter().flat_map(|s| s.entries.iter().map(move |e| (e, s.name.as_str())))
    }

    pub fn source_count(&self) -> usize {
        self.sources.iter().filter(|s| !s.entries.is_empty()).count()
    }
}

/// A follow's way into its view. While it lives, the view counts as fed.
pub struct Feed {
    id: String,
    view: Arc<Mutex<View>>,
    source: usize,
}

impl Feed {
    pub fn push(&self, batch: &mut [LogLine]) {
        if !batch.is_empty() {
            self.view.lock_safe().push(self.source, batch);
        }
    }

    /// Takes up to `want` lines from what the view's follows may send the window this tick.
    pub fn allow(&self, want: usize, now: Instant) -> usize {
        self.view.lock_safe().allowance.take(want, now)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let last = {
            let mut view = self.view.lock_safe();
            view.feeds = view.feeds.saturating_sub(1);
            view.feeds == 0 && view.closing
        };
        if last {
            // The registry's lock comes first, as everywhere else; the view may have been revived since.
            let mut all = VIEWS.lock_safe();
            let gone = all.get(&self.id).is_some_and(|v| Arc::ptr_eq(v, &self.view) && v.lock_safe().closing_and_unfed());
            if gone {
                all.remove(&self.id);
            }
        }
    }
}

impl View {
    fn closing_and_unfed(&self) -> bool {
        self.closing && self.feeds == 0
    }
}

// ───────────── Every view ─────────────

static VIEWS: LazyLock<Mutex<HashMap<String, Arc<Mutex<View>>>>> = LazyLock::new(Default::default);

fn check_id(id: &str) -> EngineResult<()> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(EngineError::InvalidInput("That isn't a log view Quayside made.".into()));
    }
    Ok(())
}

fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// The view, made when it doesn't exist yet. `keep` updates what it keeps.
fn view(id: &str, keep: Option<usize>) -> EngineResult<Arc<Mutex<View>>> {
    check_id(id)?;
    let keep = keep.map(|k| k.clamp(KEEP_RANGE.0, KEEP_RANGE.1));
    let mut all = VIEWS.lock_safe();
    if let Some(v) = all.get(id) {
        let mut g = v.lock_safe();
        // Asked for again after its tab closed (a remount): it stays.
        g.closing = false;
        if let Some(keep) = keep {
            g.keep = keep;
            g.trim();
        }
        drop(g);
        return Ok(v.clone());
    }
    // A view whose window went away (a reload, a crash) is never closed; it goes once idle.
    all.retain(|_, v| match v.try_lock() {
        Ok(v) => v.feeds > 0 || v.touched.elapsed() < IDLE,
        Err(_) => true,
    });
    while all.len() >= MAX_VIEWS {
        let oldest = all.iter().filter_map(|(k, v)| v.try_lock().ok().map(|v| (v.touched, k.clone()))).min().map(|(_, k)| k);
        let Some(oldest) = oldest else { break };
        all.remove(&oldest);
    }
    let made = Arc::new(Mutex::new(View::new(keep.unwrap_or(DEFAULT_KEEP))));
    all.insert(id.to_string(), made.clone());
    Ok(made)
}

/// A follow's feed into the view `spec` names.
pub fn attach(spec: &FeedSpec) -> EngineResult<Feed> {
    let view = view(&spec.id, Some(spec.keep as usize))?;
    let source = {
        let mut v = view.lock_safe();
        v.feeds += 1;
        v.source(&clean(&spec.source, 256), &clean(&spec.name, 256))
    };
    Ok(Feed { id: spec.id.clone(), view, source })
}

/// The view, made empty when the window asks before any follow has fed it.
pub fn open(id: &str) -> EngineResult<Arc<Mutex<View>>> {
    view(id, None)
}

/// Forgets a view when its tab closes, or once the follows still feeding it end.
pub fn close(id: &str) {
    let mut all = VIEWS.lock_safe();
    let unfed = match all.get(id) {
        Some(v) => {
            let mut g = v.lock_safe();
            g.closing = true;
            g.feeds == 0
        }
        None => false,
    };
    if unfed {
        all.remove(id);
    }
}

pub fn clear(id: &str) {
    if let Some(v) = VIEWS.lock_safe().get(id).cloned() {
        v.lock_safe().clear();
    }
}

#[cfg(test)]
pub(crate) fn exists(id: &str) -> bool {
    VIEWS.lock_safe().contains_key(id)
}
