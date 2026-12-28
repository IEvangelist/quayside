//! What a view's matching entries add up to, for the Summary panel: how many of each level over
//! time, the most common values of a field, and the spread of a numeric field. And the fields and
//! values the query field suggests.

use std::collections::HashMap;

use serde::Serialize;

use super::{
    eval::{Compiled, number},
    views::{Entry, View},
};
use crate::engine::logs::{Level, LogLine};

/// Buckets the histogram aims for at most.
const BUCKETS: i64 = 60;
const STEPS: [i64; 20] = [
    1_000,
    2_000,
    5_000,
    10_000,
    15_000,
    30_000,
    60_000,
    120_000,
    300_000,
    600_000,
    900_000,
    1_800_000,
    3_600_000,
    7_200_000,
    10_800_000,
    21_600_000,
    43_200_000,
    86_400_000,
    172_800_000,
    604_800_000,
];
const MAX_FIELDS: usize = 200;
const MAX_DISTINCT: usize = 5_000;
/// Entries the suggestions look through, newest first.
const CATALOG_ENTRIES: usize = 20_000;
const SPREAD_BINS: usize = 24;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// Entries that match, and entries held.
    pub entries: u32,
    pub total: u32,
    pub histogram: Option<Histogram>,
    /// Fields the matching entries have, most common first, after `service` (when they come from
    /// more than one source), `level` and `stream`.
    pub fields: Vec<FieldInfo>,
    pub top: Option<Top>,
    pub numbers: Option<Numbers>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Histogram {
    /// When the first bucket starts, in milliseconds since 1970.
    pub from: i64,
    pub step: i64,
    /// Per bucket: errors (fatal too), warnings, info, debug (trace too), no level.
    pub counts: Vec<[u32; 5]>,
    /// Matching entries without a time.
    pub untimed: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FieldInfo {
    pub name: String,
    pub count: u32,
    pub numeric: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TopValue {
    pub value: String,
    pub count: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Top {
    pub field: String,
    /// The most common values, most common first.
    pub values: Vec<TopValue>,
    /// Matching entries with another value, and without the field.
    pub other: u32,
    pub missing: u32,
    /// How many different values; `capped` when there were too many to count them all.
    pub distinct: u32,
    pub capped: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Numbers {
    pub field: String,
    pub count: u32,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub p50: f64,
    pub p90: f64,
    pub p95: f64,
    pub p99: f64,
    /// How many values fall in each of 24 even steps from min to max.
    pub spread: Vec<u32>,
}

/// Fields and values for the query field's suggestions.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub fields: Vec<FieldInfo>,
    /// The most common values of the field asked about.
    pub values: Vec<TopValue>,
    /// The sources' names, for `service:`.
    pub sources: Vec<String>,
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Trace => "trace",
        Level::Debug => "debug",
        Level::Info => "info",
        Level::Warn => "warn",
        Level::Error => "error",
        Level::Fatal => "fatal",
    }
}

fn bucket_of(level: Option<Level>) -> usize {
    match level {
        Some(Level::Fatal | Level::Error) => 0,
        Some(Level::Warn) => 1,
        Some(Level::Info) => 2,
        Some(Level::Debug | Level::Trace) => 3,
        None => 4,
    }
}

const BUILT_IN: [&str; 3] = ["service", "level", "stream"];

/// A field's value on an entry: the built-in names first, then the field as written, then in any case.
fn value_of<'a>(line: &'a LogLine, source: &'a str, name: &str) -> Option<&'a str> {
    match name {
        "service" => return Some(source),
        "level" => return line.level.map(level_name),
        "stream" => return Some(line.stream),
        _ => {}
    }
    line.fields.iter().find(|(k, _)| k == name).or_else(|| line.fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))).map(|(_, v)| v.as_str())
}

/// Counts field names and how many of their values are numbers.
fn count_fields<'a>(entries: impl Iterator<Item = &'a LogLine>) -> Vec<FieldInfo> {
    let mut seen: HashMap<&str, (u32, u32)> = HashMap::new();
    for line in entries {
        for (k, v) in &line.fields {
            if seen.len() >= MAX_FIELDS && !seen.contains_key(k.as_str()) {
                continue;
            }
            let slot = seen.entry(k.as_str()).or_default();
            slot.0 += 1;
            if number(v).is_some() {
                slot.1 += 1;
            }
        }
    }
    let mut out: Vec<FieldInfo> = seen
        .into_iter()
        .map(|(name, (count, numbers))| FieldInfo { name: name.to_string(), count, numeric: count >= 3 && numbers * 10 >= count * 9 })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Names that say a number is a duration, worth percentiles.
fn sounds_like_duration(name: &str) -> bool {
    let n = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
    ["duration", "elapsed", "latency", "took", "responsetime", "response_time", "time_ms", "millis"].iter().any(|w| n.contains(w))
        || n.ends_with("ms")
        || n.ends_with("_s")
        || n.ends_with("seconds")
}

/// Numbers whose spread says nothing: ids, ports, codes, versions and clocks.
fn not_a_measure(name: &str) -> bool {
    let n = name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase();
    n.ends_with("id")
        || n.ends_with("code")
        || n.ends_with("status")
        || n == "port"
        || n == "v"
        || n == "version"
        || n == "time"
        || n == "ts"
        || n.ends_with("timestamp")
}

fn pick_numeric(fields: &[FieldInfo]) -> Option<String> {
    let candidates: Vec<&FieldInfo> = fields.iter().filter(|f| f.numeric && !not_a_measure(&f.name)).collect();
    candidates.iter().find(|f| sounds_like_duration(&f.name)).or(candidates.first()).map(|f| f.name.clone())
}

fn pick_top(matched: &[(&Entry, &str)], fields: &[FieldInfo], sources: usize) -> Option<String> {
    if sources > 1 {
        return Some("service".into());
    }
    let floor = (matched.len() as u32 / 10).max(3);
    let sample = &matched[matched.len().saturating_sub(2_000)..];
    for f in fields.iter().filter(|f| !f.numeric && f.count >= floor) {
        let mut distinct: Vec<&str> = sample.iter().filter_map(|(e, s)| value_of(&e.line, s, &f.name)).collect();
        distinct.sort_unstable();
        distinct.dedup();
        if (2..=30).contains(&distinct.len()) {
            return Some(f.name.clone());
        }
    }
    matched.iter().any(|(e, _)| e.line.level.is_some()).then(|| "level".into())
}

fn histogram(matched: &[(&Entry, &str)]) -> Option<Histogram> {
    let times = matched.iter().filter_map(|(e, _)| e.time);
    let (lo, hi) = times.fold((i64::MAX, i64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
    if lo > hi {
        return None;
    }
    let span = (hi - lo).max(1);
    let step = STEPS.iter().copied().find(|s| span / s < BUCKETS).unwrap_or(STEPS[STEPS.len() - 1]);
    let from = lo.div_euclid(step) * step;
    let len = ((hi - from) / step + 1) as usize;
    let mut counts = vec![[0u32; 5]; len.min(BUCKETS as usize + 1)];
    let mut untimed = 0;
    for (e, _) in matched {
        match e.time {
            Some(t) => {
                let i = (((t - from) / step) as usize).min(counts.len() - 1);
                counts[i][bucket_of(e.line.level)] += 1;
            }
            None => untimed += 1,
        }
    }
    Some(Histogram { from, step, counts, untimed })
}

fn top(matched: &[(&Entry, &str)], field: &str) -> Top {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    let (mut missing, mut overflow, mut capped) = (0u32, 0u32, false);
    for (e, s) in matched {
        match value_of(&e.line, s, field) {
            Some(v) => {
                if counts.len() >= MAX_DISTINCT && !counts.contains_key(v) {
                    capped = true;
                    overflow += 1;
                    continue;
                }
                *counts.entry(v).or_default() += 1;
            }
            None => missing += 1,
        }
    }
    let distinct = counts.len() as u32;
    let mut ranked: Vec<(&str, u32)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let values: Vec<TopValue> = ranked.iter().take(10).map(|(v, c)| TopValue { value: v.chars().take(200).collect(), count: *c }).collect();
    let other = ranked.iter().skip(10).map(|(_, c)| c).sum::<u32>() + overflow;
    Top { field: field.to_string(), values, other, missing, distinct, capped }
}

fn numbers(matched: &[(&Entry, &str)], field: &str) -> Option<Numbers> {
    let mut values: Vec<f64> = matched.iter().filter_map(|(e, s)| value_of(&e.line, s, field).and_then(number)).collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    let at = |q: f64| values[((q * n as f64).ceil() as usize).clamp(1, n) - 1];
    let (min, max) = (values[0], values[n - 1]);
    let mut spread = vec![0u32; SPREAD_BINS];
    let width = (max - min) / SPREAD_BINS as f64;
    for v in &values {
        let i = if width > 0.0 { (((v - min) / width) as usize).min(SPREAD_BINS - 1) } else { 0 };
        spread[i] += 1;
    }
    Some(Numbers {
        field: field.to_string(),
        count: n as u32,
        min,
        max,
        mean: values.iter().sum::<f64>() / n as f64,
        p50: at(0.5),
        p90: at(0.9),
        p95: at(0.95),
        p99: at(0.99),
        spread,
    })
}

/// Sums up the entries `query` matches (all of them without one). `current` says the query is the
/// view's own, so each entry already knows whether it matches.
pub fn summarize(view: &View, query: Option<&Compiled>, current: bool, top_field: Option<&str>, numeric_field: Option<&str>) -> Summary {
    let mut total = 0u32;
    let matched: Vec<(&Entry, &str)> = view
        .entries()
        .filter(|(e, s)| {
            total += 1;
            match query {
                Some(_) if current => e.matched,
                Some(q) => q.matches(&e.view(s)),
                None => true,
            }
        })
        .collect();
    let sources = matched.iter().map(|(_, s)| *s).collect::<std::collections::HashSet<_>>().len();
    let mut fields: Vec<FieldInfo> = BUILT_IN
        .iter()
        .filter(|name| match **name {
            "service" => sources > 1,
            "level" => matched.iter().any(|(e, _)| e.line.level.is_some()),
            _ => !matched.is_empty(),
        })
        .map(|name| FieldInfo { name: name.to_string(), count: matched.len() as u32, numeric: false })
        .collect();
    fields.extend(count_fields(matched.iter().map(|(e, _)| &e.line)));
    let top_field = top_field.map(str::to_string).or_else(|| pick_top(&matched, &fields, sources));
    let numeric_field = numeric_field.map(str::to_string).or_else(|| pick_numeric(&fields));
    Summary {
        entries: matched.len() as u32,
        total,
        histogram: histogram(&matched),
        top: top_field.as_deref().map(|f| top(&matched, f)),
        numbers: numeric_field.as_deref().and_then(|f| numbers(&matched, f)),
        fields,
    }
}

/// The fields in the newest entries, and the most common values of `field`, for suggestions.
pub fn catalog(view: &View, field: Option<&str>) -> Catalog {
    let per_source = CATALOG_ENTRIES / view.sources.len().max(1);
    let recent: Vec<(&Entry, &str)> = view.sources.iter().flat_map(|s| s.entries.iter().rev().take(per_source).map(move |e| (e, s.name.as_str()))).collect();
    let mut fields: Vec<FieldInfo> = Vec::new();
    if view.source_count() > 1 {
        fields.push(FieldInfo { name: "service".into(), count: recent.len() as u32, numeric: false });
    }
    if recent.iter().any(|(e, _)| e.line.level.is_some()) {
        fields.push(FieldInfo { name: "level".into(), count: recent.len() as u32, numeric: false });
    }
    fields.extend(count_fields(recent.iter().map(|(e, _)| &e.line)));
    let values = field.map(|f| top(&recent, f).values.into_iter().take(20).collect()).unwrap_or_default();
    let sources = view.sources.iter().filter(|s| !s.entries.is_empty()).map(|s| s.name.clone()).collect();
    Catalog { fields: fields.into_iter().take(60).collect(), values, sources }
}
