//! Exact pull counts for the Marketplace (docs/specs/marketplace-pulls.md). Docker Hub's catalog
//! search rounds each extension's pulls ("10K+"); its repository API has the exact count. Once the
//! catalog has loaded, the window asks for the counts it lacks: Quayside answers from the last day's,
//! reads the rest from Docker Hub a few at a time, stops while Docker Hub limits requests, and keeps
//! every answer in the data folder for a day, so opening the Marketplace again asks Docker Hub nothing.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use reqwest::{StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{State, ipc::Channel};
use tokio_util::sync::CancellationToken;

use super::CatalogEntry;
use crate::{
    engine::{
        build::now_ms,
        error::{EngineError, EngineResult},
    },
    state::AppState,
    telemetry::TimedSend,
};

/// Where the counts are kept, in the data folder.
pub const FILE: &str = "extension-pulls.json";
/// How long a count stands before the Marketplace reads it again.
pub const TTL_MS: u64 = 24 * 60 * 60 * 1000;
/// Counts older than this are dropped the next time the file is written.
const FORGET_MS: u64 = 30 * TTL_MS;
/// The most counts the file keeps. Docker Hub's catalog lists about 120 extensions.
const MAX_KEPT: usize = 2000;
/// Requests to Docker Hub in flight at once.
pub const AT_ONCE: usize = 4;
/// Failures in a row after which Docker Hub counts as unreachable and the rest aren't tried.
const GIVE_UP_AFTER: usize = 2 * AT_ONCE;
/// Counts go to the window at most this often, gathered.
const BATCH: Duration = Duration::from_millis(100);
/// The longest one repository's answer may take.
const TIMEOUT: Duration = Duration::from_secs(10);
/// A repository's answer, its README included, is far smaller than this.
const MAX_BODY: u64 = 1 << 20;
/// Requests left in Docker Hub's rate-limit window that Quayside leaves for Explore's searches and the rest.
pub const RESERVE: u64 = 30;
/// How long to wait after a 429 that doesn't say when to come back.
const BACKOFF: Duration = Duration::from_secs(60);
/// The longest wait Quayside takes from Docker Hub's headers.
const MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// The most repositories one read takes; the catalog stops at 1,000.
const MAX_IMAGES: usize = 1000;

// ───────────── What's kept ─────────────

/// `extension-pulls.json`: each repository's count as Docker Hub last gave it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// By repository, such as `docker/disk-usage-extension`.
    #[serde(default)]
    pub counts: BTreeMap<String, Kept>,
    /// Docker Hub asked Quayside to wait until then (Unix milliseconds) before reading more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest_until_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    /// Docker Hub's `pull_count`, or `None` when Docker Hub has no such repository.
    #[serde(default)]
    pub pulls: Option<u64>,
    pub read_ms: u64,
}

impl Store {
    /// The count read in the last day: `Some(None)` when Docker Hub has none for this repository.
    /// A count from the future (the clock went back) counts as old.
    pub fn fresh(&self, image: &str, now_ms: u64) -> Option<Option<u64>> {
        self.counts.get(image).filter(|k| k.read_ms <= now_ms + 60_000 && now_ms.saturating_sub(k.read_ms) < TTL_MS).map(|k| k.pulls)
    }

    /// When Docker Hub lets Quayside read again, while it's still waiting.
    pub fn resting(&self, now_ms: u64) -> Option<u64> {
        self.rest_until_ms.filter(|until| *until > now_ms && *until <= now_ms + MAX_BACKOFF.as_millis() as u64)
    }

    fn tidy(&mut self, now_ms: u64) {
        self.counts.retain(|_, k| now_ms.saturating_sub(k.read_ms) < FORGET_MS);
        if self.counts.len() > MAX_KEPT {
            let mut by_age: Vec<(u64, String)> = self.counts.iter().map(|(image, k)| (k.read_ms, image.clone())).collect();
            by_age.sort();
            let extra = self.counts.len() - MAX_KEPT;
            for (_, image) in by_age.into_iter().take(extra) {
                self.counts.remove(&image);
            }
        }
    }
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

pub fn load(data_dir: &Path) -> Store {
    crate::persist::load_json(&path(data_dir)).unwrap_or_default()
}

/// Adds what a read learned to the file, with how long Docker Hub asked Quayside to wait.
fn keep(data_dir: &Path, answered: &[(String, Option<u64>)], rest_until_ms: Option<u64>, now_ms: u64) {
    let mut store = load(data_dir);
    if answered.is_empty() && store.rest_until_ms == rest_until_ms {
        return;
    }
    for (image, pulls) in answered {
        store.counts.insert(image.clone(), Kept { pulls: *pulls, read_ms: now_ms });
    }
    store.rest_until_ms = rest_until_ms;
    store.tidy(now_ms);
    let file = path(data_dir);
    let written = serde_json::to_vec_pretty(&store).map_err(std::io::Error::other).and_then(|bytes| crate::persist::write_cache(&file, &bytes));
    if let Err(e) = written {
        crate::telemetry::warn("save extension pulls", file.display(), &e.to_string());
    }
}

// ───────────── The catalog's figure ─────────────

/// The catalog's own figure for an extension, which Docker Hub rounds: "10K+", "1.2K", "600".
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RoundedPulls {
    /// As Docker Hub writes it.
    pub text: String,
    /// What it reads as, for ordering: 10,000 for "10K+".
    pub about: u64,
}

/// Reads the catalog's `pull_count`: a string such as "10K+", or a plain number.
pub fn rounded(value: Option<&Value>) -> Option<RoundedPulls> {
    let text = match value? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.as_u64()?.to_string(),
        _ => return None,
    };
    let plain = !text.is_empty() && text.len() <= 16 && text.chars().all(|c| c.is_ascii_digit() || ".,+KkMmBb".contains(c));
    let about = crate::hub::parse_compact(&text).filter(|_| plain)?;
    Some(RoundedPulls { text, about })
}

/// Fills in the exact counts read in the last day.
pub fn fill(entries: &mut [CatalogEntry], store: &Store, now_ms: u64) {
    for e in entries {
        e.pulls = store.fresh(&e.image, now_ms).flatten();
    }
}

/// The count an entry sorts by: its exact count when Quayside has it, or else the catalog's figure.
pub fn best(entry: &CatalogEntry) -> Option<u64> {
    entry.pulls.or(entry.rounded_pulls.as_ref().map(|r| r.about))
}

/// A Docker Hub repository as the catalog names an extension: `namespace/name`, in lowercase.
pub fn repository(image: &str) -> EngineResult<String> {
    let part = |p: &str| {
        (1..=255).contains(&p.len())
            && p.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
    };
    match image.split_once('/') {
        Some((namespace, name)) if part(namespace) && part(name) => Ok(image.to_string()),
        _ => Err(EngineError::InvalidInput(format!("{} isn't a Docker Hub repository.", image.chars().take(80).collect::<String>()))),
    }
}

// ───────────── Asking Docker Hub ─────────────

/// What Docker Hub said about one repository.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// Its exact count, or `None` when Docker Hub has no such repository.
    Count(Option<u64>),
    /// Docker Hub is limiting requests (429).
    Limited,
    /// Nothing to use: an error, or no answer in time.
    Failed(String),
}

/// One response read: what it says, and how long Docker Hub wants Quayside to wait before asking
/// again, after a 429 or once few requests are left in its window.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub answer: Answer,
    pub rest: Option<Duration>,
}

fn header_u64(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

/// When Docker Hub says to come back: `Retry-After` in seconds, or the end of its rate-limit window.
fn come_back(headers: &HeaderMap, now_s: u64) -> Option<Duration> {
    header_u64(headers, "retry-after")
        .or_else(|| header_u64(headers, "x-ratelimit-reset").map(|reset| reset.saturating_sub(now_s)))
        .map(Duration::from_secs)
        .filter(|d| !d.is_zero())
}

/// Reads one answer from `/v2/repositories/<namespace>/<name>/`, with Docker Hub's rate-limit
/// headers: `x-ratelimit-remaining` and `x-ratelimit-reset` (Unix seconds), and `Retry-After`.
pub fn read_response(status: StatusCode, headers: &HeaderMap, body: Option<&str>, now_s: u64) -> Reading {
    let answer = match status {
        StatusCode::TOO_MANY_REQUESTS => Answer::Limited,
        StatusCode::NOT_FOUND | StatusCode::GONE => Answer::Count(None),
        s if s.is_success() => match body.map(crate::hub::pull_count) {
            Some(Ok(pulls)) => Answer::Count(pulls),
            _ => Answer::Failed("Docker Hub's answer isn't a repository.".into()),
        },
        s => Answer::Failed(format!("Docker Hub answered {s}.")),
    };
    let spent = header_u64(headers, "x-ratelimit-remaining").is_some_and(|left| left <= RESERVE);
    let rest = (answer == Answer::Limited || spent).then(|| come_back(headers, now_s).unwrap_or(BACKOFF).min(MAX_BACKOFF));
    Reading { answer, rest }
}

/// Asks Docker Hub's API at `base` for one repository's exact count.
pub async fn fetch(client: &reqwest::Client, base: &str, image: &str) -> Reading {
    let response = match client.get(format!("{base}/repositories/{image}/")).send_timed().await {
        Ok(r) => r,
        Err(e) => return Reading { answer: Answer::Failed(e.to_string()), rest: None },
    };
    let (status, headers) = (response.status(), response.headers().clone());
    let body = if status.is_success() { crate::http::text_capped(response, MAX_BODY).await.ok() } else { None };
    read_response(status, &headers, body.as_deref(), now_ms() / 1000)
}

/// One repository's exact count, as the window gets it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullCount {
    pub image: String,
    /// Docker Hub's exact count, or `None` when it has none for this repository.
    pub pulls: Option<u64>,
}

/// What reading the counts Quayside lacked came to.
#[derive(Debug, Default)]
pub struct Run {
    pub answered: Vec<(String, Option<u64>)>,
    pub failed: usize,
    /// Repositories left unread because Docker Hub asked Quayside to wait.
    pub held: usize,
    pub rest: Option<Duration>,
    pub cancelled: bool,
}

/// Reads `images` with `fetch`, `at_once` at a time, sending what's answered to `emit` in batches.
/// An answer asking Quayside to wait stops it starting more, and so do failures in a row, as when
/// Docker Hub can't be reached; the requests already sent finish.
pub async fn read_all<F, Fut>(images: Vec<String>, at_once: usize, fetch: F, token: &CancellationToken, mut emit: impl FnMut(Vec<PullCount>) + Send) -> Run
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Reading> + Send + 'static,
{
    let mut run = Run::default();
    let mut queue = images.into_iter();
    let mut flying = tokio::task::JoinSet::new();
    let mut pending: Vec<PullCount> = Vec::new();
    let mut failing = 0;
    let mut tick = tokio::time::interval(BATCH);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        while run.rest.is_none() && failing < GIVE_UP_AFTER && flying.len() < at_once.max(1) {
            let Some(image) = queue.next() else { break };
            let reading = fetch(image.clone());
            flying.spawn(crate::telemetry::propagate(async move { (image, reading.await) }));
        }
        if flying.is_empty() {
            break;
        }
        tokio::select! {
            _ = token.cancelled() => {
                flying.abort_all();
                run.cancelled = true;
                break;
            }
            _ = tick.tick() => {
                if !pending.is_empty() {
                    emit(std::mem::take(&mut pending));
                }
            }
            Some(joined) = flying.join_next() => {
                let Ok((image, reading)) = joined else {
                    run.failed += 1;
                    continue;
                };
                match reading.answer {
                    Answer::Count(pulls) => {
                        failing = 0;
                        pending.push(PullCount { image: image.clone(), pulls });
                        run.answered.push((image, pulls));
                    }
                    Answer::Limited => run.held += 1,
                    Answer::Failed(_) => {
                        failing += 1;
                        run.failed += 1;
                    }
                }
                if let Some(rest) = reading.rest {
                    run.rest = Some(run.rest.map_or(rest, |r| r.max(rest)));
                }
            }
        }
    }
    if !pending.is_empty() {
        emit(pending);
    }
    if !run.cancelled {
        let left = queue.count();
        if run.rest.is_some() { run.held += left } else { run.failed += left }
    }
    run
}

// ───────────── The command ─────────────

/// What a read came to, for the Marketplace's status line.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullsSummary {
    /// Counts Docker Hub answered just now.
    pub read: usize,
    /// Counts answered from the last day's.
    pub cached: usize,
    /// Counts Docker Hub didn't answer: an error, or no answer in time.
    pub failed: usize,
    /// Counts left unread because Docker Hub is limiting requests.
    pub held: usize,
    /// While Docker Hub limits requests, when Quayside may ask it again (Unix milliseconds).
    pub limited_until_ms: Option<u64>,
    pub elapsed_ms: u64,
}

/// One read at a time, so two never ask Docker Hub for the same counts.
static READING: AtomicBool = AtomicBool::new(false);

struct OneAtATime;

impl Drop for OneAtATime {
    fn drop(&mut self) {
        READING.store(false, Ordering::Release);
    }
}

/// Waits for a read already running to finish, so this one answers from what it kept.
async fn one_at_a_time(token: &CancellationToken) -> EngineResult<OneAtATime> {
    loop {
        if READING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            return Ok(OneAtATime);
        }
        tokio::select! {
            _ = token.cancelled() => return Err(EngineError::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(200)) => {}
        }
    }
}

/// Answers from the last day's counts, then reads the rest with `fetch`.
pub async fn counts<F, Fut>(
    data_dir: &Path,
    images: Vec<String>,
    fetch: F,
    token: &CancellationToken,
    mut emit: impl FnMut(Vec<PullCount>) + Send,
) -> EngineResult<PullsSummary>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Reading> + Send + 'static,
{
    let started = Instant::now();
    let _one = one_at_a_time(token).await?;
    let now = now_ms();
    let store = load(data_dir);
    let mut summary = PullsSummary::default();
    let mut known = Vec::new();
    let mut wanted = Vec::new();
    for image in images {
        match store.fresh(&image, now) {
            Some(pulls) => known.push(PullCount { image, pulls }),
            None => wanted.push(image),
        }
    }
    summary.cached = known.len();
    if !known.is_empty() {
        emit(known);
    }
    if let Some(until) = store.resting(now).filter(|_| !wanted.is_empty()) {
        summary.held = wanted.len();
        summary.limited_until_ms = Some(until);
    } else if !wanted.is_empty() {
        let detail = format!("{} repositories", wanted.len());
        let run = crate::telemetry::step("extensions.pull_counts", detail, read_all(wanted, AT_ONCE, fetch, token, &mut emit)).await;
        let rest_until = run.rest.map(|rest| now_ms() + rest.as_millis() as u64);
        keep(data_dir, &run.answered, rest_until, now_ms());
        if run.cancelled {
            return Err(EngineError::Cancelled);
        }
        if let Some(until) = rest_until {
            crate::telemetry::event(
                crate::telemetry::Level::Warn,
                "extensions.pulls_limited",
                format_args!("Docker Hub is limiting requests, so {} extensions keep the catalog's rounded count for now.", run.held),
                &[],
            );
            summary.limited_until_ms = Some(until);
        }
        (summary.read, summary.failed, summary.held) = (run.answered.len(), run.failed, run.held);
    }
    summary.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(summary)
}

/// Exact pull counts for the Marketplace's extensions, by repository, streamed in batches.
#[crate::telemetry::command]
pub async fn extensions_pull_counts(
    state: State<'_, AppState>,
    images: Vec<String>,
    job_id: String,
    on_counts: Channel<Vec<PullCount>>,
) -> EngineResult<PullsSummary> {
    let images: BTreeSet<String> = images.iter().map(|i| repository(i)).collect::<EngineResult<_>>()?;
    if images.len() > MAX_IMAGES {
        return Err(EngineError::InvalidInput(format!("Ask for at most {MAX_IMAGES} extensions' pull counts at once.")));
    }
    let token = state.start_job(&job_id)?;
    let client = crate::hub::client_with(TIMEOUT);
    let result = match client {
        Ok(client) => {
            let fetch = |image: String| {
                let client = client.clone();
                async move { fetch(&client, crate::hub::HUB, &image).await }
            };
            counts(&state.data_dir(), images.into_iter().collect(), fetch, &token, |batch| {
                let _ = on_counts.send(batch);
            })
            .await
        }
        Err(e) => Err(e),
    };
    state.finish_job(&job_id);
    result
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use reqwest::header::{HeaderName, HeaderValue};
    use serde_json::json;

    use super::*;

    const DISK_USAGE: &str = include_str!("../../tests/fixtures/docker-hub/repository-disk-usage-extension.json");
    const NOW_S: u64 = 1_798_601_012;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap())).collect()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-pulls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn count(n: u64) -> Reading {
        Reading { answer: Answer::Count(Some(n)), rest: None }
    }

    #[test]
    fn a_repository_answer_gives_the_exact_count() {
        let ok = headers(&[("x-ratelimit-limit", "180"), ("x-ratelimit-remaining", "179"), ("x-ratelimit-reset", "1798601072")]);
        assert_eq!(read_response(StatusCode::OK, &ok, Some(DISK_USAGE), NOW_S), count(2_482_628));
        // Docker Hub's 404 body, for a repository it doesn't have: nothing to show, and nothing to ask again today.
        let gone = read_response(StatusCode::NOT_FOUND, &ok, Some(r#"{"message":"object not found","errinfo":{}}"#), NOW_S);
        assert_eq!(gone, Reading { answer: Answer::Count(None), rest: None });
        assert_eq!(read_response(StatusCode::OK, &ok, Some(r#"{"name":"x","namespace":"me"}"#), NOW_S).answer, Answer::Count(None));
        for (status, body) in
            [(StatusCode::OK, Some("<html>Cloudflare</html>")), (StatusCode::OK, None), (StatusCode::BAD_GATEWAY, None), (StatusCode::FORBIDDEN, None)]
        {
            assert!(matches!(read_response(status, &ok, body, NOW_S).answer, Answer::Failed(_)), "{status} {body:?}");
        }
    }

    #[test]
    fn docker_hub_asks_quayside_to_wait_after_a_429_or_near_the_end_of_its_window() {
        let limited = |pairs: &[(&str, &str)]| read_response(StatusCode::TOO_MANY_REQUESTS, &headers(pairs), None, NOW_S);
        assert_eq!(limited(&[("retry-after", "30")]), Reading { answer: Answer::Limited, rest: Some(Duration::from_secs(30)) });
        assert_eq!(limited(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "1798601057")]).rest, Some(Duration::from_secs(45)));
        assert_eq!(limited(&[]).rest, Some(BACKOFF), "no word on when: a minute");
        assert_eq!(limited(&[("retry-after", "Wed, 30 Dec 2026 04:00:00 GMT")]).rest, Some(BACKOFF));
        assert_eq!(limited(&[("retry-after", "86400")]).rest, Some(MAX_BACKOFF));
        // The answer still counts when few requests are left, but Quayside stops there.
        let last = read_response(StatusCode::OK, &headers(&[("x-ratelimit-remaining", "12"), ("x-ratelimit-reset", "1798601032")]), Some(DISK_USAGE), NOW_S);
        assert_eq!(last, Reading { answer: Answer::Count(Some(2_482_628)), rest: Some(Duration::from_secs(20)) });
        let plenty = read_response(StatusCode::OK, &headers(&[("x-ratelimit-remaining", "31")]), Some(DISK_USAGE), NOW_S);
        assert_eq!(plenty.rest, None);
    }

    #[test]
    fn the_catalogs_figure_is_kept_as_docker_hub_writes_it() {
        let read = |v: Value| rounded(Some(&v)).map(|r| (r.text, r.about));
        assert_eq!(read(json!("10K+")), Some(("10K+".into(), 10_000)));
        assert_eq!(read(json!(" 1.2K ")), Some(("1.2K".into(), 1_200)));
        assert_eq!(read(json!("600")), Some(("600".into(), 600)));
        assert_eq!(read(json!("1M+")), Some(("1M+".into(), 1_000_000)));
        assert_eq!(read(json!(42)), Some(("42".into(), 42)));
        for bad in [json!(""), json!("+"), json!("K"), json!("<b>9</b>"), json!("1.2.3K"), json!(-3), json!(null), json!({ "n": 1 })] {
            assert_eq!(read(bad.clone()), None, "{bad}");
        }
        assert_eq!(rounded(None), None);
    }

    #[test]
    fn counts_last_a_day_and_are_forgotten_after_a_month() {
        let now = NOW_S * 1000;
        let mut store = Store::default();
        store.counts.insert("a/fresh".into(), Kept { pulls: Some(5), read_ms: now - TTL_MS + 1 });
        store.counts.insert("a/none".into(), Kept { pulls: None, read_ms: now - 1 });
        store.counts.insert("a/stale".into(), Kept { pulls: Some(7), read_ms: now - TTL_MS });
        store.counts.insert("a/ahead".into(), Kept { pulls: Some(9), read_ms: now + 2 * 60_000 });
        store.counts.insert("a/ancient".into(), Kept { pulls: Some(1), read_ms: now - FORGET_MS });
        assert_eq!(store.fresh("a/fresh", now), Some(Some(5)));
        assert_eq!(store.fresh("a/none", now), Some(None));
        assert_eq!(store.fresh("a/stale", now), None);
        assert_eq!(store.fresh("a/ahead", now), None, "a count from the future is read again");
        assert_eq!(store.fresh("a/missing", now), None);
        store.tidy(now);
        assert!(!store.counts.contains_key("a/ancient") && store.counts.contains_key("a/stale"));

        store.rest_until_ms = Some(now + 30_000);
        assert_eq!(store.resting(now), Some(now + 30_000));
        assert_eq!(store.resting(now + 30_000), None);
        store.rest_until_ms = Some(now + 2 * MAX_BACKOFF.as_millis() as u64);
        assert_eq!(store.resting(now), None, "a wait past any Docker Hub asks for came from a clock that moved");

        let mut full = Store::default();
        for i in 0..MAX_KEPT + 5 {
            full.counts.insert(format!("a/{i}"), Kept { pulls: Some(1), read_ms: now - i as u64 });
        }
        full.tidy(now);
        assert_eq!(full.counts.len(), MAX_KEPT);
        assert!(full.counts.contains_key("a/0") && !full.counts.contains_key(&format!("a/{}", MAX_KEPT + 4)), "the oldest go first");
    }

    #[test]
    fn only_docker_hub_repositories_are_asked_about() {
        for good in ["docker/disk-usage-extension", "prakhar1989/dive-in", "spurin/diveintoansible-extension", "a/b.c_d-e"] {
            assert_eq!(repository(good).unwrap(), good);
        }
        for bad in
            ["", "disk-usage", "docker/", "/x", "a/b/c", "a/../b", "../a", "Docker/X", "a/b?x=1", "a/b#c", "a/%2e%2e", "a/.hidden", "a/b c", "localhost:5000/a"]
        {
            assert!(repository(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_shipped_file_still_reads() {
        let store: Store = crate::persist::fixtures::load("v0.12.1/extension-pulls.json");
        let now = store.counts["docker/disk-usage-extension"].read_ms + 60_000;
        assert_eq!(store.fresh("docker/disk-usage-extension", now), Some(Some(2_482_628)));
        assert_eq!(store.fresh("quayside/moved-extension", now), Some(None));
        assert_eq!(store.rest_until_ms, Some(1_798_601_072_000));
    }

    type Fetching = std::pin::Pin<Box<dyn Future<Output = Reading> + Send>>;
    /// The most requests in flight at once.
    type Most = Arc<AtomicUsize>;
    /// The repositories asked about, in order.
    type Asked = Arc<Mutex<Vec<String>>>;

    /// A fetch that answers each repository after its own delay, and records how many requests were
    /// in flight at once and what was asked.
    fn tracked(answer: impl Fn(&str) -> (Duration, Reading) + Send + Sync + 'static) -> (impl Fn(String) -> Fetching, Most, Asked) {
        let flying = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let answer = Arc::new(answer);
        let (most_out, asked_out) = (most.clone(), asked.clone());
        let fetch = move |image: String| {
            let (flying, most, asked, answer) = (flying.clone(), most.clone(), asked.clone(), answer.clone());
            Box::pin(async move {
                asked.lock().unwrap().push(image.clone());
                let now = flying.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                let (delay, reading) = answer(&image);
                tokio::time::sleep(delay).await;
                flying.fetch_sub(1, Ordering::SeqCst);
                reading
            }) as Fetching
        };
        (fetch, most_out, asked_out)
    }

    fn images(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("vendor/ext-{i:02}")).collect()
    }

    const SOON: Duration = Duration::from_millis(2);

    #[tokio::test]
    async fn at_most_a_few_requests_run_at_once() {
        let (fetch, most, asked) = tracked(|image| (Duration::from_millis(15), count(image.len() as u64 * 1000)));
        let mut batches = Vec::new();
        let run = read_all(images(30), AT_ONCE, fetch, &CancellationToken::new(), |b| batches.push(b)).await;
        assert_eq!(most.load(Ordering::SeqCst), AT_ONCE);
        assert_eq!((run.answered.len(), run.failed, run.held, run.rest), (30, 0, 0, None));
        assert_eq!(asked.lock().unwrap().len(), 30, "each repository once");
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), 30);
        assert!(batches.len() < 30, "counts go out gathered, not one message each: {}", batches.len());
    }

    #[tokio::test]
    async fn a_429_stops_the_read_and_the_rest_keep_the_catalogs_figure() {
        // The first repository's 429 comes back before anything else, so nothing past the first four starts.
        let (fetch, _, asked) = tracked(|image| {
            if image == "vendor/ext-00" {
                (Duration::ZERO, Reading { answer: Answer::Limited, rest: Some(Duration::from_secs(40)) })
            } else {
                (Duration::from_millis(40), count(10))
            }
        });
        let mut sent = Vec::new();
        let run = read_all(images(20), AT_ONCE, fetch, &CancellationToken::new(), |b| sent.extend(b)).await;
        assert_eq!(run.rest, Some(Duration::from_secs(40)));
        assert_eq!(asked.lock().unwrap().len(), AT_ONCE, "nothing new starts after the 429");
        assert_eq!((run.answered.len(), run.held, run.failed), (AT_ONCE - 1, 20 - (AT_ONCE - 1), 0));
        assert!(!sent.iter().any(|c| c.image == "vendor/ext-00"), "a limited repository keeps the catalog's figure");
        assert_eq!(sent.len(), run.answered.len());
    }

    #[tokio::test]
    async fn an_unreachable_docker_hub_is_given_up_on_quickly() {
        let (fetch, _, asked) = tracked(|_| (SOON, Reading { answer: Answer::Failed("connection refused".into()), rest: None }));
        let run = read_all(images(100), AT_ONCE, fetch, &CancellationToken::new(), |_| {}).await;
        assert_eq!((run.answered.len(), run.failed), (0, 100));
        assert!(asked.lock().unwrap().len() < GIVE_UP_AFTER + AT_ONCE);
    }

    #[tokio::test]
    async fn a_second_read_answers_from_the_first_and_asks_docker_hub_nothing() {
        let dir = temp_dir("cache");
        let (fetch, _, asked) =
            tracked(|image| (SOON, if image == "vendor/ext-01" { Reading { answer: Answer::Count(None), rest: None } } else { count(1234) }));
        let mut first = Vec::new();
        let summary = counts(&dir, images(3), &fetch, &CancellationToken::new(), |b| first.extend(b)).await.unwrap();
        assert_eq!((summary.read, summary.cached, summary.failed, summary.held, summary.limited_until_ms), (3, 0, 0, 0, None));
        assert_eq!(first.len(), 3);
        assert_eq!(asked.lock().unwrap().len(), 3);

        let mut again = Vec::new();
        let summary = counts(&dir, images(3), &fetch, &CancellationToken::new(), |b| again.extend(b)).await.unwrap();
        assert_eq!((summary.read, summary.cached), (0, 3));
        assert_eq!(asked.lock().unwrap().len(), 3, "nothing asked the second time");
        again.sort_by(|a, b| a.image.cmp(&b.image));
        assert_eq!(again[1], PullCount { image: "vendor/ext-01".into(), pulls: None });
        assert_eq!(again[0].pulls, Some(1234));

        // A day later, they're read again.
        let mut store = load(&dir);
        for kept in store.counts.values_mut() {
            kept.read_ms -= TTL_MS;
        }
        std::fs::write(dir.join(FILE), serde_json::to_vec(&store).unwrap()).unwrap();
        let summary = counts(&dir, images(3), &fetch, &CancellationToken::new(), |_| {}).await.unwrap();
        assert_eq!((summary.read, summary.cached), (3, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn while_docker_hub_limits_requests_nothing_is_asked() {
        let dir = temp_dir("limited");
        let (fetch, _, asked) = tracked(|image| {
            if image == "vendor/ext-00" {
                (Duration::ZERO, count(99))
            } else {
                (Duration::from_millis(20), Reading { answer: Answer::Limited, rest: Some(Duration::from_secs(90)) })
            }
        });
        let summary = counts(&dir, images(12), &fetch, &CancellationToken::new(), |_| {}).await.unwrap();
        let until = summary.limited_until_ms.expect("limited");
        assert!(until > now_ms() + 80_000);
        assert_eq!((summary.read, summary.held), (1, 11));
        let before = asked.lock().unwrap().len();
        let summary = counts(&dir, images(12), &fetch, &CancellationToken::new(), |_| {}).await.unwrap();
        assert_eq!(asked.lock().unwrap().len(), before, "Quayside waits as Docker Hub asked");
        assert_eq!((summary.cached, summary.held, summary.limited_until_ms), (1, 11, Some(until)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_cancelled_read_keeps_what_it_answered() {
        let dir = temp_dir("cancel");
        let token = CancellationToken::new();
        let (fetch, _, _) = tracked(|_| (Duration::from_millis(30), count(5)));
        let stop = token.clone();
        // Cancelled as soon as the first counts reach the window.
        let result = counts(&dir, images(40), &fetch, &token, |_| stop.cancel()).await;
        assert!(matches!(result, Err(EngineError::Cancelled)));
        let kept = load(&dir).counts.len();
        assert!((1..40).contains(&kept), "{kept} kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Docker Hub on 127.0.0.1, answering as the real one does.
    async fn docker_hub() -> String {
        use bytes::Bytes;
        use http_body_util::Full;
        use hyper::{Response, service::service_fn};
        use hyper_util::rt::TokioIo;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v2", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let service = service_fn(|req: hyper::Request<hyper::body::Incoming>| async move {
                        let (status, body, extra): (u16, &str, &[(&str, &str)]) = match req.uri().path() {
                            "/v2/repositories/docker/disk-usage-extension/" => (200, DISK_USAGE, &[]),
                            "/v2/repositories/busy/extension/" => (429, "Too Many Requests", &[("retry-after", "25")]),
                            _ => (404, r#"{"message":"object not found","errinfo":{}}"#, &[]),
                        };
                        let mut response = Response::builder().status(status).header("x-ratelimit-limit", "180").header("x-ratelimit-remaining", "150");
                        for (k, v) in extra {
                            response = response.header(*k, *v);
                        }
                        Ok::<_, std::convert::Infallible>(response.body(Full::new(Bytes::from(body))).unwrap())
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        base
    }

    #[tokio::test]
    async fn reads_a_count_over_http() {
        let base = docker_hub().await;
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(5)).build().unwrap();
        assert_eq!(fetch(&client, &base, "docker/disk-usage-extension").await, count(2_482_628));
        assert_eq!(fetch(&client, &base, "quayside/moved-extension").await.answer, Answer::Count(None));
        assert_eq!(fetch(&client, &base, "busy/extension").await, Reading { answer: Answer::Limited, rest: Some(Duration::from_secs(25)) });
        let closed = {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}/v2", listener.local_addr().unwrap())
        };
        assert!(matches!(fetch(&client, &closed, "docker/disk-usage-extension").await.answer, Answer::Failed(_)));
    }

    #[test]
    fn cached_counts_fill_the_catalog_and_order_it() {
        let entry = |image: &str, figure: &str| CatalogEntry {
            image: image.into(),
            title: image.into(),
            publisher: String::new(),
            description: String::new(),
            logo: None,
            pulls: None,
            rounded_pulls: rounded(Some(&json!(figure))),
            reviewed: false,
            categories: Vec::new(),
        };
        let mut entries = vec![entry("docker/disk-usage-extension", "100K+"), entry("me/popular", "500K+"), entry("me/new", "1.2K")];
        let now = NOW_S * 1000;
        let mut store = Store::default();
        store.counts.insert("docker/disk-usage-extension".into(), Kept { pulls: Some(2_482_628), read_ms: now - 1000 });
        store.counts.insert("me/new".into(), Kept { pulls: Some(1_234), read_ms: now - TTL_MS - 1 });
        fill(&mut entries, &store, now);
        assert_eq!(entries.iter().map(|e| e.pulls).collect::<Vec<_>>(), [Some(2_482_628), None, None], "a stale count isn't shown");
        entries.sort_by_key(|e| std::cmp::Reverse(best(e)));
        assert_eq!(entries.iter().map(|e| e.image.as_str()).collect::<Vec<_>>(), ["docker/disk-usage-extension", "me/popular", "me/new"]);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Reads Disk Usage's exact count from Docker Hub, as the Marketplace does. Its name starts with
    /// `docker_` so live.yml's Docker job (`--ignored "::docker"`) runs it:
    /// `cargo test --lib -- --ignored extensions::pulls::live --nocapture` from `src-tauri`.
    #[tokio::test]
    #[ignore = "live: reads Docker Hub"]
    async fn docker_hub_gives_an_extensions_exact_pull_count() {
        let client = crate::hub::client_with(TIMEOUT).unwrap();
        let mut reading = fetch(&client, crate::hub::HUB, "docker/disk-usage-extension").await;
        if let (Answer::Limited, Some(rest)) = (&reading.answer, reading.rest) {
            tokio::time::sleep(rest.min(Duration::from_secs(65))).await;
            reading = fetch(&client, crate::hub::HUB, "docker/disk-usage-extension").await;
        }
        let Answer::Count(Some(pulls)) = reading.answer else { panic!("{reading:?}") };
        // Docker Hub's catalog rounds this one to "100K+"; the repository has the real count.
        assert!(pulls > 100_000, "{pulls}");
        println!("docker/disk-usage-extension has {pulls} pulls; Docker Hub asked for a rest of {:?}", reading.rest);
    }
}
