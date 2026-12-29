//! `quayside.net.fetch`: HTTP from an extension's page, only to the hosts it was granted, after
//! every redirect too, and through Quayside's network settings (the proxy for each address and the
//! certificates added in Settings > Network). The page itself can't reach the network: its
//! Content-Security-Policy allows only its own origin.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex},
    time::Duration,
};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use super::{bridge::CallError, manifest::host_allowed};
use crate::locks::LockExt;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REDIRECTS: usize = 5;
const MAX_REQUEST_BODY: usize = 1 << 20;
const MAX_RESPONSE_BODY: u64 = 4 << 20;
/// Headers a page can't set: the client sets them itself, or they're a proxy's.
const REFUSED_HEADERS: [&str; 10] =
    ["host", "content-length", "connection", "transfer-encoding", "upgrade", "te", "trailer", "keep-alive", "proxy-authorization", "proxy-connection"];
const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// Where it ended up, after redirects.
    pub url: String,
    pub status: u16,
    pub status_text: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    /// `text`, or `base64` for a body that isn't UTF-8.
    pub encoding: &'static str,
}

/// A redirect to somewhere the extension wasn't granted.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "redirected to {}", self.0)
    }
}

impl std::error::Error for Refused {}

fn invalid(message: impl Into<String>) -> CallError {
    CallError::new("invalid", message)
}

/// Clients by the hosts they may reach and the network settings' generation, so each call doesn't
/// build a client of its own.
static CLIENTS: LazyLock<Mutex<HashMap<(String, u64), reqwest::Client>>> = LazyLock::new(Default::default);

fn client(
    hosts: &[String],
    configure: &(dyn Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder + Sync),
    generation: Option<u64>,
) -> Result<reqwest::Client, CallError> {
    let key = (hosts.join(","), generation.unwrap_or(0));
    if generation.is_some()
        && let Some(client) = CLIENTS.lock_safe().get(&key)
    {
        return Ok(client.clone());
    }
    let allowed = hosts.to_vec();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(Refused("too many places".into()));
        }
        let web = matches!(attempt.url().scheme(), "http" | "https");
        match attempt.url().host_str() {
            Some(host) if web && host_allowed(host, allowed.iter().map(String::as_str)) => attempt.follow(),
            other => {
                let to = other.map(str::to_string).unwrap_or_else(|| attempt.url().scheme().to_string());
                attempt.error(Refused(to))
            }
        }
    });
    let client = configure(reqwest::Client::builder().user_agent(crate::http::USER_AGENT).redirect(policy))
        .build()
        .map_err(|e| CallError::new("failed", format!("Quayside couldn't make an HTTP client: {e}")))?;
    if generation.is_some() {
        let mut clients = CLIENTS.lock_safe();
        clients.retain(|(_, g), _| Some(*g) == generation);
        clients.insert(key, client.clone());
    }
    Ok(client)
}

/// Why a request failed: a redirect somewhere it may not go, or the network.
fn failure(e: reqwest::Error) -> CallError {
    let mut source = std::error::Error::source(&e);
    while let Some(s) = source {
        if let Some(Refused(to)) = s.downcast_ref::<Refused>() {
            return CallError::new("permission", format!("The answer redirected to {to}, which this extension wasn't allowed to reach."));
        }
        source = s.source();
    }
    if e.is_timeout() {
        return CallError::new("failed", "The request took too long, so Quayside stopped it.");
    }
    CallError::new("failed", format!("The request failed: {}", crate::mcp::redact::line(&e.to_string())))
}

/// Sends a request through Quayside's network settings.
pub async fn fetch(hosts: &[String], req: Request) -> Result<Response, CallError> {
    let generation = crate::http::config().generation;
    fetch_with(hosts, req, &crate::http::configure, Some(generation)).await
}

/// `fetch`, with the client's network settings from `configure` (tests leave out the system's
/// proxy), and cached for the settings' `generation` when there is one.
pub async fn fetch_with(
    hosts: &[String],
    req: Request,
    configure: &(dyn Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder + Sync),
    generation: Option<u64>,
) -> Result<Response, CallError> {
    let url = reqwest::Url::parse(req.url.trim()).map_err(|_| invalid("net.fetch takes a full web address, like https://api.github.com/."))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("net.fetch reaches http and https addresses only."));
    }
    let host = url.host_str().ok_or_else(|| invalid("That address has no host."))?;
    if !host_allowed(host, hosts.iter().map(String::as_str)) {
        return Err(CallError::new("permission", format!("This extension wasn't allowed to reach {host}.")));
    }
    let method = req.method.as_deref().unwrap_or("GET").to_ascii_uppercase();
    if !METHODS.contains(&method.as_str()) {
        return Err(invalid(format!("net.fetch sends {}, not {}.", METHODS.join(", "), method.chars().take(20).collect::<String>())));
    }
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| invalid("That isn't an HTTP method."))?;
    let timeout = req.timeout_ms.map(Duration::from_millis).unwrap_or(DEFAULT_TIMEOUT).clamp(Duration::from_millis(100), MAX_TIMEOUT);
    let mut builder = client(hosts, configure, generation)?.request(method, url).timeout(timeout);
    for (name, value) in &req.headers {
        let lower = name.to_ascii_lowercase();
        if REFUSED_HEADERS.contains(&lower.as_str()) {
            return Err(invalid(format!("net.fetch can't set {name}.")));
        }
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| invalid(format!("{} isn't a header name.", name.chars().take(40).collect::<String>())))?;
        let value = reqwest::header::HeaderValue::from_str(value).map_err(|_| invalid(format!("{name}'s value isn't one a header can have.")))?;
        builder = builder.header(name, value);
    }
    if let Some(body) = req.body {
        if body.len() > MAX_REQUEST_BODY {
            return Err(invalid(format!("A request's body can be at most {} MB.", MAX_REQUEST_BODY >> 20)));
        }
        builder = builder.body(body);
    }
    let response = builder.send().await.map_err(failure)?;
    let status = response.status();
    let url = response.url().to_string();
    let headers = response
        .headers()
        .iter()
        .filter(|(name, _)| *name != reqwest::header::SET_COOKIE)
        .filter_map(|(name, value)| value.to_str().ok().map(|v| (name.as_str().to_string(), v.to_string())))
        .collect();
    let bytes = crate::http::read_capped(response, MAX_RESPONSE_BODY).await.map_err(|e| match e {
        crate::http::BodyError::TooLarge(_) => {
            CallError::new("failed", format!("The answer is larger than the {} MB net.fetch reads.", MAX_RESPONSE_BODY >> 20))
        }
        other => CallError::new("failed", format!("The answer couldn't be read: {other}")),
    })?;
    let (body, encoding) = match String::from_utf8(bytes) {
        Ok(text) => (text, "text"),
        Err(e) => (base64::engine::general_purpose::STANDARD.encode(e.as_bytes()), "base64"),
    };
    Ok(Response { url, status: status.as_u16(), status_text: status.canonical_reason().unwrap_or_default().to_string(), headers, body, encoding })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use bytes::Bytes;
    use http_body_util::Full;
    use hyper::{Request as HttpRequest, Response as HttpResponse, StatusCode, body::Incoming};

    use super::*;

    /// `/ok` answers; `/hop` redirects to `/ok` on the same host; `/away` redirects to `localhost`;
    /// `/echo` says which headers arrived; `/bin` answers with bytes that aren't text.
    fn site(_: &Path, req: &HttpRequest<Incoming>) -> HttpResponse<Full<Bytes>> {
        let port = req.headers().get("host").and_then(|h| h.to_str().ok()).and_then(|h| h.rsplit_once(':')).map(|(_, p)| p.to_string()).unwrap_or_default();
        let redirect = |to: String| HttpResponse::builder().status(StatusCode::FOUND).header("Location", to).body(Full::new(Bytes::new())).unwrap();
        match req.uri().path() {
            "/ok" => HttpResponse::builder()
                .header("Content-Type", "application/json")
                .header("Set-Cookie", "a=b")
                .body(Full::new(Bytes::from_static(b"{\"ok\":true}")))
                .unwrap(),
            "/hop" => redirect("/ok".into()),
            "/away" => redirect(format!("http://localhost:{port}/ok")),
            "/echo" => {
                let seen = req.headers().get("x-quayside-test").and_then(|v| v.to_str().ok()).unwrap_or("none").to_string();
                HttpResponse::new(Full::new(Bytes::from(seen)))
            }
            "/bin" => HttpResponse::new(Full::new(Bytes::from_static(&[0xff, 0xfe, 0x00]))),
            _ => HttpResponse::builder().status(StatusCode::NOT_FOUND).body(Full::new(Bytes::new())).unwrap(),
        }
    }

    fn get(url: String) -> Request {
        Request { url, method: None, headers: BTreeMap::new(), body: None, timeout_ms: Some(5000) }
    }

    fn direct(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        builder.no_proxy()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fetch_follows_redirects_only_to_granted_hosts() {
        let port = crate::extensions::server::serve_loopback(Path::new("."), site).await.unwrap();
        let hosts = vec!["127.0.0.1".to_string()];
        let base = format!("http://127.0.0.1:{port}");

        let ok = fetch_with(&hosts, get(format!("{base}/ok")), &direct, None).await.unwrap();
        assert_eq!((ok.status, ok.body.as_str(), ok.encoding), (200, "{\"ok\":true}", "text"));
        assert_eq!(ok.headers.get("content-type").map(String::as_str), Some("application/json"));
        assert!(!ok.headers.contains_key("set-cookie"), "a page has no use for cookies");

        let hop = fetch_with(&hosts, get(format!("{base}/hop")), &direct, None).await.unwrap();
        assert_eq!((hop.status, hop.url.as_str()), (200, format!("{base}/ok").as_str()), "a redirect on a granted host is followed");

        let away = fetch_with(&hosts, get(format!("{base}/away")), &direct, None).await.unwrap_err();
        assert_eq!(away.code, "permission");
        assert_eq!(away.message, "The answer redirected to localhost, which this extension wasn't allowed to reach.");

        let other = fetch_with(&hosts, get(format!("http://localhost:{port}/ok")), &direct, None).await.unwrap_err();
        assert_eq!(other.code, "permission", "nor is a host it wasn't granted reached directly");

        let mut header = get(format!("{base}/echo"));
        header.headers.insert("X-Quayside-Test".into(), "yes".into());
        assert_eq!(fetch_with(&hosts, header, &direct, None).await.unwrap().body, "yes");

        let bin = fetch_with(&hosts, get(format!("{base}/bin")), &direct, None).await.unwrap();
        assert_eq!((bin.encoding, bin.body.as_str()), ("base64", "//4A"));
    }

    #[tokio::test]
    async fn requests_are_checked_before_anything_is_sent() {
        let hosts = vec!["api.github.com".to_string()];
        let call = |url: &str, method: Option<&str>, header: Option<(&str, &str)>| {
            let mut req = get(url.into());
            req.method = method.map(str::to_string);
            if let Some((k, v)) = header {
                req.headers.insert(k.into(), v.into());
            }
            req
        };
        for (req, code) in [
            (call("ftp://api.github.com/x", None, None), "invalid"),
            (call("file:///C:/Windows/win.ini", None, None), "invalid"),
            (call("https://evil.example/", None, None), "permission"),
            (call("https://api.github.com/", Some("CONNECT"), None), "invalid"),
            (call("https://api.github.com/", None, Some(("Host", "evil.example"))), "invalid"),
            (call("https://api.github.com/", None, Some(("Proxy-Authorization", "x"))), "invalid"),
            (call("not a url", None, None), "invalid"),
        ] {
            let shown = format!("{} {:?} {:?}", req.url, req.method, req.headers);
            assert_eq!(fetch_with(&hosts, req, &direct, None).await.unwrap_err().code, code, "{shown}");
        }
        let mut big = call("https://api.github.com/", Some("POST"), None);
        big.body = Some("x".repeat(MAX_REQUEST_BODY + 1));
        assert_eq!(fetch_with(&hosts, big, &direct, None).await.unwrap_err().code, "invalid");
    }
}
