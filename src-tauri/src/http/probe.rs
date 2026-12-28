//! Settings > Network > Test: finds the proxy for Docker Hub, GitHub Container Registry and
//! Quayside's updates, connects to each through it, and says what went wrong and how to fix it.
//! It can test settings before they're saved, with a config of their own.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::Url;
use serde::Serialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use super::{
    Config, Purpose,
    inspect::{self, Inspection},
    route::{self, Route, host_port},
    settings::Mode,
};

/// How long each connection gets.
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Running,
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestStep {
    pub id: &'static str,
    pub title: String,
    pub status: StepStatus,
    pub summary: String,
    pub detail: Option<String>,
    pub elapsed_ms: Option<u64>,
}

/// What the verdict offers to do about a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Enter the proxy's user name and password.
    SignIn,
    /// Add the certificate the network signs HTTPS with.
    TrustCertificate,
    /// The proxy wants Windows sign-in: run a local relay such as Px.
    UseRelay,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub status: StepStatus,
    pub summary: String,
    pub fix: Option<String>,
    pub action: Option<Action>,
    /// For `TrustCertificate`: the certificate to add.
    pub inspection: Option<Inspection>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    /// The settings tested aren't saved yet.
    pub draft: bool,
    pub mode: Mode,
    pub started_ms: u64,
    pub steps: Vec<TestStep>,
    pub verdict: Option<Verdict>,
}

/// A failure in words, with its fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    pub summary: String,
    pub fix: Option<String>,
    pub action: Option<Action>,
}

fn chain_text(error: &reqwest::Error) -> String {
    let mut text = String::new();
    let mut source: Option<&dyn std::error::Error> = Some(error);
    while let Some(e) = source {
        text.push_str(&e.to_string());
        text.push_str(" | ");
        text.push_str(&format!("{e:?}"));
        text.push('\n');
        source = e.source();
    }
    text.to_ascii_lowercase()
}

/// Says what a failed request to `host` over `route` means, and what to do about it.
pub fn explain(error: &reqwest::Error, route: &Route, host: &str) -> Explained {
    let text = chain_text(error);
    let proxy = route.proxy().map(host_port);
    let says = |summary: String, fix: &str, action: Option<Action>| Explained { summary, fix: Some(fix.to_string()), action };
    if text.contains("proxy authorization required") || text.contains(" 407") {
        return says(
            format!("The proxy at {} asks for a sign-in.", proxy.as_deref().unwrap_or("this network")),
            "Enter the proxy's user name and password under Proxy sign-in.",
            Some(Action::SignIn),
        );
    }
    // macOS reports an authority it doesn't know as errSecNotTrusted, which rustls-platform-verifier
    // passes on with its code; the message around the code is in the system's language.
    if text.contains("unknownissuer") || text.contains("unknown issuer") || text.contains("untrusted root") || text.contains("-67843") {
        return says(
            format!("{host}'s certificate was signed by an authority this computer doesn't trust."),
            "Your network may inspect HTTPS. Add the certificate it signs with, and Quayside and the tools it runs will trust it.",
            Some(Action::TrustCertificate),
        );
    }
    if text.contains("invalidcertificate") || (text.contains("certificate") && text.contains("expired")) {
        return says(format!("{host}'s certificate didn't check out."), "Check this computer's date and time, then try again.", None);
    }
    if error.is_timeout() {
        return says(
            format!("{host} didn't answer within {} seconds{}.", TIMEOUT.as_secs(), proxy.as_ref().map(|p| format!(" through {p}")).unwrap_or_default()),
            "Check your connection and VPN, then try again.",
            None,
        );
    }
    if let Some(proxy) = &proxy {
        if text.contains("tunnel") && text.contains("unsuccessful") {
            return says(format!("The proxy at {proxy} wouldn't connect to {host}."), "Ask whoever runs the proxy whether it allows this address.", None);
        }
        if text.contains("dns error")
            || text.contains("failed to lookup")
            || text.contains("no such host")
            || text.contains("name or service not known")
            || text.contains("nodename nor servname")
        {
            return says(format!("Couldn't find the proxy {proxy}."), "Check the proxy's address, and that you're on the network it serves.", None);
        }
        if error.is_connect() {
            return says(
                format!("Couldn't connect to the proxy at {proxy}."),
                "Check the proxy's address and port, and that you're on the network or VPN it serves.",
                None,
            );
        }
    }
    if text.contains("dns error")
        || text.contains("failed to lookup")
        || text.contains("no such host")
        || text.contains("name or service not known")
        || text.contains("nodename nor servname")
    {
        return says(
            format!("Couldn't find {host}."),
            "Check your connection. If your network needs a proxy, choose Manual and enter it, or ask for its auto-config address.",
            None,
        );
    }
    if error.is_connect() {
        return says(
            format!("Couldn't connect to {host}."),
            "Check your connection. If your network needs a proxy, choose Manual and enter it, or ask for its auto-config address.",
            None,
        );
    }
    Explained { summary: format!("The request to {host} failed: {error}"), fix: None, action: None }
}

/// The sign-in schemes a proxy offers, read from its answer to a CONNECT without credentials.
/// Only plain-HTTP proxies are asked; anything that goes wrong reads as nothing offered.
pub async fn auth_schemes(proxy: &Url, host: &str) -> Vec<String> {
    if proxy.scheme() != "http" {
        return Vec::new();
    }
    let (Some(proxy_host), Some(port)) = (proxy.host_str(), proxy.port_or_known_default()) else { return Vec::new() };
    let ask = async {
        let mut stream = TcpStream::connect((proxy_host, port)).await.ok()?;
        let request = format!("CONNECT {host}:443 HTTP/1.1\r\nHost: {host}:443\r\nUser-Agent: {}\r\n\r\n", super::USER_AGENT);
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut head = Vec::new();
        let mut buf = [0u8; 2048];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 << 10 {
            let n = stream.read(&mut buf).await.ok()?;
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
        }
        Some(String::from_utf8_lossy(&head).into_owned())
    };
    let Ok(Some(head)) = tokio::time::timeout(Duration::from_secs(5), ask).await else { return Vec::new() };
    parse_schemes(&head)
}

/// The schemes in a `407` answer's `Proxy-Authenticate` headers.
pub fn parse_schemes(head: &str) -> Vec<String> {
    let mut lines = head.split("\r\n");
    if !lines.next().is_some_and(|status| status.split_whitespace().nth(1) == Some("407")) {
        return Vec::new();
    }
    let mut schemes: Vec<String> = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        if name.trim().eq_ignore_ascii_case("proxy-authenticate")
            && let Some(scheme) = value.split_whitespace().next()
        {
            let scheme = scheme.trim_end_matches(',').to_string();
            if !schemes.iter().any(|s| s.eq_ignore_ascii_case(&scheme)) {
                schemes.push(scheme);
            }
        }
    }
    schemes
}

/// Turns "asks for a sign-in" into the right fix for the schemes the proxy offers.
fn sign_in_fix(mut explained: Explained, schemes: &[String], signed_in: bool, proxy: &str) -> Explained {
    let basic = schemes.iter().any(|s| s.eq_ignore_ascii_case("basic"));
    let windows = schemes.iter().any(|s| ["ntlm", "negotiate", "kerberos"].contains(&s.to_ascii_lowercase().as_str()));
    if windows && !basic {
        explained.summary = format!("The proxy at {proxy} asks for Windows sign-in (NTLM or Kerberos), which Quayside's own connections can't do.");
        explained.fix = Some(
            "Run a local relay such as Px, which signs in for you, then choose Manual and enter the relay's address, such as http://127.0.0.1:3128.".into(),
        );
        explained.action = Some(Action::UseRelay);
    } else if signed_in {
        explained.summary = format!("The proxy at {proxy} turned the user name and password down.");
        explained.fix = Some("Check them under Proxy sign-in.".into());
    }
    explained
}

fn step(id: &'static str, title: &str) -> TestStep {
    TestStep { id, title: title.to_string(), status: StepStatus::Pending, summary: String::new(), detail: None, elapsed_ms: None }
}

/// "Docker Hub and GitHub Container Registry", in a sentence.
fn names(list: &[&str]) -> String {
    match list {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn resolve_summary(config: &Config, routes: &[(&'static str, &'static str, Url, Route)]) -> String {
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for (_, label, _, route) in routes {
        let how = route.describe();
        match groups.iter_mut().find(|(h, _)| *h == how) {
            Some((_, list)) => list.push(label),
            None => groups.push((how, vec![label])),
        }
    }
    let sentence = groups
        .iter()
        .map(|(how, list)| format!("{} {} {how}", names(list), if list.len() == 1 { "connects" } else { "connect" }))
        .collect::<Vec<_>>()
        .join("; ");
    let source = match config.settings.mode {
        Mode::System if config.env.is_some() => " (from HTTPS_PROXY and the other proxy variables)",
        Mode::System => "",
        Mode::Manual => " (Manual)",
        Mode::Pac => " (from the auto-config script)",
        Mode::Off => " (no proxy)",
    };
    format!("{sentence}{source}.")
}

/// Connects to one target and says how it went.
async fn fetch(config: &Arc<Config>, url: &Url, route: &Route) -> (StepStatus, String, Option<String>, Option<Explained>) {
    let client = match super::client_for(Purpose::Api(TIMEOUT), config) {
        Ok(c) => c,
        Err(e) => return (StepStatus::Fail, e.to_string(), None, None),
    };
    let started = Instant::now();
    let host = url.host_str().unwrap_or_default().to_string();
    match client.get(url.clone()).send().await {
        Ok(response) => {
            let ms = started.elapsed().as_millis();
            let status = response.status();
            let how = route.describe();
            if status.is_server_error() {
                (
                    StepStatus::Warn,
                    format!("Answered HTTP {} in {ms} ms, {how}", status.as_u16()),
                    Some("The server or the proxy had a problem. Try again in a moment.".into()),
                    None,
                )
            } else {
                (StepStatus::Pass, format!("Answered in {ms} ms, {how}"), None, None)
            }
        }
        Err(e) => {
            let explained = explain(&e, route, &host);
            (StepStatus::Fail, explained.summary.clone(), explained.fix.clone(), Some(explained))
        }
    }
}

/// Runs the test under `config`, sending the report after every change.
pub async fn run(config: Arc<Config>, draft: bool, send: &(dyn Fn(&TestReport) + Send + Sync)) -> TestReport {
    let targets = super::targets();
    let mut report = TestReport {
        draft,
        mode: config.settings.mode,
        started_ms: crate::engine::build::now_ms(),
        steps: std::iter::once(step("resolve", "Find the proxy")).chain(targets.iter().map(|(id, label, _)| step(id, label))).collect(),
        verdict: None,
    };
    report.steps[0].status = StepStatus::Running;
    send(&report);

    let started = Instant::now();
    let before = route::notes();
    let routes = super::routes(config.clone()).await;
    let fresh: Vec<String> = route::notes()
        .into_iter()
        .filter(|n| !before.contains(n) && routes.iter().any(|(_, _, url, _)| url.host_str() == Some(n.host.as_str())))
        .map(|n| n.text)
        .collect();
    let resolve = &mut report.steps[0];
    resolve.elapsed_ms = Some(started.elapsed().as_millis() as u64);
    resolve.summary = resolve_summary(&config, &routes);
    resolve.status = if fresh.is_empty() { StepStatus::Pass } else { StepStatus::Warn };
    resolve.detail = (!fresh.is_empty()).then(|| fresh.join(" "));
    for s in &mut report.steps[1..] {
        s.status = StepStatus::Running;
    }
    send(&report);

    let mut set = tokio::task::JoinSet::new();
    for (i, (_, _, url, route)) in routes.iter().enumerate() {
        let (config, url, route) = (config.clone(), url.clone(), route.clone());
        set.spawn(async move {
            let started = Instant::now();
            let result = fetch(&config, &url, &route).await;
            (i, started.elapsed().as_millis() as u64, route, url, result)
        });
    }
    let mut failures: Vec<(usize, Route, Url, Explained)> = Vec::new();
    while let Some(joined) = set.join_next().await {
        let Ok((i, ms, route, url, (status, summary, detail, explained))) = joined else { continue };
        let s = &mut report.steps[i + 1];
        (s.status, s.summary, s.detail, s.elapsed_ms) = (status, summary, detail, Some(ms));
        if let Some(explained) = explained {
            failures.push((i, route, url, explained));
        }
        send(&report);
    }
    failures.sort_by_key(|(i, ..)| *i);

    report.verdict = Some(match failures.into_iter().next() {
        None => {
            let warned = report.steps.iter().any(|s| s.status == StepStatus::Warn);
            Verdict {
                status: if warned { StepStatus::Warn } else { StepStatus::Pass },
                summary: if warned {
                    "Quayside reaches all three, with a warning.".into()
                } else {
                    "Quayside reaches Docker Hub, GitHub Container Registry and its updates.".into()
                },
                fix: None,
                action: None,
                inspection: None,
            }
        }
        Some((_, route, url, explained)) => {
            let host = url.host_str().unwrap_or_default().to_string();
            let explained = match (explained.action, route.proxy()) {
                (Some(Action::SignIn), Some(proxy)) => {
                    sign_in_fix(explained, &auth_schemes(proxy, &host).await, config.credentials().is_some(), &host_port(proxy))
                }
                _ => explained,
            };
            let inspection = if explained.action == Some(Action::TrustCertificate) {
                let (inspection, der) = inspect::check(&config, &host, None).await;
                // Even for unsaved settings, the certificate is the one the network really sent, so
                // Add This Certificate can add it.
                inspect::remember(&config, &inspection, der);
                Some(inspection).filter(|i| i.certificate.is_some())
            } else {
                None
            };
            Verdict { status: StepStatus::Fail, summary: explained.summary, fix: explained.fix, action: explained.action, inspection }
        }
    });
    send(&report);
    report
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        net::SocketAddr,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use tokio::{io::copy_bidirectional, net::TcpListener};

    use super::*;
    use crate::http::settings::{Locks, NetworkSettings};

    #[test]
    fn proxy_authenticate_headers() {
        let head = "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM\r\nproxy-authenticate: Negotiate\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(parse_schemes(head), vec!["NTLM", "Negotiate"]);
        assert_eq!(parse_schemes("HTTP/1.1 407 x\r\nProxy-Authenticate: Basic realm=\"corp\"\r\n\r\n"), vec!["Basic"]);
        assert!(parse_schemes("HTTP/1.1 200 Connection established\r\n\r\n").is_empty());
    }

    #[test]
    fn windows_sign_in_points_at_a_relay() {
        let asked = Explained { summary: "asks".into(), fix: None, action: Some(Action::SignIn) };
        let ntlm = sign_in_fix(asked.clone(), &["NTLM".into(), "Negotiate".into()], false, "proxy:8080");
        assert_eq!(ntlm.action, Some(Action::UseRelay));
        assert!(ntlm.summary.contains("NTLM") && ntlm.fix.unwrap().contains("Px"));
        let refused = sign_in_fix(asked.clone(), &["Basic".into(), "NTLM".into()], true, "proxy:8080");
        assert_eq!((refused.action, refused.summary.contains("turned")), (Some(Action::SignIn), true));
        assert_eq!(sign_in_fix(asked.clone(), &["Basic".into()], false, "p:1"), asked);
    }

    #[test]
    fn sentences_group_targets_by_route() {
        assert_eq!(names(&["A", "B", "C"]), "A, B and C");
        let proxy = Route::Proxy(Url::parse("http://proxy:8080").unwrap());
        let routes = vec![
            ("hub", "Docker Hub", Url::parse("https://a/").unwrap(), proxy.clone()),
            ("ghcr", "GitHub Container Registry", Url::parse("https://b/").unwrap(), proxy),
            ("updates", "Quayside updates", Url::parse("https://c/").unwrap(), Route::Direct),
        ];
        let config = Config::new(
            NetworkSettings { mode: Mode::Manual, http_proxy: "proxy:8080".into(), ..Default::default() },
            None,
            Locks::default(),
            Vec::new(),
            None,
            &|_| None,
        );
        assert_eq!(
            resolve_summary(&config, &routes),
            "Docker Hub and GitHub Container Registry connect through proxy:8080; Quayside updates connects directly (Manual)."
        );
    }

    /// A forward proxy on 127.0.0.1 that tunnels CONNECT to `upstream` (whatever host was asked
    /// for), counting tunnels, and optionally demanding Basic credentials or offering only NTLM.
    pub(crate) async fn test_proxy(upstream: SocketAddr, demand: Option<&'static str>) -> (SocketAddr, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let tunnels = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (count, log) = (tunnels.clone(), seen.clone());
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let (count, log) = (count.clone(), log.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        let Ok(n) = client.read(&mut buf).await else { return };
                        if n == 0 {
                            return;
                        }
                        head.extend_from_slice(&buf[..n]);
                    }
                    let text = String::from_utf8_lossy(&head).into_owned();
                    log.lock().unwrap().push(text.lines().next().unwrap_or_default().to_string());
                    let authorized = match demand {
                        None => true,
                        Some("ntlm") => false,
                        Some(expected) => text.to_ascii_lowercase().contains(&format!("proxy-authorization: basic {}", expected.to_ascii_lowercase())),
                    };
                    if !authorized {
                        let offer = if demand == Some("ntlm") { "NTLM" } else { "Basic realm=\"test\"" };
                        let _ = client
                            .write_all(
                                format!("HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: {offer}\r\nContent-Length: 0\r\n\r\n").as_bytes(),
                            )
                            .await;
                        return;
                    }
                    let Ok(mut server) = tokio::net::TcpStream::connect(upstream).await else { return };
                    count.fetch_add(1, Ordering::SeqCst);
                    let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await;
                    let _ = copy_bidirectional(&mut client, &mut server).await;
                });
            }
        });
        (addr, tunnels, seen)
    }

    fn manual(proxy: SocketAddr, username: &str, password: Option<&str>, roots: Vec<Vec<u8>>) -> Arc<Config> {
        let settings = NetworkSettings { mode: Mode::Manual, http_proxy: format!("http://{proxy}"), username: username.into(), ..Default::default() };
        Arc::new(Config::new(settings, password.map(str::to_string), Locks::default(), roots, None, &|_| None))
    }

    async fn get(config: &Arc<Config>, port: u16) -> reqwest::Result<reqwest::Response> {
        super::super::client_for(Purpose::Api(Duration::from_secs(5)), config).unwrap().get(format!("https://registry.test:{port}/v2/")).send().await
    }

    #[tokio::test]
    async fn manual_mode_goes_through_the_proxy() {
        let (server, root) = inspect::tests::tls_server("registry.test").await;
        let (proxy, tunnels, seen) = test_proxy(server, None).await;
        let config = manual(proxy, "", None, vec![root]);
        assert_eq!(get(&config, server.port()).await.unwrap().status(), 401);
        assert_eq!(tunnels.load(Ordering::SeqCst), 1);
        assert_eq!(seen.lock().unwrap()[0], format!("CONNECT registry.test:{} HTTP/1.1", server.port()));
    }

    #[tokio::test]
    async fn the_proxy_sign_in_goes_with_every_tunnel() {
        let (server, root) = inspect::tests::tls_server("registry.test").await;
        // base64("alice:s3cret")
        let (proxy, tunnels, _) = test_proxy(server, Some("YWxpY2U6czNjcmV0")).await;
        let refused = get(&manual(proxy, "", None, vec![root.clone()]), server.port()).await.unwrap_err();
        let explained = explain(&refused, &Route::Proxy(Url::parse(&format!("http://{proxy}")).unwrap()), "registry.test");
        assert_eq!(explained.action, Some(Action::SignIn), "{refused:?}");
        assert_eq!(auth_schemes(&Url::parse(&format!("http://{proxy}")).unwrap(), "registry.test").await, vec!["Basic"]);
        assert_eq!(get(&manual(proxy, "alice", Some("s3cret"), vec![root]), server.port()).await.unwrap().status(), 401);
        assert_eq!(tunnels.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_ntlm_proxy_is_explained() {
        let (server, _) = inspect::tests::tls_server("registry.test").await;
        let (proxy, _, _) = test_proxy(server, Some("ntlm")).await;
        let proxy_url = Url::parse(&format!("http://{proxy}")).unwrap();
        assert_eq!(auth_schemes(&proxy_url, "registry.test").await, vec!["NTLM"]);
        let refused = get(&manual(proxy, "", None, Vec::new()), server.port()).await.unwrap_err();
        let explained = sign_in_fix(explain(&refused, &Route::Proxy(proxy_url), "registry.test"), &["NTLM".into()], false, "proxy");
        assert_eq!(explained.action, Some(Action::UseRelay));
    }

    #[tokio::test]
    async fn a_dead_proxy_and_an_untrusted_certificate_read_plainly() {
        let dead: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let refused = get(&manual(dead, "", None, Vec::new()), 443).await.unwrap_err();
        let explained = explain(&refused, &Route::Proxy(Url::parse("http://127.0.0.1:9").unwrap()), "registry.test");
        assert_eq!(explained.summary, "Couldn't connect to the proxy at 127.0.0.1:9.", "{refused:?}");

        let (server, _) = inspect::tests::tls_server("registry.test").await;
        let (proxy, _, _) = test_proxy(server, None).await;
        let untrusted = get(&manual(proxy, "", None, Vec::new()), server.port()).await.unwrap_err();
        assert_eq!(explain(&untrusted, &Route::Direct, "registry.test").action, Some(Action::TrustCertificate), "{untrusted:?}");
    }
}
