//! What answers at an endpoint, asked the way a browser would and no harder: a TCP connect, then
//! GET / over HTTP, then over HTTPS, always to a loopback address and never through a proxy
//! (`http::Purpose::Loopback`). One second covers the whole answer, and at most eight addresses
//! are asked at once. Answers are kept for 55 seconds, so the Ports page reopening or its list
//! refreshing doesn't ask again; the page itself asks once a minute while it's open.
//!
//! A connection that's accepted and then closed without a byte is told apart from a server that
//! waits for its client to speak first (a database) by opening one more connection and saying
//! nothing: an engine's port forwarder with nothing listening behind it hangs up at once.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use regex::Regex;
use reqwest::{Url, header};
use serde::Serialize;
use tokio::{
    io::AsyncReadExt,
    net::TcpStream,
    sync::Semaphore,
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};

use crate::{
    engine::error::{EngineError, EngineResult},
    http::{self, Purpose},
    locks::LockExt,
};

/// The whole answer, from the first connect to the page's title.
pub const TIMEOUT: Duration = Duration::from_secs(1);
/// Addresses asked at once, across every caller.
pub const AT_ONCE: usize = 8;
/// The most addresses one call asks about.
pub const MAX_CHECKS: usize = 64;
/// How long an answer is reused.
const FRESH: Duration = Duration::from_secs(55);
/// How much of a page is read looking for its title.
const PAGE_BYTES: usize = 64 << 10;
const MAX_TITLE: usize = 120;
const MAX_BANNER: usize = 80;
/// Redirects to the same address followed, so a page that sends `/` to `/login` shows its title.
const MAX_REDIRECTS: usize = 3;
/// How long a quiet connection is watched for a hang-up or a server's first words.
const QUIET: Duration = Duration::from_millis(250);

static GATE: Semaphore = Semaphore::const_new(AT_ONCE);
static CACHE: LazyLock<Mutex<HashMap<SocketAddr, (Instant, Probe)>>> = LazyLock::new(Default::default);
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title\b[^>]*>(.*?)</title\s*>").expect("title pattern"));

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    /// The address asked, as `Endpoint::check` names it.
    pub check: String,
    pub answer: Answer,
    /// How long the answer took.
    pub ms: u32,
    /// When it was asked, in milliseconds since 1970.
    pub checked_ms: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Answer {
    /// A web server. `landed` is the path a same-address redirect led to; `redirect` is where a
    /// redirect elsewhere points, which isn't followed.
    Http { status: u16, title: Option<String>, content_type: Option<String>, landed: Option<String>, redirect: Option<String> },
    /// It speaks TLS. `trusted` is false when its certificate doesn't check out for localhost,
    /// so a browser warns; nothing more is read then.
    Https { status: Option<u16>, title: Option<String>, trusted: bool, redirect: Option<String> },
    /// It accepts connections and answers, but not with HTTP: a database, a gRPC server. `banner`
    /// is the first line a server that speaks first sends; `slow` means it didn't finish
    /// answering within the second.
    Tcp { banner: Option<String>, slow: bool },
    /// It accepted the connection, then closed it without a byte: usually an engine's port
    /// forwarder with nothing listening behind it.
    NoReply,
    /// Nothing listens there.
    Closed,
}

/// The loopback addresses to ask, checked: an agent or the window may only have Quayside ask
/// this computer's loopback.
pub fn parse_checks(checks: &[String]) -> EngineResult<Vec<SocketAddr>> {
    if checks.len() > MAX_CHECKS {
        return Err(EngineError::InvalidInput(format!("Quayside checks at most {MAX_CHECKS} addresses at once.")));
    }
    checks
        .iter()
        .map(|c| {
            let addr: SocketAddr = c.trim().parse().map_err(|_| EngineError::InvalidInput(format!("{c} isn't an IP address and port.")))?;
            if !addr.ip().is_loopback() || addr.port() == 0 {
                return Err(EngineError::InvalidInput(format!("Quayside only checks ports on this computer's loopback address, and {c} isn't one.")));
            }
            Ok(addr)
        })
        .collect()
}

/// What answers at each of `targets`, in order. Answers from the last 55 seconds are reused
/// unless `fresh` is set.
pub async fn probe_all(targets: &[SocketAddr], fresh: bool) -> Vec<Probe> {
    let mut found: HashMap<SocketAddr, Probe> = HashMap::new();
    if !fresh {
        let cache = CACHE.lock_safe();
        for t in targets {
            if let Some((_, probe)) = cache.get(t).filter(|(at, _)| at.elapsed() < FRESH) {
                found.insert(*t, probe.clone());
            }
        }
    }
    let mut asking = JoinSet::new();
    let mut queued = Vec::new();
    for t in targets.iter().copied() {
        if found.contains_key(&t) || queued.contains(&t) {
            continue;
        }
        queued.push(t);
        asking.spawn(crate::telemetry::propagate(async move {
            // The gate is never closed, so a permit always comes.
            let _permit = GATE.acquire().await.ok();
            (t, probe(t).await)
        }));
    }
    let mut asked = Vec::new();
    while let Some(done) = asking.join_next().await {
        if let Ok((t, probe)) = done {
            asked.push((t, probe));
        }
    }
    {
        let mut cache = CACHE.lock_safe();
        cache.retain(|_, (at, _)| at.elapsed() < FRESH * 4);
        for (t, probe) in &asked {
            cache.insert(*t, (Instant::now(), probe.clone()));
        }
    }
    found.extend(asked);
    targets.iter().filter_map(|t| found.get(t).cloned()).collect()
}

async fn probe(target: SocketAddr) -> Probe {
    let started = Instant::now();
    let answer = ask(target, started + TIMEOUT).await;
    Probe {
        check: target.to_string(),
        answer,
        ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        checked_ms: crate::engine::build::now_ms(),
    }
}

async fn ask(target: SocketAddr, deadline: Instant) -> Answer {
    // Windows retries a refused loopback connect for about a second, so a connect that hasn't
    // finished by the deadline means nothing listens there too.
    match timeout_at(deadline, TcpStream::connect(target)).await {
        Ok(Ok(stream)) => drop(stream),
        _ => return Answer::Closed,
    }
    let plain = match Url::parse(&format!("http://{target}/")) {
        Ok(url) => get(url, deadline).await,
        Err(_) => return Answer::Closed,
    };
    let failed = match plain {
        Ok(page) => {
            return Answer::Http { status: page.status, title: page.title, content_type: page.content_type, landed: page.landed, redirect: page.redirect };
        }
        Err(e) => Failed::of(&e),
    };
    if failed == Failed::Slow {
        return Answer::Tcp { banner: None, slow: true };
    }
    // `localhost`, so a development certificate made for it checks out.
    if let Ok(url) = Url::parse(&format!("https://localhost:{}/", target.port())) {
        match get(url, deadline).await {
            Ok(page) => return Answer::Https { status: Some(page.status), title: page.title, trusted: true, redirect: page.redirect },
            Err(e) if spoke_tls(&e) => return Answer::Https { status: None, title: None, trusted: false, redirect: None },
            Err(_) => {}
        }
    }
    match (failed, quietly(target, deadline).await) {
        (Failed::Empty, Quiet::HungUp) => Answer::NoReply,
        (_, Quiet::Spoke(banner)) => Answer::Tcp { banner, slow: false },
        _ => Answer::Tcp { banner: None, slow: false },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failed {
    /// Connected, and no whole answer came within the second.
    Slow,
    /// Connected, then the connection closed with no answer, or part of one.
    Empty,
    /// Connected, and what came back wasn't HTTP.
    Garbled,
}

impl Failed {
    fn of(e: &reqwest::Error) -> Self {
        if e.is_timeout() {
            return Failed::Slow;
        }
        let mut source: Option<&(dyn std::error::Error + 'static)> = Some(e);
        while let Some(err) = source {
            if let Some(h) = err.downcast_ref::<hyper::Error>() {
                if h.is_incomplete_message() || h.is_closed() || h.is_canceled() {
                    return Failed::Empty;
                }
                if h.is_parse() || h.is_parse_status() {
                    return Failed::Garbled;
                }
            }
            if let Some(io) = err.downcast_ref::<std::io::Error>()
                && matches!(
                    io.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::BrokenPipe
                )
            {
                return Failed::Empty;
            }
            source = err.source();
        }
        if e.is_connect() { Failed::Empty } else { Failed::Garbled }
    }
}

/// Whether the failed HTTPS request got as far as TLS: a certificate or an alert means the port
/// speaks it; a reply that isn't a TLS record means it doesn't.
fn spoke_tls(e: &reqwest::Error) -> bool {
    let tls = |error: &rustls::Error| !matches!(error, rustls::Error::InvalidMessage(_) | rustls::Error::General(_) | rustls::Error::HandshakeNotComplete);
    let mut text = String::new();
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = source {
        if let Some(error) = err.downcast_ref::<rustls::Error>() {
            return tls(error);
        }
        if let Some(error) = err.downcast_ref::<std::io::Error>().and_then(|io| io.get_ref()).and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
            return tls(error);
        }
        text.push_str(&err.to_string().to_ascii_lowercase());
        source = err.source();
    }
    text.contains("invalid peer certificate") || text.contains("received fatal alert")
}

enum Quiet {
    /// Closed without a byte.
    HungUp,
    /// Sent something first, with its first line when that reads as text.
    Spoke(Option<String>),
    /// Kept the connection open, waiting for its client, or there wasn't time to tell.
    Waits,
}

/// Connects again and says nothing.
async fn quietly(target: SocketAddr, deadline: Instant) -> Quiet {
    let watch = || deadline.saturating_duration_since(Instant::now()).min(QUIET);
    let Ok(Ok(mut stream)) = timeout(watch(), TcpStream::connect(target)).await else { return Quiet::Waits };
    let mut first = [0u8; 256];
    match timeout(watch(), stream.read(&mut first)).await {
        Ok(Ok(0)) | Ok(Err(_)) => Quiet::HungUp,
        Ok(Ok(n)) => Quiet::Spoke(banner(&first[..n])),
        Err(_) => Quiet::Waits,
    }
}

/// The first line a server sent, when it's text: `SSH-2.0-OpenSSH_9.6`.
fn banner(bytes: &[u8]) -> Option<String> {
    let line = bytes.split(|b| *b == b'\n' || *b == b'\r').next()?;
    let readable = line.iter().filter(|b| b.is_ascii_graphic() || **b == b' ').count();
    if line.len() < 4 || readable * 10 < line.len() * 9 {
        return None;
    }
    let text: String = String::from_utf8_lossy(line).chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
    Some(shorten(text.trim(), MAX_BANNER))
}

struct Page {
    status: u16,
    title: Option<String>,
    content_type: Option<String>,
    landed: Option<String>,
    redirect: Option<String>,
}

/// GET with whatever time is left, following redirects that stay on the same address.
async fn get(start: Url, deadline: Instant) -> Result<Page, reqwest::Error> {
    let client = http::client(Purpose::Loopback(TIMEOUT))?;
    let mut url = start;
    let mut hops = 0;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let response = client
            .get(url.clone())
            .timeout(left)
            .header(header::ACCEPT, "text/html,application/xhtml+xml,*/*;q=0.8")
            // Each probe is a connection of its own, so none sits idle in a pool against a dev server.
            .header(header::CONNECTION, "close")
            .send()
            .await?;
        let status = response.status().as_u16();
        let landed = (hops > 0).then(|| path_of(&url));
        if response.status().is_redirection() {
            let next = response.headers().get(header::LOCATION).and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
            match next {
                Some(next) if same_origin(&next, &url) && hops < MAX_REDIRECTS => {
                    url = next;
                    hops += 1;
                    continue;
                }
                next => {
                    let redirect = next.map(|n| if same_origin(&n, &url) { path_of(&n) } else { n.to_string() });
                    return Ok(Page { status, title: None, content_type: None, landed, redirect });
                }
            }
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(';').next().unwrap_or_default().trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());
        let title = if content_type.as_deref().is_none_or(|t| t.contains("html")) { read_title(response, deadline).await } else { None };
        return Ok(Page { status, title, content_type, landed, redirect: None });
    }
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme() && a.host_str() == b.host_str() && a.port_or_known_default() == b.port_or_known_default()
}

fn path_of(url: &Url) -> String {
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    }
}

async fn read_title(mut response: reqwest::Response, deadline: Instant) -> Option<String> {
    let mut page: Vec<u8> = Vec::new();
    while page.len() < PAGE_BYTES {
        let Ok(Ok(Some(chunk))) = timeout_at(deadline, response.chunk()).await else { break };
        page.extend_from_slice(&chunk[..chunk.len().min(PAGE_BYTES - page.len())]);
        if page.windows(8).any(|w| w.eq_ignore_ascii_case(b"</title>")) {
            break;
        }
    }
    title(&String::from_utf8_lossy(&page))
}

/// A page's title as a browser's tab shows it: entities decoded, white space collapsed, and
/// characters that hide or reorder text dropped.
pub fn title(html: &str) -> Option<String> {
    let raw = TITLE.captures(html)?.get(1)?.as_str();
    let decoded = decode(raw);
    let text: String = decoded.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control() && !hides(*c)).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| shorten(text, MAX_TITLE))
}

/// Bidirectional overrides and isolates, and zero-width characters.
fn hides(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200B}'..='\u{200F}' | '\u{FEFF}')
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// HTML character references: the named ones titles use, and numeric ones.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "middot" => Some('·'),
                "bull" => Some('•'),
                "hellip" => Some('…'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "trade" => Some('™'),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
    };

    use super::*;

    /// A server on 127.0.0.1 that hands each connection to `serve`.
    async fn server<F, Fut>(serve: F) -> SocketAddr
    where
        F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let serve = Arc::new(serve);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream));
            }
        });
        addr
    }

    /// Answers each request by its path, from `pages`: (path, the whole response).
    async fn web(pages: Vec<(&'static str, String)>) -> SocketAddr {
        let pages = Arc::new(pages);
        server(move |mut stream| {
            let pages = pages.clone();
            async move {
                let mut request = vec![0u8; 4096];
                let n = stream.read(&mut request).await.unwrap_or(0);
                let line = String::from_utf8_lossy(&request[..n]).lines().next().unwrap_or_default().to_string();
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let reply = pages
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, r)| r.clone())
                    .unwrap_or_else(|| "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".into());
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        })
        .await
    }

    fn html(status: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\r\n{body}", body.len())
    }

    async fn ask_one(addr: SocketAddr) -> Answer {
        probe_all(&[addr], true).await.remove(0).answer
    }

    #[test]
    fn titles_read_as_a_browser_tab_shows_them() {
        assert_eq!(title("<html><head><TITLE lang=en>\n  Shop &amp; Co\t&#8211; Home </TITLE>").as_deref(), Some("Shop & Co – Home"));
        assert_eq!(title("<title>Grafana &#x2022; \u{202E}gnol</title>").as_deref(), Some("Grafana • gnol"));
        assert_eq!(title("<title>&unknown; &lt;b&gt;</title>").as_deref(), Some("&unknown; <b>"));
        assert_eq!(title("<title>   </title>"), None);
        assert_eq!(title("<p>no title</p>"), None);
        let long = format!("<title>{}</title>", "x".repeat(400));
        assert_eq!(title(&long).map(|t| t.chars().count()), Some(MAX_TITLE));
    }

    #[test]
    fn only_loopback_addresses_are_asked() {
        assert_eq!(parse_checks(&["127.0.0.1:8080".into(), "[::1]:3000".into()]).unwrap().len(), 2);
        for bad in ["192.168.1.20:80", "localhost:80", "example.com:443", "127.0.0.1:0", "8080"] {
            assert!(parse_checks(&[bad.into()]).is_err(), "{bad}");
        }
        assert!(parse_checks(&vec!["127.0.0.1:80".to_string(); MAX_CHECKS + 1]).is_err());
    }

    #[test]
    fn banners_are_text_only() {
        assert_eq!(banner(b"SSH-2.0-OpenSSH_9.6\r\n").as_deref(), Some("SSH-2.0-OpenSSH_9.6"));
        assert_eq!(banner(b"\x4a\x00\x00\x00\x0a8.4.0\x00\x08\x00\x00\x00"), None, "MySQL's greeting is binary");
    }

    #[tokio::test]
    async fn a_web_page_answers_with_its_title() {
        let addr = web(vec![("/", html("200 OK", "<html><head><title>Shop &amp; Co</title></head><body>hi</body></html>"))]).await;
        assert_eq!(
            ask_one(addr).await,
            Answer::Http { status: 200, title: Some("Shop & Co".into()), content_type: Some("text/html".into()), landed: None, redirect: None }
        );
    }

    #[tokio::test]
    async fn redirects_on_the_same_address_are_followed_and_others_are_named() {
        let login = web(vec![
            ("/", "HTTP/1.1 302 Found\r\nlocation: /login?next=%2F\r\ncontent-length: 0\r\n\r\n".into()),
            ("/login?next=%2F", html("200 OK", "<title>Sign in</title>")),
        ])
        .await;
        assert_eq!(
            ask_one(login).await,
            Answer::Http {
                status: 200,
                title: Some("Sign in".into()),
                content_type: Some("text/html".into()),
                landed: Some("/login?next=%2F".into()),
                redirect: None
            }
        );
        let away = web(vec![("/", "HTTP/1.1 307 Temporary Redirect\r\nlocation: https://localhost:5001/\r\ncontent-length: 0\r\n\r\n".into())]).await;
        assert_eq!(
            ask_one(away).await,
            Answer::Http { status: 307, title: None, content_type: None, landed: None, redirect: Some("https://localhost:5001/".into()) }
        );
    }

    #[tokio::test]
    async fn an_api_answers_with_its_status_and_type() {
        let addr =
            web(vec![("/", "HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\ncontent-length: 21\r\n\r\n{\"error\":\"not found\"}".into())]).await;
        assert_eq!(ask_one(addr).await, Answer::Http { status: 404, title: None, content_type: Some("application/json".into()), landed: None, redirect: None });
    }

    #[tokio::test]
    async fn tls_is_https_and_an_unknown_authority_is_untrusted() {
        let (addr, _) = crate::http::inspect::tests::tls_server("localhost").await;
        assert_eq!(ask_one(addr).await, Answer::Https { status: None, title: None, trusted: false, redirect: None });
    }

    #[tokio::test]
    async fn a_server_that_speaks_first_is_tcp_with_its_banner() {
        let addr = server(|mut stream| async move {
            let _ = stream.write_all(b"SSH-2.0-Quayside_Test\r\n").await;
            let mut sink = [0u8; 1024];
            while matches!(stream.read(&mut sink).await, Ok(n) if n > 0) {}
        })
        .await;
        assert_eq!(ask_one(addr).await, Answer::Tcp { banner: Some("SSH-2.0-Quayside_Test".into()), slow: false });
    }

    #[tokio::test]
    async fn a_forwarder_with_nothing_behind_it_gives_no_reply() {
        let addr = server(|stream| async move { drop(stream) }).await;
        assert_eq!(ask_one(addr).await, Answer::NoReply);
    }

    #[tokio::test]
    async fn a_server_that_never_answers_is_slow_tcp() {
        let addr = server(|mut stream| async move {
            let mut sink = [0u8; 1024];
            while matches!(stream.read(&mut sink).await, Ok(n) if n > 0) {}
        })
        .await;
        let started = std::time::Instant::now();
        assert_eq!(ask_one(addr).await, Answer::Tcp { banner: None, slow: true });
        // It gives up at its timeout instead of waiting on the server. How close to the timeout
        // depends on how busy the machine is, so the tight bound is held with QUAYSIDE_LIVE_BUDGETS.
        let tight = std::env::var_os("QUAYSIDE_LIVE_BUDGETS").is_some();
        let bound = TIMEOUT + if tight { Duration::from_millis(500) } else { Duration::from_secs(5) };
        assert!(started.elapsed() < bound, "{:?}", started.elapsed());
    }

    #[tokio::test]
    async fn nothing_listening_is_closed_and_answers_are_reused_until_asked_fresh() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        assert_eq!(ask_one(addr).await, Answer::Closed);

        let live = web(vec![("/", html("200 OK", "<title>One</title>"))]).await;
        let first = probe_all(&[live], false).await.remove(0);
        let again = probe_all(&[live], false).await.remove(0);
        assert_eq!(first.checked_ms, again.checked_ms, "reused within 55 seconds");
        assert!(matches!(first.answer, Answer::Http { status: 200, .. }));
        assert_eq!(probe_all(&[live, live], false).await.len(), 2, "one answer per address asked, in order");
    }

    #[tokio::test]
    async fn at_most_eight_are_asked_at_once() {
        let open = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let mut addrs = Vec::new();
        for _ in 0..12 {
            let (open, most) = (open.clone(), most.clone());
            addrs.push(
                server(move |mut stream| {
                    let (open, most) = (open.clone(), most.clone());
                    async move {
                        let mut request = [0u8; 1024];
                        // The connect that only checks something listens sends nothing.
                        if !matches!(stream.read(&mut request).await, Ok(n) if n > 0) {
                            return;
                        }
                        let now = open.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(now, Ordering::SeqCst);
                        while matches!(stream.read(&mut request).await, Ok(n) if n > 0) {}
                        open.fetch_sub(1, Ordering::SeqCst);
                    }
                })
                .await,
            );
        }
        let started = std::time::Instant::now();
        let answers = probe_all(&addrs, true).await;
        assert_eq!(answers.len(), 12);
        assert!(answers.iter().all(|p| p.answer == Answer::Tcp { banner: None, slow: true }), "{answers:?}");
        assert!(most.load(Ordering::SeqCst) <= AT_ONCE, "{} at once", most.load(Ordering::SeqCst));
        // Two rounds of eight and four, each cut off at the timeout.
        assert!(started.elapsed() < TIMEOUT * 2 + Duration::from_secs(1), "{:?}", started.elapsed());
    }
}
