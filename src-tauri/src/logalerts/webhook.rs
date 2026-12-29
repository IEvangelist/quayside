//! An alert rule's webhook: one POST of JSON when the rule fires, over HTTPS only, through
//! Quayside's HTTP layer (its proxy and added certificates). A redirect is never followed. The
//! address is a secret (Slack's and Teams' carry their token in the path), so it lives in the
//! credential store, and only its host is ever shown, logged or kept in `log-alerts.json`.
//!
//! The body has a `text` sentence, so Slack and Teams incoming webhooks show it as it is, and the
//! facts beside it. Log lines go only when the rule says so, with secrets masked.

use std::time::Instant;

use reqwest::Url;
use serde::Serialize;
use serde_json::{Value, json};

use super::{Firing, FiringKind, Rule};
use crate::{
    engine::error::{EngineError, EngineResult},
    http::{self, Purpose},
    logquery::saved::Scope,
};

/// The longest address Quayside keeps.
const MAX_URL: usize = 2048;

/// How one call went.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub at: i64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub took_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An address Quayside will call: HTTPS, with a host, and nothing hidden in it.
pub fn check(url: &str) -> EngineResult<Url> {
    let url = url.trim();
    let bad = |message: &str| Err(EngineError::InvalidInput(message.into()));
    if url.is_empty() {
        return bad("Add the webhook's address.");
    }
    if url.chars().count() > MAX_URL || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad("That isn't a web address Quayside can call.");
    }
    let Ok(parsed) = Url::parse(url) else { return bad("That isn't a web address. A webhook's starts with https://.") };
    if parsed.scheme() != "https" {
        return bad("Quayside calls webhooks over HTTPS only, so the address starts with https://.");
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return bad("Add the webhook's host, as in https://hooks.example.com/….");
    }
    Ok(parsed)
}

/// The host to show for an address.
pub fn host(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_string(),
        _ => String::new(),
    }
}

/// When a rule fires, in a few words: "at least 5 matches in 5 minutes".
pub fn when_words(rule: &Rule) -> String {
    match rule.when {
        super::When::AtLeast { count, minutes } => {
            format!("at least {count} {} in {} {}", plural(count, "match", "matches"), minutes, plural(minutes, "minute", "minutes"))
        }
        super::When::None { minutes } => format!("no match for {minutes} {}", plural(minutes, "minute", "minutes")),
    }
}

fn plural<'a>(n: u32, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

/// Where a firing happened, in words: the container that matched (in its pod, on a cluster), or
/// what the rule watches.
pub fn place(f: &Firing) -> String {
    match (&f.container, &f.pod) {
        (Some(container), Some(pod)) => format!("{container} in pod {pod}"),
        (Some(container), None) => container.clone(),
        _ => scope_words(&f.scope),
    }
}

/// What a rule watches, in words: `shop`, `pod web`, `the api dev container`.
pub fn scope_words(scope: &Scope) -> String {
    match scope {
        Scope::Pod { name } => format!("pod {name}"),
        Scope::DevContainer { name, .. } => format!("the {name} dev container"),
        scope => scope.label().to_string(),
    }
}

/// The sentence a firing reads as.
pub fn sentence(f: &Firing) -> String {
    let on = place(f);
    match f.kind {
        FiringKind::AtLeast => {
            format!(
                "{}: {} {} matched {} within {} {} on {on}.",
                f.rule_name,
                f.matches,
                plural(f.matches, "line", "lines"),
                f.query,
                f.minutes,
                plural(f.minutes, "minute", "minutes")
            )
        }
        FiringKind::None => format!("{}: no line matched {} for {} {} on {on}.", f.rule_name, f.query, f.minutes, plural(f.minutes, "minute", "minutes")),
    }
}

pub(crate) fn rfc3339(ms: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok())
        .unwrap_or_default()
}

/// What a firing sends. `lines` only when the rule asks for them; they're masked already.
pub fn payload(rule: &Rule, f: &Firing) -> Value {
    let mut body = json!({
        "text": sentence(f),
        "source": "Quayside",
        "rule": { "id": rule.id, "name": rule.name, "query": rule.query, "when": when_words(rule) },
        "firedAt": rfc3339(f.at),
        "matches": f.matches,
        "minutes": f.minutes,
    });
    if let Some(engine) = f.engine {
        body["engine"] = json!(engine);
    }
    match (&f.scope, f.scope.kube_app()) {
        (_, Some((namespace, app))) => {
            body["app"] = json!(app);
            body["namespace"] = json!(namespace);
        }
        (Scope::App { name }, None) => body["app"] = json!(name),
        (Scope::Pod { name }, _) => body["pod"] = json!(name),
        (Scope::DevContainer { name, folder, .. }, _) => {
            body["devContainer"] = json!(name);
            body["folder"] = json!(folder);
        }
        (Scope::Container { .. }, _) => {}
    }
    if let Some(context) = &f.context {
        body["context"] = json!(context);
    }
    if let Some(pod) = &f.pod {
        body["pod"] = json!(pod);
    }
    if let Some(container) = &f.container {
        body["container"] = json!(container);
    }
    if rule.webhook.as_ref().is_some_and(|w| w.lines) {
        body["lines"] = json!(f.lines);
    }
    body
}

/// What a test call sends: the same shape, marked as a test.
pub fn test_payload(rule: &Rule, lines: bool) -> Value {
    let mut body = json!({
        "text": format!("Quayside test: {} calls this webhook when it fires ({}).", rule.name, when_words(rule)),
        "source": "Quayside",
        "test": true,
        "rule": { "id": rule.id, "name": rule.name, "query": rule.query, "when": when_words(rule) },
        "matches": 0,
    });
    if lines {
        body["lines"] = json!(["(test) A line that matched would be here, with secrets masked."]);
    }
    body
}

/// Calls the webhook once with `body`, without following a redirect. Errors never name the
/// address: it carries the webhook's secret.
pub async fn deliver(client: &reqwest::Client, url: &Url, body: &Value) -> Delivery {
    let started = Instant::now();
    let at = crate::logquery::now_ms();
    let result = client.post(url.clone()).json(body).send().await;
    let took_ms = started.elapsed().as_millis() as u64;
    let delivery = match result {
        Ok(response) => {
            let status = response.status();
            // Read and drop the answer, so the connection closes cleanly.
            let _ = http::read_capped(response, Purpose::Webhook.max_body()).await;
            let error = (!status.is_success()).then(|| {
                if status.is_redirection() {
                    format!("The webhook answered {status} and sent Quayside elsewhere. Quayside calls only the address you gave.")
                } else {
                    format!("The webhook answered {status}.")
                }
            });
            Delivery { at, ok: status.is_success(), status: Some(status.as_u16()), took_ms, error }
        }
        Err(e) => {
            let error = if e.is_timeout() {
                "The webhook didn't answer within 10 seconds.".to_string()
            } else {
                let why = e.without_url().to_string();
                format!("Quayside couldn't reach {}: {why}", host(url))
            };
            Delivery { at, ok: false, status: None, took_ms, error: Some(error) }
        }
    };
    let what = match (&delivery.status, &delivery.error) {
        (Some(s), None) => format!("POST {} answered {s} in {took_ms} ms", host(url)),
        (_, Some(e)) => format!("POST {} failed: {e}", host(url)),
        _ => format!("POST {}", host(url)),
    };
    let level = if delivery.ok { crate::telemetry::Level::Info } else { crate::telemetry::Level::Warn };
    crate::telemetry::event(level, "log_alerts.webhook", what, &[("server.address", host(url))]);
    delivery
}

/// Calls a webhook through Quayside's HTTP layer.
pub async fn send(url: &Url, body: &Value) -> Delivery {
    match http::client(Purpose::Webhook) {
        Ok(client) => deliver(&client, url, body).await,
        Err(e) => Delivery {
            at: crate::logquery::now_ms(),
            ok: false,
            status: None,
            took_ms: 0,
            error: Some(format!("Quayside couldn't make a connection: {}", e.without_url())),
        },
    }
}
