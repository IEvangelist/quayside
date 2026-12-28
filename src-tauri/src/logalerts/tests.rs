use std::{net::SocketAddr, sync::Arc};

use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

use super::{
    runner::{Counter, Reader, Target, dry_run, plan},
    webhook::{self, deliver},
    *,
};
use crate::{
    engine::{
        logs::Level,
        model::{Container, ContainerState},
    },
    http::{
        Config, Purpose,
        settings::{Locks, Mode, NetworkSettings},
    },
    insights::{InsightKind, Observed, Severity, SubjectKind},
};

const MIN: i64 = 60_000;

fn container(id: &str, name: &str, app: Option<&str>, service: Option<&str>, state: ContainerState) -> Container {
    Container {
        id: id.into(),
        name: name.into(),
        image: "img".into(),
        command: None,
        state,
        health: None,
        status: String::new(),
        created_at: None,
        ports: Vec::new(),
        compose_project: app.map(str::to_string),
        compose_service: service.map(str::to_string),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

fn rule(id: &str, scope: Scope, query: &str, when: When, enabled: bool) -> Rule {
    Rule { id: id.into(), name: format!("Rule {id}"), scope, query: query.into(), when, webhook: None, enabled, created_ms: 0 }
}

fn draft(query: &str, when: When) -> Draft {
    Draft { id: None, name: "API errors".into(), scope: Scope::App("shop".into()), query: query.into(), when, enabled: true, webhook: WebhookChange::None }
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("quayside-logalerts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

// ───────────── Counting ─────────────

#[test]
fn a_rule_fires_at_its_count_within_its_window_then_waits_it_out() {
    let when = When::AtLeast { count: 3, minutes: 5 };
    let mut c = Counter::default();
    assert_eq!(c.on_match(when, 0, None), None);
    assert_eq!(c.on_match(when, MIN, None), None);
    // The first match has left the window by the time the third arrives.
    assert_eq!(c.on_match(when, 5 * MIN + 1, None), None);
    assert_eq!(c.on_match(when, 5 * MIN + 2, Some("boom".into())), Some(3));
    // It waits out its window before it can fire again, however much matches.
    for i in 0..10 {
        assert_eq!(c.on_match(when, 6 * MIN + i, Some(format!("line {i}"))), None);
    }
    assert_eq!(c.on_match(when, 10 * MIN + 3, None), Some(4), "then the matches still in its window count");
    assert_eq!(c.sample.iter().map(String::as_str).collect::<Vec<_>>(), ["line 5", "line 6", "line 7", "line 8", "line 9"], "the last five lines");
}

#[test]
fn a_quiet_rule_fires_once_per_quiet_stretch() {
    let when = When::None { minutes: 10 };
    let mut c = Counter::default();
    c.start(0);
    assert!(!c.quiet(when, 9 * MIN));
    assert!(c.quiet(when, 10 * MIN));
    assert!(!c.quiet(when, 20 * MIN), "once for each stretch");
    assert_eq!(c.on_match(when, 21 * MIN, None), None, "a quiet rule never fires on a match");
    assert!(!c.quiet(when, 30 * MIN));
    assert!(c.quiet(when, 31 * MIN));
    assert!(!Counter::default().quiet(When::AtLeast { count: 1, minutes: 1 }, 99 * MIN));
}

#[test]
fn a_preview_says_how_often_a_rule_would_have_fired() {
    let at = |m: i64| m * MIN;
    let busy = dry_run(When::AtLeast { count: 2, minutes: 5 }, &[at(0), at(1), at(2), at(3), at(10), at(20), at(21)], Some((at(0), at(30))));
    assert_eq!((busy.firings.as_slice(), busy.count, busy.matches), ([at(1), at(21)].as_slice(), 2, 7));
    let quiet = dry_run(When::None { minutes: 5 }, &[at(1), at(3), at(12)], Some((at(0), at(20))));
    assert_eq!(quiet.firings, [at(8), at(17)]);
    let empty = dry_run(When::None { minutes: 5 }, &[], None);
    assert_eq!((empty.count, empty.from), (0, None));
}

// ───────────── What to follow ─────────────

#[test]
fn rules_follow_only_the_running_containers_they_name() {
    let rules = [
        rule("r1", Scope::App("shop".into()), "level>=error", When::AtLeast { count: 5, minutes: 5 }, true),
        rule("r2", Scope::Container("aspire-dashboard".into()), "Unhandled", When::AtLeast { count: 1, minutes: 1 }, true),
        rule("r3", Scope::App("blog".into()), "boom", When::None { minutes: 10 }, false),
        rule("r4", Scope::Container("shop-api-1".into()), "slow", When::AtLeast { count: 3, minutes: 1 }, true),
    ];
    let containers = [
        container("a1", "shop-api-1", Some("shop"), Some("api"), ContainerState::Running),
        container("w1", "shop-worker-1", Some("shop"), Some("worker"), ContainerState::Exited),
        container("d1", "aspire-dashboard", None, None, ContainerState::Running),
        container("b1", "blog-web-1", Some("blog"), Some("web"), ContainerState::Running),
        container("o1", "other", None, None, ContainerState::Running),
    ];
    let target = |id: &str, name: &str, source: &str, rules: &[&str]| Target {
        id: id.into(),
        name: name.into(),
        source: source.into(),
        rules: rules.iter().map(|r| r.to_string()).collect(),
    };
    assert_eq!(
        plan(&rules, &containers),
        [target("a1", "shop-api-1", "api", &["r1", "r4"]), target("d1", "aspire-dashboard", "aspire-dashboard", &["r2"])],
        "stopped containers, disabled rules and containers no rule names are left alone"
    );
    assert!(plan(&[], &containers).is_empty());
}

#[test]
fn a_follow_reads_entries_with_their_traces() {
    let mut reader = Reader::default();
    reader.push(false, "2026-12-21T16:29:50.000000000Z ERROR Request failed");
    reader.push(false, "2026-12-21T16:29:50.000100000Z java.lang.NullPointerException: boom");
    reader.push(false, "2026-12-21T16:29:50.000200000Z \tat com.shop.Api.handle(Api.java:42)");
    reader.push(true, "2026-12-21T16:29:51.000000000Z level=warn msg=slow duration_ms=812");
    let done = reader.tick();
    assert_eq!(done.len(), 2);
    let (head, more) = done.iter().find(|(l, _)| l.stream == "stdout").unwrap();
    assert_eq!((head.level, more.len()), (Some(Level::Error), 2));
    assert!(reader.tick().is_empty(), "each entry once");
    reader.push(false, "2026-12-21T16:29:52.000000000Z INFO done");
    assert_eq!(reader.finish().len(), 1);
}

// ───────────── Rules ─────────────

#[test]
fn rules_are_checked_before_they_are_saved() {
    let when = When::AtLeast { count: 5, minutes: 5 };
    let ok = checked(&draft(" service:api level>=error ", when), "id".into(), 7).unwrap();
    assert_eq!((ok.query.as_str(), ok.created_ms, ok.enabled), ("service:api level>=error", 7, true));
    let refused = |d: Draft| checked(&d, "id".into(), 0).unwrap_err().to_string();
    assert_eq!(refused(Draft { name: "  ".into(), ..draft("x", when) }), "Name the rule.");
    assert!(refused(Draft { name: "x".repeat(81), ..draft("x", when) }).contains("up to 80"));
    assert_eq!(refused(draft(" ", when)), "Write the query the rule looks for.");
    assert!(refused(draft("level>=", when)).contains("Add a value after level>=."));
    assert!(refused(draft("boom @-15m", when)).contains("leave @ times out"));
    assert!(refused(draft("boom", When::AtLeast { count: 0, minutes: 5 })).contains("from 1 to 10000"));
    assert!(refused(draft("boom", When::AtLeast { count: 5, minutes: 0 })).contains("1 minute to 24 hours"));
    assert!(refused(draft("boom", When::None { minutes: 1441 })).contains("1 minute to 24 hours"));
    assert!(refused(Draft { scope: Scope::App("k8s/default/shop".into()), ..draft("boom", when) }).contains("Kubernetes"));
    assert!(refused(Draft { scope: Scope::Container(" ".into()), ..draft("boom", when) }).contains("Give the app's or container's name"));
}

#[tokio::test]
async fn rules_save_edit_toggle_and_remove() {
    let dir = temp("store");
    let when = When::AtLeast { count: 5, minutes: 5 };
    let first = save_draft(&dir, draft("level>=error", when)).await.unwrap();
    assert_eq!(first.id.len(), 16);
    let edited =
        save_draft(&dir, Draft { id: Some(first.id.clone()), name: "API failures".into(), ..draft("level>=warn", When::None { minutes: 10 }) }).await.unwrap();
    assert_eq!(
        (edited.id.as_str(), edited.created_ms, edited.name.as_str()),
        (first.id.as_str(), first.created_ms, "API failures"),
        "an edit keeps its id and age"
    );
    assert_eq!(load(&dir).rules.len(), 1);
    let kept = save_draft(&dir, Draft { id: Some(first.id.clone()), webhook: WebhookChange::Keep { lines: true }, ..draft("x", when) }).await.unwrap_err();
    assert!(kept.to_string().contains("no webhook to keep"));
    let gone = save_draft(&dir, Draft { id: Some("nope".into()), ..draft("x", when) }).await.unwrap_err();
    assert!(gone.to_string().contains("That rule is gone"));
    assert!(
        save_draft(&dir, Draft { webhook: WebhookChange::Set { url: "http://hooks.example.com/x".into(), lines: false }, ..draft("x", when) }).await.is_err()
    );

    toggle(&dir, &first.id, false).unwrap();
    assert!(!load(&dir).rules[0].enabled);
    remove(&dir, &first.id).await.unwrap();
    assert!(load(&dir).rules.is_empty());
    remove(&dir, &first.id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_shipped_rules_file_still_reads() {
    let store: Store = crate::persist::fixtures::load("v0.12.0/log-alerts.json");
    assert_eq!(store.rules.len(), 2);
    let api = &store.rules[0];
    assert_eq!((api.when, api.webhook.as_ref().map(|w| w.host.as_str())), (When::AtLeast { count: 5, minutes: 5 }, Some("hooks.slack.com")));
    assert!(!store.rules[1].enabled);
    assert_eq!(store.rules[1].when, When::None { minutes: 10 });
    for r in &store.rules {
        let d = Draft {
            id: None,
            name: r.name.clone(),
            scope: r.scope.clone(),
            query: r.query.clone(),
            when: r.when,
            enabled: r.enabled,
            webhook: WebhookChange::None,
        };
        checked(&d, r.id.clone(), r.created_ms).unwrap_or_else(|e| panic!("{}: {e}", r.name));
    }
    let text = std::fs::read_to_string(crate::persist::fixtures::path("v0.12.0/log-alerts.json")).unwrap();
    assert!(!text.contains("https://"), "a webhook's address is never in the file");
}

// ───────────── Firings ─────────────

fn firing(kind: FiringKind) -> Firing {
    Firing {
        rule: "r1".into(),
        rule_name: "API errors".into(),
        at: 1_797_870_600_000,
        engine: EngineKind::Docker,
        scope: Scope::App("shop".into()),
        container: Some("shop-api-1".into()),
        container_id: Some("a1b2c3d4e5f6".into()),
        kind,
        matches: 7,
        minutes: 5,
        query: "level>=error".into(),
        lines: vec!["checkout failed: card_declined".into(), "POST /checkout 402 Authorization: Bearer [redacted]".into()],
        changes: vec!["7:24 AM: Recreated api with a new image, by you".into()],
    }
}

#[test]
fn a_firing_reads_as_one_sentence_and_sends_its_lines_only_when_asked() {
    let f = firing(FiringKind::AtLeast);
    assert_eq!(webhook::sentence(&f), "API errors: 7 lines matched level>=error within 5 minutes on shop-api-1.");
    let quiet = Firing { kind: FiringKind::None, matches: 0, container: None, ..firing(FiringKind::None) };
    assert_eq!(webhook::sentence(&quiet), "API errors: no line matched level>=error for 5 minutes on shop.");

    let mut r = rule("r1", Scope::App("shop".into()), "level>=error", When::AtLeast { count: 5, minutes: 5 }, true);
    r.webhook = Some(Webhook { host: "hooks.slack.com".into(), lines: false });
    let body = webhook::payload(&r, &f);
    assert_eq!(body["text"], webhook::sentence(&f));
    assert_eq!((body["app"].as_str(), body["container"].as_str(), body["matches"].as_u64()), (Some("shop"), Some("shop-api-1"), Some(7)));
    assert_eq!(body["firedAt"], "2026-12-21T16:30:00Z");
    assert_eq!(body["rule"]["when"], "at least 5 matches in 5 minutes");
    assert!(body.get("lines").is_none(), "no lines unless the rule asks");
    r.webhook = Some(Webhook { host: "hooks.slack.com".into(), lines: true });
    assert_eq!(webhook::payload(&r, &f)["lines"], json!(f.lines));
    let test = webhook::test_payload(&r, false);
    assert_eq!((test["test"].as_bool(), test.get("lines").is_none()), (Some(true), true));
}

#[test]
fn a_fired_rule_is_an_insight_with_what_changed_around_then() {
    let now = 1_797_870_600_000u64 + 3 * 60_000;
    let gathered = crate::insights::Gathered { log_alerts: vec![firing(FiringKind::AtLeast)], ..Default::default() };
    let found = crate::insights::detect::detect(EngineKind::Docker, &Observed::default(), &gathered, now);
    let i = found.iter().find(|i| i.kind == InsightKind::LogAlert).expect("an insight");
    assert_eq!((i.severity, i.subject.kind, i.subject.name.as_str()), (Severity::Warning, SubjectKind::App, "shop"));
    assert_eq!(i.title, "API errors fired on shop-api-1");
    assert_eq!(i.detail, "7 lines matched level>=error within 5 minutes, 3 minutes ago.");
    assert!(i.evidence.contains(&"Changes around then:".to_string()));
    assert!(i.evidence.iter().any(|e| e.starts_with("Matched: POST /checkout")));
    match &i.action {
        Some(crate::insights::Action::Open { href, .. }) => assert_eq!(href, "/apps/shop?tab=logs&q=level%3E%3Derror"),
        other => panic!("{other:?}"),
    }
}

// ───────────── Webhooks ─────────────

#[test]
fn webhooks_are_called_over_https_only() {
    let url = webhook::check(" https://hooks.slack.com/services/T000/B000/XXXX ").unwrap();
    assert_eq!(webhook::host(&url), "hooks.slack.com");
    assert_eq!(webhook::host(&webhook::check("https://127.0.0.1:8443/hook").unwrap()), "127.0.0.1:8443");
    for bad in ["", "http://hooks.example.com/x", "ftp://example.com", "hooks.example.com/x", "https://exa mple.com", "https://"] {
        assert!(webhook::check(bad).is_err(), "{bad}");
    }
    assert!(webhook::check(&format!("https://example.com/{}", "a".repeat(2100))).is_err());
}

/// An HTTPS server on 127.0.0.1 that answers /hook with 204 and passes on what it was sent, and
/// sends /moved somewhere else over plain HTTP.
async fn webhook_server() -> (SocketAddr, Vec<u8>, mpsc::UnboundedReceiver<String>) {
    let (root, _, leaf, leaf_key) = crate::http::certs::tests::root_and_leaf("Quayside Test Root", "127.0.0.1");
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(leaf_key.serialize_der()).into();
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der().clone(), root.der().clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, tx) = (acceptor.clone(), tx.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                let mut seen = Vec::new();
                let mut buf = [0u8; 8192];
                // Headers, then as much body as they say.
                loop {
                    let Ok(n) = tls.read(&mut buf).await else { return };
                    if n == 0 {
                        break;
                    }
                    seen.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if seen.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&seen).to_string();
                let answer = if request.starts_with("POST /moved") {
                    format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{addr}/plain\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                } else {
                    "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n".to_string()
                };
                let _ = tx.send(request);
                let _ = tls.write_all(answer.as_bytes()).await;
                let _ = tls.shutdown().await;
            });
        }
    });
    (addr, root.der().to_vec(), rx)
}

#[tokio::test]
async fn a_webhook_gets_the_body_and_a_redirect_is_returned_not_followed() {
    let (addr, root, mut seen) = webhook_server().await;
    let settings = NetworkSettings { mode: Mode::Off, ..Default::default() };
    let config = Arc::new(Config::new(settings, None, Locks::default(), vec![root], None, &|_| None));
    let client = crate::http::client_for(Purpose::Webhook, &config).unwrap();
    let url = |path: &str| reqwest::Url::parse(&format!("https://{addr}{path}")).unwrap();

    let delivered = deliver(&client, &url("/hook"), &json!({ "text": "API errors fired" })).await;
    assert_eq!((delivered.ok, delivered.status, delivered.error.as_deref()), (true, Some(204), None));
    let request = seen.recv().await.unwrap();
    assert!(request.starts_with("POST /hook HTTP/1.1"), "{request}");
    assert!(request.contains(r#"{"text":"API errors fired"}"#), "{request}");

    let moved = deliver(&client, &url("/moved"), &json!({ "text": "x" })).await;
    assert_eq!((moved.ok, moved.status), (false, Some(307)));
    assert!(moved.error.unwrap().contains("Quayside calls only the address you gave"));
    seen.recv().await.unwrap();
    assert!(seen.try_recv().is_err(), "the redirect wasn't followed");

    // A webhook's path is its secret, so an error never names it.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let failed = deliver(&client, &reqwest::Url::parse(&format!("https://{closed}/services/T000/B000/SECRET")).unwrap(), &json!({})).await;
    let error = failed.error.unwrap();
    assert!(!failed.ok && !error.contains("SECRET") && error.contains(&closed.to_string()), "{error}");
}
