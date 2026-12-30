use std::{sync::Arc, time::Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use super::{
    eval::{EntryRef, compile, time_ms},
    lang::{self, Expr, lex},
    outbox::{Allowance, BATCH, Backlog, Outbox, TICK, TICK_LINES},
    saved::{self, Scope},
    summary,
    views::{self, FeedSpec, Matches, View},
};
use crate::engine::logs::{Level, LogLine, LogStream};

fn now() -> i64 {
    time_ms("2026-12-21T16:30:00Z").unwrap()
}

/// Lines as the logs pipeline reads them: engine timestamp, ANSI and all.
fn read(raw: &[&str]) -> Vec<LogLine> {
    let mut stream = LogStream::default();
    let mut out = Vec::new();
    for r in raw {
        stream.push("stdout", r, &mut out);
    }
    stream.finish(&mut out);
    out
}

/// Lines grouped into entries: a line and the continuation lines after it.
fn entries(raw: &[&str]) -> Vec<(LogLine, Vec<String>)> {
    let mut out: Vec<(LogLine, Vec<String>)> = Vec::new();
    for line in read(raw) {
        match out.last_mut() {
            Some((_, more)) if line.cont => more.push(line.text),
            _ => out.push((line, Vec::new())),
        }
    }
    out
}

fn matches_entry(query: &str, (line, more): &(LogLine, Vec<String>)) -> bool {
    let q = compile(query, now()).unwrap_or_else(|e| panic!("{query}: {e}")).unwrap_or_else(|| panic!("{query} is empty"));
    q.matches(&EntryRef { line, more, time: line.timestamp.as_deref().and_then(time_ms), source: "api" })
}

fn matches(query: &str, raw: &str) -> bool {
    let all = entries(&[raw]);
    assert_eq!(all.len(), 1, "{raw}");
    matches_entry(query, &all[0])
}

const PINO: &str =
    r#"2026-12-21T16:29:00.000000000Z {"level":50,"time":1766334540000,"msg":"checkout failed","reqId":"a1b2","res":{"statusCode":402},"responseTime":141}"#;
const LOGFMT: &str = r#"2026-12-21T16:10:00.000000000Z level=warn msg="slow query" duration_ms=812 query="select * from products""#;
const PLAIN: &str = "2026-12-21T16:29:30.000000000Z GET /api/orders 200 in 12 ms";

// ───────────── The language ─────────────

#[test]
fn the_lexer_splits_queries_as_the_window_does() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("tokens.json")).unwrap();
    assert!(cases.len() > 30);
    for case in cases {
        let query = case["query"].as_str().unwrap();
        let got: Vec<Value> = lex(query)
            .iter()
            .map(|t| {
                let mut row = json!([t.kind, t.text, t.at, t.len]);
                if t.quoted {
                    row.as_array_mut().unwrap().push(json!(if t.open { "qo" } else { "q" }));
                }
                row
            })
            .collect();
        assert_eq!(&Value::Array(got), &case["tokens"], "{query}");
    }
}

#[test]
fn errors_say_what_is_wrong_and_where() {
    let cases: &[(&str, &str, u32, u32)] = &[
        ("level>=", "Add a value after level>=.", 5, 2),
        ("\"open", "Add a \" to close this phrase.", 0, 5),
        ("x=\"open", "Add a \" to close this value.", 2, 5),
        ("\"\"", "Put words between the quotes.", 0, 2),
        ("(a b", "Add a ) to close this group.", 0, 1),
        ("-(", "Add a ) to close this group.", 1, 1),
        ("a b)", "This ) has no ( before it.", 3, 1),
        (") a", "This ) has no ( before it.", 0, 1),
        ("()", "Put something between ( and ).", 0, 2),
        ("a OR", "OR needs something on each side.", 2, 2),
        ("OR a", "OR needs something on each side.", 0, 2),
        ("a OR OR b", "OR needs something on each side.", 2, 2),
        ("a AND", "AND needs something on each side.", 2, 3),
        ("a -)", "This ) has no ( before it.", 3, 1),
        ("level~err", "level takes =, :, !=, <, <=, > or >=.", 0, 9),
        ("level=loud", "level takes trace, debug, info, warn, error or fatal.", 6, 4),
        ("ms>fast", "Use a number after ms>, like ms>500.", 3, 4),
        ("@-15x", "Write a time range like @-15m, @-2h or @-1h..-30m.", 0, 5),
        ("stream:both", "stream is stdout or stderr.", 7, 4),
        ("stream>1", "stream takes =, : or !=.", 0, 8),
        ("service>2", "service is a name, so it takes =, :, !=, ~ or !~.", 0, 9),
        // Places count UTF-16 units, as the field's string does: 日 and 本 are one each.
        ("日本 level>=", "Add a value after level>=.", 8, 2),
        ("😀 level>=", "Add a value after level>=.", 8, 2),
    ];
    for (query, message, at, len) in cases {
        let err = compile(query, now()).err().unwrap_or_else(|| panic!("{query} compiled"));
        assert_eq!((err.message.as_str(), err.at, err.len), (*message, *at, *len), "{query}");
    }
    let err = compile("msg~(unclosed", now()).unwrap_err();
    assert!(err.message.starts_with("This isn't a regular expression Quayside can read: "), "{}", err.message);
    assert_eq!((err.at, err.len), (4, 9));

    let many = (0..65).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
    let err = compile(&many, now()).unwrap_err();
    assert_eq!((err.message.as_str(), err.at), ("A query can have up to 64 terms.", many.find("w64").unwrap() as u32));
    assert!(compile(&"x ".repeat(1001), now()).unwrap_err().message.contains("2,000 characters"));
    assert!(compile("   ", now()).unwrap().is_none(), "nothing but space matches everything");
}

#[test]
fn words_and_phrases_match_anywhere_in_any_case() {
    assert!(matches("checkout", PINO), "the message");
    assert!(matches("CHECKOUT", PINO));
    assert!(matches("\"checkout failed\"", PINO));
    assert!(!matches("\"failed checkout\"", PINO));
    assert!(matches("a1b2", PINO), "a field's value");
    assert!(matches("statusCode", PINO), "a field's name");
    assert!(!matches("-checkout", PINO));
    assert!(matches("orders 200", PLAIN), "every word, in any order");
    assert!(!matches("orders 500", PLAIN));
    assert!(matches("über", "2026-12-21T16:29:30Z ÜBER cool"), "case folds beyond ASCII too");
    assert!(matches("/api/orders", PLAIN));
}

#[test]
fn fields_compare_text_numbers_globs_and_regexes() {
    for (query, raw, want) in [
        ("res.statusCode=402", PINO, true),
        ("statusCode=402", PINO, true),
        ("statuscode:402", PINO, true),
        ("statusCode:40", PINO, false),
        ("res.statusCode:40*", PINO, true),
        ("responseTime>100", PINO, true),
        ("responseTime>200", PINO, false),
        ("responseTime<=141", PINO, true),
        ("responseTime>=141.5", PINO, false),
        ("reqId~^a1", PINO, true),
        ("reqId!~^a1", PINO, false),
        ("reqId=A1B2", PINO, true),
        ("reqId!=a1b2", PINO, false),
        ("missing!=x", PINO, true),
        ("missing=x", PINO, false),
        ("duration_ms>500", LOGFMT, true),
        ("msg:slow", LOGFMT, true),
        ("message=\"slow query\"", LOGFMT, true),
        ("message=slow", LOGFMT, false),
        ("query:products", LOGFMT, true),
        ("query:\"*from\"", LOGFMT, false),
        ("query:\"* from\"", LOGFMT, true),
        ("query:*from*", LOGFMT, true),
        ("format=json", PINO, true),
        ("format:logfmt", LOGFMT, true),
        ("text~\"^GET /api\"", PLAIN, true),
        ("text:/orders", PLAIN, true),
    ] {
        assert_eq!(matches(query, raw), want, "{query} on {raw}");
    }
}

#[test]
fn levels_streams_sources_and_times() {
    for (query, raw, want) in [
        ("level>=warn", PINO, true),
        ("level>=warn", LOGFMT, true),
        ("level>=warn", PLAIN, false),
        ("level=error", PINO, true),
        ("level:err", PINO, true),
        ("level<warn", PLAIN, false),
        ("level!=error", PLAIN, true),
        ("level!=error", PINO, false),
        ("stream:stdout", PINO, true),
        ("stream=stderr", PINO, false),
        ("service:api", PINO, true),
        ("service=web", PINO, false),
        ("container~^ap", PINO, true),
        ("-service:api", PINO, false),
        ("@-15m", PINO, true),
        ("@-15m", LOGFMT, false),
        ("@15m", PINO, true),
        ("@-30m..-15m", LOGFMT, true),
        ("@-15m..-30m", LOGFMT, true),
        ("@-30m..-15m", PINO, false),
        ("@-1h..now", LOGFMT, true),
        ("@1d", "no timestamp here", false),
    ] {
        assert_eq!(matches(query, raw), want, "{query} on {raw}");
    }
    let q = compile("@-15m checkout", now()).unwrap().unwrap();
    assert!(q.has_time());
    assert!(!compile("checkout", now()).unwrap().unwrap().has_time());
}

#[test]
fn or_and_and_not_group_terms() {
    let all = [PINO, LOGFMT, PLAIN];
    let hits = |query: &str| all.iter().map(|raw| matches(query, raw)).collect::<Vec<_>>();
    assert_eq!(hits("checkout OR slow"), [true, true, false]);
    assert_eq!(hits("(checkout OR slow) level=warn"), [false, true, false]);
    assert_eq!(hits("-(checkout OR slow)"), [false, false, true]);
    assert_eq!(hits("checkout AND failed"), [true, false, false]);
    assert_eq!(hits("level>=warn -level=error OR orders"), [false, true, true], "AND binds tighter than OR");
}

#[test]
fn a_colon_search_finds_host_and_port_in_lines_without_that_field() {
    assert!(matches("localhost:8080", "2026-12-21T16:29:30Z listening on localhost:8080"));
    assert!(matches("localhost:8080", r#"2026-12-21T16:29:30Z {"level":30,"msg":"listening on localhost:8080"}"#));
    assert!(
        !matches("localhost:8080", r#"2026-12-21T16:29:30Z {"level":30,"localhost":"nope","msg":"listening on localhost:8080"}"#),
        "the field decides when there is one"
    );
    assert!(!matches("localhost=8080", "2026-12-21T16:29:30Z listening on localhost:8080"), "= is about fields only");
}

#[test]
fn stack_traces_count_toward_their_entry() {
    let raw = [
        "2026-12-21T16:29:50.000000000Z ERROR Request failed",
        "2026-12-21T16:29:50.000100000Z java.lang.NullPointerException: boom",
        "2026-12-21T16:29:50.000200000Z \tat com.shop.Api.handle(Api.java:42)",
    ];
    let all = entries(&raw);
    assert_eq!(all.len(), 1, "the trace folds into its entry");
    assert!(matches_entry("NullPointerException", &all[0]));
    assert!(matches_entry("Api.java level=error", &all[0]));
    assert!(!matches_entry("-boom", &all[0]));
    assert!(matches_entry("text~handle", &all[0]));
}

#[test]
fn timestamps_read_as_milliseconds() {
    assert_eq!(time_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(time_ms("2026-12-21T16:30:00.123456789Z"), Some(now() + 123));
    assert_eq!(time_ms("2026-12-21T17:30:00.5+01:00"), Some(now() + 500));
    assert_eq!(time_ms("2026-12-21 10:30:00-06:00"), Some(now()));
    assert_eq!(time_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
    for bad in ["", "2026-12-21", "2026-13-01T00:00:00Z", "2026-12-21T16:30:00", "2026-12-21T16:30:00.Z", "not a time at all, no"] {
        assert_eq!(time_ms(bad), None, "{bad}");
    }
}

// ───────────── Properties ─────────────

/// A small, seeded generator: the same cases every run, so a failure can be run again.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

const PIECES: &[&str] = &[
    "a", "OR", "AND", "-", "(", ")", "\"", "\\", ":", "=", "!=", "~", "!~", ">", ">=", "<", "<=", "@", "@-15m", "..", "*", " ", "\t", "level", "warn", "é",
    "日本", "😀", "x.y", "/", "http://", "5", "-5", "msg", "\u{202e}", "@x",
];

#[test]
fn any_text_lexes_into_tokens_that_tile_it_and_never_panics() {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    for _ in 0..4_000 {
        let query: String = (0..rng.below(12)).map(|_| *rng.pick(PIECES)).collect();
        let units: Vec<u16> = query.encode_utf16().collect();
        let tokens = lex(&query);
        let mut end = 0;
        for t in &tokens {
            assert!(t.at >= end, "{query:?}: tokens overlap");
            end = t.at + t.len;
            assert!(end as usize <= units.len(), "{query:?}: a token runs past the end");
            if !t.quoted {
                assert_eq!(String::from_utf16_lossy(&units[t.at as usize..end as usize]), t.text, "{query:?}");
            }
        }
        // Whatever the text, parsing and compiling answer rather than panic.
        if let Ok(Some(_)) = lang::parse(&query) {
            let _ = compile(&query, now());
        }
    }
}

const WORDS: &[&str] = &["timeout", "refused", "GET", "checkout", "boom", "x"];
const FIELDS: &[(&str, &[&str])] = &[
    ("level", &["warn", "error", "info", "debug"]),
    ("res.statusCode", &["200", "402", "500", "4*"]),
    ("responseTime", &["5", "141", "300"]),
    ("reqId", &["a1b2", "c3d4"]),
    ("msg", &["checkout failed", "slow"]),
];
const OPS: &[&str] = &[":", "=", "!=", "~", "!~", ">", ">=", "<", "<="];

/// A random query and its expected shape, written the way a person would.
fn random_query(rng: &mut Rng, depth: u32) -> String {
    if depth == 0 || rng.chance(45) {
        return match rng.below(4) {
            0 => rng.pick(WORDS).to_string(),
            1 => format!("\"{} {}\"", rng.pick(WORDS), rng.pick(WORDS)),
            2 => {
                let (field, values) = rng.pick(FIELDS);
                let op = if *field == "level" { *rng.pick(&[":", "=", "!=", ">", ">=", "<", "<="]) } else { *rng.pick(OPS) };
                let numeric = matches!(op, ">" | ">=" | "<" | "<=");
                let value = if numeric && *field != "level" { rng.pick(&["5", "141", "300", "402"]).to_string() } else { rng.pick(values).to_string() };
                let value = if value.contains(' ') { format!("\"{value}\"") } else { value };
                format!("{field}{op}{value}")
            }
            _ => rng.pick(&["@-15m", "@-1h..-30m", "@2h"]).to_string(),
        };
    }
    let sub = |rng: &mut Rng| {
        let q = random_query(rng, depth - 1);
        if q.contains(' ') && !q.starts_with('"') { format!("({q})") } else { q }
    };
    match rng.below(3) {
        0 => format!("{} {}", sub(rng), sub(rng)),
        1 => format!("{} OR {}", sub(rng), sub(rng)),
        _ => format!("-{}", sub(rng)),
    }
}

/// An expression without places, to compare two parses.
fn shape(e: &Expr) -> String {
    match e {
        Expr::All(list) => format!("All({})", list.iter().map(shape).collect::<Vec<_>>().join(",")),
        Expr::Any(list) => format!("Any({})", list.iter().map(shape).collect::<Vec<_>>().join(",")),
        Expr::Not(inner) => format!("Not({})", shape(inner)),
        Expr::Text { text, .. } => format!("Text({text})"),
        Expr::Field { field, op, value, quoted, .. } => format!("Field({field}{}{value}{})", op.as_str(), if *quoted { "q" } else { "" }),
        Expr::Time { text, .. } => format!("Time({text})"),
    }
}

/// Writes an expression back as a query.
fn print(e: &Expr) -> String {
    let group = |e: &Expr| match e {
        Expr::All(_) | Expr::Any(_) => format!("({})", print(e)),
        _ => print(e),
    };
    match e {
        Expr::All(list) => list.iter().map(group).collect::<Vec<_>>().join(" "),
        Expr::Any(list) => list.iter().map(group).collect::<Vec<_>>().join(" OR "),
        Expr::Not(inner) => match **inner {
            // `--x` is a word (a flag like --verbose), so a negated negation keeps its group.
            Expr::Not(_) => format!("-({})", print(inner)),
            _ => format!("-{}", group(inner)),
        },
        Expr::Text { text, .. } if text.contains(' ') => format!("\"{text}\""),
        Expr::Text { text, .. } => text.clone(),
        Expr::Field { field, op, value, quoted, .. } => format!("{field}{}{}", op.as_str(), if *quoted { format!("\"{value}\"") } else { value.clone() }),
        Expr::Time { text, .. } => text.clone(),
    }
}

#[test]
fn printing_a_parsed_query_and_parsing_it_again_gives_the_same_query() {
    let mut rng = Rng(0x5eed_1234_abcd_0002);
    for _ in 0..3_000 {
        let query = random_query(&mut rng, 3);
        let first = lang::parse(&query).unwrap_or_else(|e| panic!("{query}: {e}")).unwrap();
        let again = lang::parse(&print(&first)).unwrap_or_else(|e| panic!("{} (from {query}): {e}", print(&first))).unwrap();
        assert_eq!(shape(&first), shape(&again), "{query} printed as {}", print(&first));
        compile(&query, now()).unwrap_or_else(|e| panic!("{query}: {e}"));
    }
}

fn random_entry(rng: &mut Rng) -> (LogLine, Vec<String>) {
    let mut fields = Vec::new();
    for (name, values) in FIELDS.iter().skip(1) {
        if rng.chance(70) {
            let value = rng.pick(values).replace('*', "0");
            fields.push((name.to_string(), value));
        }
    }
    let text = (0..1 + rng.below(4)).map(|_| *rng.pick(WORDS)).collect::<Vec<_>>().join(" ");
    let minutes_ago = rng.below(120) as i64;
    let at = now() - minutes_ago * 60_000;
    let stamp = format!("2026-12-21T{:02}:{:02}:00Z", (at / 3_600_000) % 24, (at / 60_000) % 60);
    let line = LogLine {
        stream: if rng.chance(20) { "stderr" } else { "stdout" },
        timestamp: Some(stamp),
        message: rng.chance(40).then(|| text.clone()),
        text,
        level: if rng.chance(80) { Some(*rng.pick(&[Level::Debug, Level::Info, Level::Warn, Level::Error])) } else { None },
        fields,
        ..LogLine::default()
    };
    let more = (0..rng.below(4)).map(|_| format!("    at {}", rng.pick(WORDS))).collect();
    (line, more)
}

#[test]
fn a_trace_arriving_line_by_line_ends_where_the_whole_entry_would() {
    let mut rng = Rng(0x5eed_1234_abcd_0003);
    for _ in 0..2_000 {
        let query = random_query(&mut rng, 3);
        let q = compile(&query, now()).unwrap().unwrap();
        let (line, more) = random_entry(&mut rng);
        let time = line.timestamp.as_deref().and_then(time_ms);
        let whole = q.hits(&EntryRef { line: &line, more: &more, time, source: "api" });
        let mut hits = q.hits(&EntryRef { line: &line, more: &[], time, source: "api" });
        for text in &more {
            hits = q.cont_hits(hits, text);
        }
        assert_eq!(hits, whole, "{query} on {line:?} + {more:?}");
        assert_eq!(q.holds(whole), q.matches(&EntryRef { line: &line, more: &more, time, source: "api" }), "{query}");
    }
}

#[test]
fn or_is_either_a_space_is_both_and_a_minus_is_neither() {
    let mut rng = Rng(0x5eed_1234_abcd_0004);
    for _ in 0..1_500 {
        let (a, b) = (random_query(&mut rng, 2), random_query(&mut rng, 2));
        let entry = random_entry(&mut rng);
        let m = |q: &str| matches_entry(q, &entry);
        let (ma, mb) = (m(&a), m(&b));
        assert_eq!(m(&format!("({a}) OR ({b})")), ma || mb, "{a} OR {b}");
        assert_eq!(m(&format!("({a}) ({b})")), ma && mb, "{a} {b}");
        assert_eq!(m(&format!("-({a})")), !ma, "-{a}");
    }
}

// ───────────── Views ─────────────

fn line(text: &str, cont: bool) -> LogLine {
    LogLine { stream: "stdout", timestamp: Some("2026-12-21T16:29:00Z".into()), text: text.into(), cont, ..LogLine::default() }
}

fn bits(m: &Matches) -> Vec<bool> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(&m.bits).unwrap();
    (0..=(m.through - m.base)).map(|i| bytes[(i / 8) as usize] & (1 << (i % 8)) != 0).collect()
}

fn query(text: &str) -> Option<Arc<super::eval::Compiled>> {
    compile(text, now()).unwrap().map(Arc::new)
}

#[test]
fn a_view_numbers_lines_folds_traces_and_answers_a_query_with_a_bitmap() {
    let mut view = View::new(1_000);
    let api = view.source("c1", "api");
    let mut batch = [
        line("GET /health 200", false),
        line("ERROR request failed", false),
        line("java.lang.NullPointerException: boom", true),
        line("\tat Api.handle", true),
    ];
    view.push(api, &mut batch);
    assert_eq!(batch.iter().map(|l| l.seq.unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert!(batch.iter().all(|l| l.q.is_none()), "no query, no marks");
    assert_eq!(view.len(), 2, "the trace folded into its entry");

    let m = view.set_query(query("NullPointerException"));
    assert_eq!((m.base, m.through, m.entries, m.lines, m.total, m.total_lines, m.cleared), (1, 4, 1, 3, 2, 4, false));
    assert_eq!(bits(&m), [false, true, true, true], "an entry's trace lines carry its mark");

    // Later lines say for themselves, and a trace line can change its entry either way.
    let mut later = [line("WARN retrying", false), line("caused by NullPointerException", true)];
    view.push(api, &mut later);
    assert_eq!(later.iter().map(|l| (l.seq.unwrap(), l.q.unwrap())).collect::<Vec<_>>(), [(5, false), (6, true)]);
    view.set_query(query("-boom"));
    let mut later = [line("ERROR again", false), line("boom", true)];
    view.push(api, &mut later);
    assert_eq!(later.iter().map(|l| l.q.unwrap()).collect::<Vec<_>>(), [true, false]);

    let cleared = view.set_query(None);
    assert!(cleared.cleared && cleared.bits.is_empty() && cleared.entries == 4);
    let mut quiet = [line("GET /health 200", false)];
    view.push(api, &mut quiet);
    assert_eq!(quiet[0].q, None);
}

#[test]
fn a_view_keeps_the_newest_entries_across_its_sources() {
    let texts = |view: &View| view.entries().map(|(e, _)| e.line.text.clone()).collect::<Vec<_>>();
    let mut view = View::new(2);
    let (api, web) = (view.source("c1", "api"), view.source("c2", "web"));
    view.push(api, &mut [line("api one", false)]);
    view.push(web, &mut [line("web one", false), line("  at trace", true)]);
    view.push(web, &mut [line("web two", false)]);
    assert_eq!(texts(&view), ["web one", "web two"], "the oldest went first, whichever source it came from");
    // api one is gone, so a line continuing it starts an entry of its own.
    view.push(api, &mut [line("  at more", true)]);
    assert_eq!(texts(&view), ["  at more", "web two"]);

    let m = view.set_query(query("service:web"));
    assert_eq!((m.entries, m.total), (1, 2));
}

#[test]
fn views_are_made_on_first_use_checked_and_forgotten() {
    let spec = |id: &str| FeedSpec { id: id.into(), source: "c1".into(), name: "api".into(), keep: 5 };
    assert!(views::attach(&spec("../etc")).is_err());
    assert!(views::attach(&spec("")).is_err());
    assert!(views::attach(&spec(&"a".repeat(65))).is_err());
    let feed = views::attach(&spec("test-view-forget")).unwrap();
    let mut batch = [line("one", false), line("two", false)];
    feed.push(&mut batch);
    let view = views::open("test-view-forget").unwrap();
    assert_eq!(view.lock().unwrap().len(), 2, "a feed's view is the one the window asks about");
    views::clear("test-view-forget");
    assert!(view.lock().unwrap().is_empty());
    drop(view);

    views::close("test-view-forget");
    assert!(views::exists("test-view-forget"), "a view a follow still feeds stays until the follow ends");
    // A remount attaches again before the old follow has ended: the view stays, with its lines.
    let again = views::attach(&spec("test-view-forget")).unwrap();
    drop(feed);
    assert!(views::exists("test-view-forget"));
    views::close("test-view-forget");
    drop(again);
    assert!(!views::exists("test-view-forget"), "the last feed takes a closed view with it");

    views::open("test-view-unfed").unwrap();
    views::close("test-view-unfed");
    assert!(!views::exists("test-view-unfed"), "a view nothing feeds goes at once");
}

// ───────────── Summaries ─────────────

fn shop_view() -> View {
    let mut view = View::new(10_000);
    let (api, worker) = (view.source("c1", "api"), view.source("c2", "worker"));
    let mut api_lines = Vec::new();
    for i in 0..120 {
        let level = if i % 10 == 0 {
            Level::Error
        } else if i % 4 == 0 {
            Level::Warn
        } else {
            Level::Info
        };
        api_lines.push(LogLine {
            stream: "stdout",
            timestamp: Some(format!("2026-12-21T16:{:02}:{:02}Z", 10 + i / 6, (i % 6) * 10)),
            text: format!("request {i}"),
            level: Some(level),
            fields: vec![
                ("req.method".into(), if i % 3 == 0 { "POST".into() } else { "GET".into() }),
                ("responseTime".into(), (i + 1).to_string()),
                ("orderId".into(), (1000 + i).to_string()),
            ],
            ..LogLine::default()
        });
    }
    view.push(api, &mut api_lines);
    view.push(worker, &mut [LogLine { stream: "stdout", timestamp: Some("2026-12-21T16:29:00Z".into()), text: "job done".into(), ..LogLine::default() }]);
    view
}

#[test]
fn a_summary_counts_levels_over_time_top_values_and_percentiles() {
    let view = shop_view();
    let q = compile("service:api", now()).unwrap().unwrap();
    let s = summary::summarize(&view, Some(&q), false, None, None);
    assert_eq!((s.entries, s.total), (120, 121));
    let h = s.histogram.unwrap();
    assert_eq!(h.step, 30_000, "20 minutes in at most 60 buckets");
    assert_eq!(h.counts.iter().map(|c| c[0]).sum::<u32>(), 12, "errors");
    assert_eq!(h.counts.iter().map(|c| c.iter().sum::<u32>()).sum::<u32>(), 120);
    let top = s.top.unwrap();
    assert_eq!(top.field, "level", "one service's entries count by level");
    assert_eq!(top.values.iter().map(|v| (v.value.as_str(), v.count)).collect::<Vec<_>>(), [("info", 84), ("warn", 24), ("error", 12)]);
    let everything = summary::summarize(&view, None, false, None, None);
    assert_eq!(everything.top.unwrap().field, "service", "entries from more than one service group by service first");
    assert_eq!(everything.fields[0].name, "service");
    assert!(!s.fields.iter().any(|f| f.name == "service"), "one service's entries have no service to tell apart");
    let numbers = s.numbers.unwrap();
    assert_eq!(numbers.field, "responseTime", "a duration, not orderId");
    assert_eq!((numbers.min, numbers.p50, numbers.p90, numbers.p99, numbers.max, numbers.count), (1.0, 60.0, 108.0, 119.0, 120.0, 120));
    assert_eq!(numbers.spread.iter().sum::<u32>(), 120);
    assert!(s.fields.iter().any(|f| f.name == "responseTime" && f.numeric));
    assert!(s.fields.iter().any(|f| f.name == "req.method" && !f.numeric));

    let methods = summary::summarize(&view, Some(&q), false, Some("req.method"), Some("orderId"));
    let top = methods.top.unwrap();
    assert_eq!(top.values.iter().map(|v| (v.value.as_str(), v.count)).collect::<Vec<_>>(), [("GET", 80), ("POST", 40)]);
    assert_eq!(methods.numbers.unwrap().p50, 1059.0);

    let none = summary::summarize(&view, Some(&compile("nothing-like-this", now()).unwrap().unwrap()), false, None, None);
    assert_eq!(none.entries, 0);
    assert!(none.histogram.is_none() && none.numbers.is_none());
}

#[test]
fn suggestions_list_fields_and_their_common_values() {
    let view = shop_view();
    let c = summary::catalog(&view, Some("req.method"));
    assert_eq!(c.fields.first().map(|f| f.name.as_str()), Some("service"));
    assert!(c.fields.iter().any(|f| f.name == "level"));
    assert!(c.fields.iter().any(|f| f.name == "responseTime" && f.numeric));
    assert_eq!(c.values.iter().map(|v| v.value.as_str()).collect::<Vec<_>>(), ["GET", "POST"]);
    assert_eq!(c.sources, ["api", "worker"]);
}

// ───────────── Saved queries ─────────────

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-logq-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn saved_queries_are_kept_per_app_or_container() {
    let dir = temp("saved");
    let shop = Scope::app("shop");
    let api = Scope::container("shop-api-1");
    saved::add(&dir, &shop, "Errors", "level>=error").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let list = saved::add(&dir, &shop, "Slow checkouts", " req.url:/checkout responseTime>100 ").unwrap();
    assert_eq!(list.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["Slow checkouts", "Errors"], "newest first");
    assert_eq!(list[0].query, "req.url:/checkout responseTime>100");
    saved::add(&dir, &api, "Mine", "boom").unwrap();
    assert_eq!(saved::list(&dir, &api).len(), 1);
    assert_eq!(saved::list(&dir, &Scope::app(" shop ")).len(), 2, "names are trimmed");

    let replaced = saved::add(&dir, &shop, "errors", "level>=warn").unwrap();
    assert_eq!(replaced.len(), 2, "the same name replaces");
    assert!(replaced.iter().any(|q| q.query == "level>=warn"));

    assert!(saved::add(&dir, &shop, "", "x").unwrap_err().to_string().contains("Name the query"));
    assert!(saved::add(&dir, &shop, "Bad", "level>=").unwrap_err().to_string().contains("Add a value after level>=."));
    assert!(saved::add(&dir, &shop, "Empty", "  ").is_err());
    assert!(saved::add(&dir, &Scope::app(" "), "x", "y").is_err());

    let id = replaced.iter().find(|q| q.name == "Slow checkouts").unwrap().id.clone();
    assert!(saved::remove(&dir, &api, &id).unwrap().len() == 1, "only its own scope's");
    assert_eq!(saved::remove(&dir, &shop, &id).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_removed_query_comes_back_where_it_was() {
    let dir = temp("restore");
    let shop = Scope::app("shop");
    for name in ["Errors", "Slow checkouts", "Payments"] {
        saved::add(&dir, &shop, name, "level>=error").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let before = saved::list(&dir, &shop);
    let middle = before[1].clone();
    assert_eq!(saved::remove(&dir, &shop, &middle.id).unwrap().len(), 2);
    assert_eq!(saved::restore(&dir, &middle).unwrap(), before, "the same query, with its id, in its place");
    assert_eq!(saved::restore(&dir, &middle).unwrap(), before, "a second Undo changes nothing");

    // Saved again under its name since, the removed one stays removed.
    let newest = before[0].clone();
    saved::remove(&dir, &shop, &newest.id).unwrap();
    saved::add(&dir, &shop, "payments", "status>=500").unwrap();
    assert!(saved::restore(&dir, &newest).unwrap_err().to_string().contains("was saved again since"));

    // What the window sends back is checked as a new query is.
    let forged = |change: fn(&mut saved::Saved)| {
        let mut q = before[2].clone();
        saved::remove(&dir, &shop, &q.id).unwrap();
        change(&mut q);
        saved::restore(&dir, &q)
    };
    assert!(forged(|q| q.id = "../x".into()).is_err());
    assert!(forged(|q| q.id = "f".repeat(33)).is_err());
    assert!(forged(|q| q.created_ms = 0).is_err());
    assert!(forged(|q| q.query = "level>=".into()).is_err());
    assert!(forged(|q| q.name = " ".into()).is_err());
    assert!(forged(|q| q.scope = Scope::app(" ")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_shipped_saved_queries_file_still_reads() {
    let store: saved::Store = crate::persist::fixtures::load("v0.12.0/log-queries.json");
    assert_eq!(store.version, 1);
    assert_eq!(store.queries.len(), 2);
    assert_eq!(store.queries[0].scope, Scope::app("shop"));
    assert_eq!(store.queries[1].scope, Scope::container("aspire-dashboard"));
    for q in &store.queries {
        assert!(compile(&q.query, now()).unwrap().is_some(), "{}", q.query);
    }
}

// ───────────── Following a flood ─────────────

fn numbered(from: usize, n: usize) -> Vec<LogLine> {
    (from..from + n)
        .map(|i| LogLine {
            stream: "stdout",
            timestamp: Some(format!("2026-12-21T16:{:02}:{:02}.{:06}Z", 30 + i / 6_000_000, (i / 100_000) % 60, i % 100_000)),
            text: format!("line {i}"),
            ..LogLine::default()
        })
        .collect()
}

/// A follow's sends, as the window would get them.
type Sent = std::rc::Rc<std::cell::RefCell<Vec<Vec<LogLine>>>>;

/// Reads `lines` as a follow does, `BATCH` at a time, all at `at`.
fn read_all(backlog: &mut Backlog, allowance: &mut Allowance, lines: Vec<LogLine>, at: Instant, sent: &Sent) {
    for chunk in lines.chunks(BATCH) {
        let mut batch = chunk.to_vec();
        backlog.read(&mut batch, &mut |want| allowance.take(want, at), &mut |lines| sent.borrow_mut().push(lines));
    }
}

#[test]
fn a_flood_sends_a_ticks_worth_and_keeps_the_newest_lines() {
    let start = Instant::now();
    let mut allowance = Allowance::new(start);
    let mut backlog = Backlog::default();
    let sent = Sent::default();
    // 20,000 lines in one tick: the first 5,000 go as they're read, then the follow holds the newest.
    read_all(&mut backlog, &mut allowance, numbered(0, 20_000), start, &sent);
    assert_eq!(sent.borrow().iter().map(Vec::len).sum::<usize>(), TICK_LINES);
    assert!(sent.borrow().iter().all(|b| b.len() <= BATCH), "lines under the allowance go in batches as before");
    assert_eq!(backlog.len(), TICK_LINES);
    // The tick before the allowance comes back sends nothing more.
    backlog.tick(&mut |want| allowance.take(want, start + TICK / 2), &mut |lines| sent.borrow_mut().push(lines));
    assert_eq!(sent.borrow().len(), TICK_LINES / BATCH);
    // The next one sends how many were skipped, then the newest 5,000, oldest first.
    let next = start + TICK;
    backlog.tick(&mut |want| allowance.take(want, next), &mut |lines| sent.borrow_mut().push(lines));
    let last = sent.borrow().last().cloned().unwrap();
    assert_eq!(last.len(), TICK_LINES + 1);
    let marker = &last[0];
    assert_eq!(marker.skipped, Some(10_000));
    assert_eq!(marker.timestamp, numbered(14_999, 1)[0].timestamp, "the gap sorts after the newest line it stands for");
    assert_eq!((last[1].text.as_str(), last[TICK_LINES].text.as_str()), ("line 15000", "line 19999"));
    assert!(backlog.is_empty());
    // Once caught up, lines under the allowance go straight through again, without a marker.
    let mut batch = numbered(20_000, 10);
    backlog.read(&mut batch, &mut |want| allowance.take(want, next + TICK), &mut |lines| sent.borrow_mut().push(lines));
    assert_eq!(sent.borrow().last().unwrap().iter().map(|l| l.skipped).collect::<Vec<_>>(), vec![None; 10]);
}

#[test]
fn a_view_takes_its_allowance_from_every_follow_between_them() {
    let spec = |source: &str| FeedSpec { id: "outbox-shared-allowance".into(), source: source.into(), name: source.into(), keep: 50_000 };
    let (api, worker) = (views::attach(&spec("api")).unwrap(), views::attach(&spec("worker")).unwrap());
    // After the view's first tick began, so `start + TICK` is past its end.
    let start = Instant::now();
    assert_eq!(api.allow(3_000, start), 3_000);
    assert_eq!(worker.allow(3_000, start), 2_000, "what api took this tick is gone for worker too");
    assert_eq!(api.allow(1, start + TICK / 2), 0);
    assert_eq!(worker.allow(6_000, start + TICK), TICK_LINES, "a new tick, a new allowance");
    drop((api, worker));
    views::close("outbox-shared-allowance");
}

#[test]
fn a_stack_frame_whose_entry_was_skipped_starts_an_entry_of_its_own() {
    let start = Instant::now();
    let mut allowance = Allowance::new(start);
    assert_eq!(allowance.take(TICK_LINES, start), TICK_LINES, "this tick's allowance is spent");
    let mut backlog = Backlog::default();
    let sent = Sent::default();
    // An exception on stderr, its frames, and a line on stdout, then enough more to push the exception out.
    let mut lines = vec![LogLine { stream: "stderr", text: "Unhandled exception".into(), ..LogLine::default() }];
    lines.extend((0..3).map(|i| LogLine { stream: "stderr", text: format!("   at Frame{i}()"), cont: true, ..LogLine::default() }));
    lines.extend(numbered(0, TICK_LINES - 2));
    read_all(&mut backlog, &mut allowance, lines, start, &sent);
    backlog.tick(&mut |want| allowance.take(want, start + TICK), &mut |lines| sent.borrow_mut().push(lines));
    let batch = sent.borrow().last().cloned().unwrap();
    assert_eq!(batch[0].skipped, Some(2), "the exception and its first frame");
    let frames: Vec<_> = batch.iter().filter(|l| l.stream == "stderr").map(|l| (l.text.as_str(), l.cont)).collect();
    assert_eq!(frames, [("   at Frame1()", false), ("   at Frame2()", true)]);
}

#[test]
fn the_outbox_numbers_what_it_sends_and_never_what_it_skips() {
    let got: std::sync::Arc<std::sync::Mutex<Vec<Value>>> = Default::default();
    let sink = got.clone();
    let channel = tauri::ipc::Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(text) = body {
            sink.lock().unwrap().extend(serde_json::from_str::<Vec<Value>>(&text).unwrap());
        }
        Ok(())
    });
    let spec = FeedSpec { id: "outbox-numbers".into(), source: "c1".into(), name: "api".into(), keep: 50_000 };
    let feed = views::attach(&spec).unwrap();
    let start = Instant::now();
    let mut outbox = Outbox::new(Some(&feed), &channel);
    for chunk in numbered(0, 12_000).chunks(BATCH) {
        outbox.read(&mut chunk.to_vec(), start);
    }
    outbox.tick(start + TICK);
    outbox.finish();
    let got = got.lock().unwrap();
    let markers: Vec<_> = got.iter().filter(|l| l.get("skipped").is_some()).collect();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0]["skipped"], 2_000);
    assert!(markers[0].get("seq").is_none(), "a gap isn't a line the view holds");
    let seqs: Vec<u64> = got.iter().filter_map(|l| l.get("seq").and_then(Value::as_u64)).collect();
    assert_eq!(seqs, (1..=10_000).collect::<Vec<_>>(), "every line sent, numbered in order, and nothing else");
    let view = views::open("outbox-numbers").unwrap();
    assert_eq!(view.lock().unwrap().len(), 10_000);
    drop(view);
    drop(feed);
    views::close("outbox-numbers");
}
