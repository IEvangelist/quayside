//! Settings' Test for one mirror, and the health every mirror shows
//! (docs/specs/w1-registry-mirrors.md): connect to it, ask for the registry API at `/v2/`, then,
//! for registries Quayside knows a small public image on, check the mirror serves it. Answers
//! are kept for ten minutes, by mirror and network settings, so opening Settings again costs
//! nothing.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode};
use serde::Serialize;
use tokio::sync::Semaphore;

use super::{HEALTH_TTL, Mirror, Scheme, Upstream};
use crate::{
    http::{
        self, Config, Purpose,
        certs::CertInfo,
        inspect,
        probe::{Action, StepStatus, TestStep, explain},
        route::{self, Route, host_port},
    },
    layers::remote::{ACCEPT_MANIFESTS, Registry, parse_reference},
    locks::LockExt,
    telemetry::TimedSend,
};

/// How long each request gets.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Mirrors checked at once.
const AT_ONCE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Health {
    /// Answers the registry API over HTTPS.
    Ok,
    /// Answers, but over plain HTTP, or asks for a sign-in Quayside doesn't have.
    Warn,
    /// Couldn't be reached, or isn't a registry at that address.
    Down,
}

/// What a check found at one mirror.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorHealth {
    pub url: String,
    pub upstream: String,
    pub health: Health,
    /// One sentence: "Answers in 42 ms", "Couldn't connect to mirror.contoso.com."
    pub summary: String,
    pub latency_ms: Option<u64>,
    /// The connection used TLS; `None` when there was no connection.
    pub tls: Option<bool>,
    pub checked_ms: u64,
}

/// What the verdict offers to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MirrorAction {
    /// Sign in to the mirror's registry.
    SignIn,
    /// Trust the certificate the mirror presents, which a company authority signed.
    TrustCertificate,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorVerdict {
    pub status: StepStatus,
    pub summary: String,
    pub fix: Option<String>,
    pub action: Option<MirrorAction>,
    /// For `TrustCertificate`: the certificate to add.
    pub certificate: Option<CertInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorReport {
    pub url: String,
    pub upstream: String,
    pub steps: Vec<TestStep>,
    pub verdict: Option<MirrorVerdict>,
}

/// A small public image on a registry, to check a mirror serves it. Registries without one are
/// checked as far as the registry API.
pub fn known_image(upstream: &str) -> Option<(&'static str, &'static str)> {
    match upstream {
        "docker.io" => Some(("library/alpine", "latest")),
        "mcr.microsoft.com" => Some(("mcr/hello-world", "latest")),
        "registry.k8s.io" => Some(("pause", "3.10")),
        "quay.io" => Some(("prometheus/busybox", "latest")),
        _ => None,
    }
}

type Kept = HashMap<(String, String), (Instant, u64, MirrorHealth)>;
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// A certificate a Test offered to trust: its fingerprint and DER.
static OFFERED: Mutex<Option<(String, Vec<u8>)>> = Mutex::new(None);

/// The certificate the last Test offered, if `fingerprint` names it.
pub fn offered(fingerprint: &str) -> Option<Vec<u8>> {
    OFFERED.lock_safe().as_ref().filter(|(f, _)| f.eq_ignore_ascii_case(fingerprint)).map(|(_, der)| der.clone())
}

fn keep(health: &MirrorHealth, generation: u64) {
    KEPT.lock_safe().get_or_insert_with(HashMap::new).insert((health.url.clone(), health.upstream.clone()), (Instant::now(), generation, health.clone()));
}

/// A check's answer from the last ten minutes under the network settings in effect.
pub fn kept(url: &str, upstream: &str) -> Option<MirrorHealth> {
    let generation = http::config().generation;
    let all = KEPT.lock_safe();
    let (at, g, health) = all.as_ref()?.get(&(url.to_string(), upstream.to_string()))?;
    (*g == generation && at.elapsed() < HEALTH_TTL).then(|| health.clone())
}

/// Forgets every kept answer, for tests.
#[cfg(test)]
pub fn forget() {
    *KEPT.lock_safe() = None;
}

fn elapsed_ms(d: Duration) -> u64 {
    d.as_millis() as u64
}

fn shown_ms(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{:.1} s", ms as f64 / 1000.0) }
}

/// Why a request to a mirror failed, in words, with its fix.
enum Failure {
    Http(reqwest::Error),
    Timeout,
}

/// The route to `url` under `config`, found off the async runtime since it can wait for the system.
async fn route_to(config: &Arc<Config>, url: &str) -> Route {
    let (config, url) = (config.clone(), url.to_string());
    tokio::task::spawn_blocking(move || reqwest::Url::parse(&url).map(|u| route::route(&config, &u)).unwrap_or(Route::Direct)).await.unwrap_or(Route::Direct)
}

fn explained(failure: &Failure, route: &Route, mirror: &Mirror) -> (String, Option<String>, Option<Action>) {
    match failure {
        Failure::Http(e) => {
            let ex = explain(e, route, &mirror.host);
            (ex.summary, ex.fix, ex.action)
        }
        Failure::Timeout => {
            let through = route.proxy().map(|p| format!(" through {}", host_port(p))).unwrap_or_default();
            (
                format!("{} didn't answer within {} seconds{through}.", mirror.host, TIMEOUT.as_secs()),
                Some("Check that the mirror is running and that this network reaches it.".into()),
                None,
            )
        }
    }
}

/// `GET /v2/` at the mirror, timed.
async fn reach(mirror: &Mirror) -> Result<(reqwest::Response, Duration), Failure> {
    let client = http::client(Purpose::Mirror).map_err(Failure::Http)?;
    let started = Instant::now();
    match tokio::time::timeout(TIMEOUT, client.get(mirror.root()).send_timed()).await {
        Ok(Ok(response)) => Ok((response, started.elapsed())),
        Ok(Err(e)) => Err(Failure::Http(e)),
        Err(_) => Err(Failure::Timeout),
    }
}

/// Whether `/v2/` answered as a registry does: open, or asking for a sign-in or a token.
fn answers_api(status: StatusCode) -> bool {
    status.is_success() || status == StatusCode::UNAUTHORIZED
}

/// Checks one mirror as far as the registry API, keeps the answer, and tells reads whether to
/// skip it.
pub async fn check(mirror: &Mirror, upstream: &str) -> MirrorHealth {
    let config = http::config();
    let checked_ms = crate::engine::build::now_ms();
    let base = |health, summary: String, latency_ms, tls| MirrorHealth {
        url: mirror.url.clone(),
        upstream: upstream.to_string(),
        health,
        summary,
        latency_ms,
        tls,
        checked_ms,
    };
    let health = match reach(mirror).await {
        Ok((response, took)) => {
            let ms = elapsed_ms(took);
            let tls = mirror.scheme == Scheme::Https;
            let status = response.status();
            super::checked(mirror, true, "");
            if !answers_api(status) {
                base(Health::Down, format!("Answers /v2/ with {status}, so it isn't a registry at this address."), Some(ms), Some(tls))
            } else if !tls {
                base(Health::Warn, format!("Answers in {} over plain HTTP.", shown_ms(ms)), Some(ms), Some(false))
            } else {
                base(Health::Ok, format!("Answers in {}.", shown_ms(ms)), Some(ms), Some(true))
            }
        }
        Err(failure) => {
            let route = route_to(&config, &mirror.root()).await;
            let (summary, ..) = explained(&failure, &route, mirror);
            super::checked(mirror, false, &summary);
            base(Health::Down, summary, None, None)
        }
    };
    keep(&health, config.generation);
    health
}

/// Every mirror's health: kept answers from the last ten minutes, the rest checked now, a few
/// at a time. `refresh` checks them all again.
pub async fn health(upstreams: &[Upstream], refresh: bool) -> Vec<MirrorHealth> {
    let gate = Arc::new(Semaphore::new(AT_ONCE));
    let mut checks = tokio::task::JoinSet::new();
    let mut found: Vec<(usize, MirrorHealth)> = Vec::new();
    let mut order = 0;
    for u in upstreams {
        for m in &u.mirrors {
            let at = order;
            order += 1;
            if !refresh && let Some(kept) = kept(&m.url, &u.upstream) {
                found.push((at, kept));
                continue;
            }
            let (mirror, upstream, gate) = (m.clone(), u.upstream.clone(), gate.clone());
            checks.spawn(crate::telemetry::propagate(async move {
                let _turn = gate.acquire_owned().await;
                (at, check(&mirror, &upstream).await)
            }));
        }
    }
    while let Some(done) = checks.join_next().await {
        if let Ok(checked) = done {
            found.push(checked);
        }
    }
    found.sort_by_key(|(at, _)| *at);
    found.into_iter().map(|(_, h)| h).collect()
}

fn step(id: &'static str, title: String) -> TestStep {
    TestStep { id, title, status: StepStatus::Pending, summary: String::new(), detail: None, elapsed_ms: None }
}

/// Runs the Test on one mirror of `upstream`, sending the report as it fills in.
pub async fn test(mirror: &Mirror, upstream: &Upstream, send: &(dyn Fn(&MirrorReport) + Send + Sync)) -> MirrorReport {
    let config = http::config();
    let known = known_image(&upstream.upstream);
    let mut report = MirrorReport {
        url: mirror.url.clone(),
        upstream: upstream.upstream.clone(),
        steps: vec![step("connect", format!("Connect to {}", mirror.host)), step("api", "Answer the registry API".into())],
        verdict: None,
    };
    if known.is_some() {
        report.steps.push(step("serves", format!("Serve {}'s images", upstream.label)));
    }
    let checked_ms = crate::engine::build::now_ms();
    let finish = |report: &mut MirrorReport, verdict: MirrorVerdict| {
        report.steps.retain(|s| s.status != StepStatus::Pending);
        report.verdict = Some(verdict);
        send(report);
    };

    // Connect, and read /v2/.
    report.steps[0].status = StepStatus::Running;
    send(&report);
    let route = route_to(&config, &mirror.root()).await;
    let how = match route.proxy() {
        Some(p) => format!("through {}", host_port(p)),
        None => "directly".to_string(),
    };
    let (response, took) = match reach(mirror).await {
        Ok(reached) => reached,
        Err(failure) => {
            let (summary, fix, action) = explained(&failure, &route, mirror);
            super::checked(mirror, false, &summary);
            keep(
                &MirrorHealth {
                    url: mirror.url.clone(),
                    upstream: upstream.upstream.clone(),
                    health: Health::Down,
                    summary: summary.clone(),
                    latency_ms: None,
                    tls: None,
                    checked_ms,
                },
                config.generation,
            );
            let s = &mut report.steps[0];
            s.status = StepStatus::Fail;
            s.summary = summary.clone();
            let mut verdict = MirrorVerdict { status: StepStatus::Fail, summary, fix, action: None, certificate: None };
            if action == Some(Action::TrustCertificate) {
                let (host, port) = split_host(&mirror.host);
                if let (inspection, Some(der)) = inspect::check_at(&config, host, port, None).await
                    && inspection.state == inspect::State::Untrusted
                    && let Some(cert) = inspection.certificate
                {
                    verdict.fix = Some(format!(
                        "{} signed {}'s certificate. Add it, and Quayside trusts it; then apply it to engines in Settings > Network.",
                        inspection.issuer.unwrap_or_else(|| cert.subject.clone()),
                        mirror.host
                    ));
                    *OFFERED.lock_safe() = Some((cert.fingerprint.clone(), der));
                    verdict.action = Some(MirrorAction::TrustCertificate);
                    verdict.certificate = Some(cert);
                }
            }
            finish(&mut report, verdict);
            return report;
        }
    };
    super::checked(mirror, true, "");
    let ms = elapsed_ms(took);
    let tls = mirror.scheme == Scheme::Https;
    {
        let s = &mut report.steps[0];
        s.elapsed_ms = Some(ms);
        if tls {
            s.status = StepStatus::Pass;
            s.summary = format!("Connected over HTTPS {how}, and the certificate checks out.");
        } else {
            s.status = StepStatus::Warn;
            s.summary = format!("Connected over plain HTTP {how}.");
            s.detail = Some("Without TLS, nothing checks who's answering. Quayside and the engines still check every layer against its digest.".into());
        }
    }
    let status = response.status();
    let s = &mut report.steps[1];
    s.elapsed_ms = Some(ms);
    if answers_api(status) {
        s.status = StepStatus::Pass;
        s.summary = if status == StatusCode::UNAUTHORIZED {
            "Answers /v2/, and asks reads for a token or a sign-in, as registries do.".into()
        } else {
            "Answers /v2/.".into()
        };
    } else {
        s.status = StepStatus::Fail;
        s.summary = format!("Answered /v2/ with {status}, so it isn't a registry at this address.");
        let health = MirrorHealth {
            url: mirror.url.clone(),
            upstream: upstream.upstream.clone(),
            health: Health::Down,
            summary: s.summary.clone(),
            latency_ms: Some(ms),
            tls: Some(tls),
            checked_ms,
        };
        keep(&health, config.generation);
        let summary = s.summary.clone();
        finish(
            &mut report,
            MirrorVerdict {
                status: StepStatus::Fail,
                summary,
                fix: Some("Check the address. Some products serve the registry API on a port or host of its own, apart from their web page.".into()),
                action: None,
                certificate: None,
            },
        );
        return report;
    }
    send(&report);

    // Ask for a small image the registry has, from the mirror alone.
    let mut serves: Option<(StepStatus, String, Option<String>, Option<MirrorAction>)> = None;
    if let Some((repository, tag)) = known {
        report.steps[2].status = StepStatus::Running;
        send(&report);
        let started = Instant::now();
        let image = parse_reference(&format!("{}/{repository}:{tag}", upstream.upstream));
        let answer = match image.and_then(|image| Registry::mirror_only(image, mirror.clone())) {
            Ok(mut registry) => tokio::time::timeout(TIMEOUT, registry.request(Method::HEAD, &format!("manifests/{tag}"), Some(ACCEPT_MANIFESTS))).await.ok(),
            Err(e) => Some(Err(e)),
        };
        let wanted = format!("{repository}:{tag}");
        let found = match answer {
            None => (
                StepStatus::Fail,
                format!("Didn't answer for {wanted} within {} seconds.", TIMEOUT.as_secs()),
                Some("A mirror that fetches from the registry the first time can be slow. Test again in a minute.".into()),
                None,
            ),
            Some(Err(e)) => (StepStatus::Fail, e.to_string(), None, None),
            Some(Ok(r)) if r.status().is_success() => {
                let digest =
                    r.headers().get("docker-content-digest").and_then(|d| d.to_str().ok()).map(|d| format!(", {}", &d[..d.len().min(19)])).unwrap_or_default();
                (StepStatus::Pass, format!("Has {wanted}{digest}."), None, None)
            }
            Some(Ok(r)) if matches!(r.status(), StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => (
                StepStatus::Warn,
                format!("Asks for a sign-in to read {wanted}."),
                Some(format!("Sign in to {} in Settings > Registries, so Quayside and the engines can read through it.", mirror.host)),
                Some(MirrorAction::SignIn),
            ),
            Some(Ok(r)) if r.status() == StatusCode::NOT_FOUND => (
                StepStatus::Fail,
                format!("Doesn't have {wanted}, so it doesn't look like a mirror of {}.", upstream.label),
                Some(if mirror.namespace.is_none() {
                    format!(
                        "Harbor, Artifactory and Nexus keep a mirror under a path of its own: add it to the address, such as https://{}/dockerhub-proxy.",
                        mirror.host
                    )
                } else {
                    format!("Check that {} mirrors {}.", mirror.location(), upstream.upstream)
                }),
                None,
            ),
            Some(Ok(r)) if r.status() == StatusCode::TOO_MANY_REQUESTS => {
                (StepStatus::Warn, "Is limiting requests right now.".into(), Some("Test again in a few minutes.".into()), None)
            }
            Some(Ok(r)) => (StepStatus::Fail, format!("Answered {} for {wanted}.", r.status()), Some("Check that the mirror is running.".into()), None),
        };
        let s = &mut report.steps[2];
        s.status = found.0;
        s.summary = found.1.clone();
        s.elapsed_ms = Some(elapsed_ms(started.elapsed()));
        serves = Some(found);
    }

    let warn_http = !tls;
    let (health, verdict) = match serves {
        Some((StepStatus::Fail, summary, fix, action)) => (Health::Down, MirrorVerdict { status: StepStatus::Fail, summary, fix, action, certificate: None }),
        Some((StepStatus::Warn, summary, fix, action)) => (Health::Warn, MirrorVerdict { status: StepStatus::Warn, summary, fix, action, certificate: None }),
        _ if warn_http => (
            Health::Warn,
            MirrorVerdict {
                status: StepStatus::Warn,
                summary: format!("{} works as a mirror of {}, over plain HTTP, {} away.", mirror.host, upstream.label, shown_ms(ms)),
                fix: Some("Use its https:// address if it has one.".into()),
                action: None,
                certificate: None,
            },
        ),
        _ => (
            Health::Ok,
            MirrorVerdict {
                status: StepStatus::Pass,
                summary: format!("{} works as a mirror of {}, {} away.", mirror.host, upstream.label, shown_ms(ms)),
                fix: None,
                action: None,
                certificate: None,
            },
        ),
    };
    let summary = match health {
        Health::Ok => format!("Answers in {}.", shown_ms(ms)),
        Health::Warn if warn_http && verdict.action.is_none() => format!("Answers in {} over plain HTTP.", shown_ms(ms)),
        _ => verdict.summary.clone(),
    };
    keep(
        &MirrorHealth { url: mirror.url.clone(), upstream: upstream.upstream.clone(), health, summary, latency_ms: Some(ms), tls: Some(tls), checked_ms },
        config.generation,
    );
    finish(&mut report, verdict);
    report
}

/// `mirror.contoso.com:8443` as a host and port, 443 by default.
fn split_host(host: &str) -> (&str, u16) {
    match host.rsplit_once(':') {
        Some((name, port)) if !name.ends_with(']') || host.starts_with('[') => match port.parse() {
            Ok(port) => (name, port),
            Err(_) => (host, 443),
        },
        _ => (host, 443),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_split_into_name_and_port() {
        assert_eq!(split_host("mirror.contoso.com"), ("mirror.contoso.com", 443));
        assert_eq!(split_host("harbor.contoso.com:8443"), ("harbor.contoso.com", 8443));
        assert_eq!(split_host("[::1]:5000"), ("[::1]", 5000));
    }
}
