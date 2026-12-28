use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use reqwest::{Method, StatusCode};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::*;
use crate::layers::remote::{ImageRef, Registry};

// ───────────── Typing a mirror ─────────────

#[test]
fn mirrors_read_the_way_people_type_them() {
    let read = |text: &str| parse_mirror(text).unwrap();
    assert_eq!(read("mirror.gcr.io").url, "https://mirror.gcr.io");
    assert_eq!(read(" https://mirror.gcr.io/ ").url, "https://mirror.gcr.io");
    assert_eq!(read("localhost:5000").url, "http://localhost:5000", "a registry on this computer speaks plain HTTP, as the engines assume");
    assert_eq!(read("http://10.0.0.5:5000").scheme, Scheme::Http);
    assert_eq!(read("https://mirror.contoso.com:443").url, "https://mirror.contoso.com", "the default port is left out");
    let harbor = read("HTTPS://Harbor.Contoso.com/dockerhub-proxy/");
    assert_eq!(
        (harbor.url.as_str(), harbor.host.as_str(), harbor.namespace.as_deref()),
        ("https://harbor.contoso.com/dockerhub-proxy", "harbor.contoso.com", Some("dockerhub-proxy"))
    );
    assert_eq!(harbor.api("library/nginx", "manifests/1.29"), "https://harbor.contoso.com/v2/dockerhub-proxy/library/nginx/manifests/1.29");
    assert_eq!(harbor.location(), "harbor.contoso.com/dockerhub-proxy");
    assert_eq!(read("http://127.0.0.1:5000").root(), "http://127.0.0.1:5000/v2/");

    for (bad, says) in [
        ("", "Enter"),
        ("ftp://mirror.contoso.com", "ftp://"),
        ("https://mirror.contoso.com/v2/", "/v2"),
        ("https://mirror.contoso.com/?token=abc", "query"),
        ("https://mirror.contoso.com/DockerHub", "lower-case"),
        ("https://mirror.contoso.com/a//b", "lower-case"),
        ("https://", "address"),
    ] {
        let e = parse_mirror(bad).unwrap_err();
        assert!(e.contains(says), "{bad}: {e}");
    }
    let signed = parse_mirror("https://build:hunter2@mirror.contoso.com").unwrap_err();
    assert!(signed.contains("can't hold a sign-in") && signed.contains("mirror.contoso.com") && !signed.contains("hunter2"), "{signed}");
}

#[test]
fn mirrors_stand_in_for_a_whole_registry() {
    for (text, upstream) in [
        ("docker.io", "docker.io"),
        ("https://index.docker.io/v1/", "docker.io"),
        ("registry-1.docker.io", "docker.io"),
        ("GHCR.io", "ghcr.io"),
        ("myregistry.azurecr.io:443", "myregistry.azurecr.io:443"),
    ] {
        assert_eq!(parse_upstream(text).as_deref(), Ok(upstream), "{text}");
    }
    assert!(parse_upstream("ghcr.io/contoso").unwrap_err().contains("just its host, ghcr.io"));
    assert!(parse_upstream("").is_err() && parse_upstream("*.azurecr.io").is_err() && parse_upstream("bad host").is_err());
    assert_eq!((label("docker.io").as_str(), label("harbor.contoso.com").as_str()), ("Docker Hub", "harbor.contoso.com"));
}

fn saved(list: &[(&str, &[&str])]) -> Saved {
    Saved { registries: list.iter().map(|(u, m)| SavedRegistry { upstream: u.to_string(), mirrors: m.iter().map(|s| s.to_string()).collect() }).collect() }
}

#[test]
fn the_list_is_checked_and_tidied_before_saving() {
    let tidy = saved(&[("index.docker.io", &["mirror.gcr.io", "http://10.0.0.5:5000"]), ("quay.io", &[])]).validated().unwrap();
    assert_eq!(tidy, saved(&[("docker.io", &["https://mirror.gcr.io", "http://10.0.0.5:5000"])]), "names tidied, and empty registries go");
    assert!(
        saved(&[("docker.io", &["mirror.gcr.io", "https://mirror.gcr.io/"])])
            .validated()
            .unwrap_err()
            .contains("https://mirror.gcr.io is already in Docker Hub's list")
    );
    assert!(saved(&[("docker.io", &["a.contoso.com"]), ("Docker.io", &["b.contoso.com"])]).validated().unwrap_err().contains("twice"));
    assert!(saved(&[("docker.io", &["https://registry-1.docker.io"])]).validated().unwrap_err().contains("itself"));
    assert!(saved(&[("ghcr.io", &["ghcr.io"])]).validated().unwrap_err().contains("itself"));
    let many: Vec<String> = (0..=MAX_MIRRORS).map(|i| format!("m{i}.contoso.com")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(saved(&[("docker.io", &many)]).validated().unwrap_err().contains("more than"));
    assert!(saved(&[("docker.io", &["ftp://x"])]).validated().is_err());

    // A file written by hand keeps what reads, and says how much didn't.
    let (kept, dropped) =
        saved(&[("docker.io", &["mirror.gcr.io", "ftp://x"]), ("bad host", &["a.contoso.com"]), ("ghcr.io", &["harbor.contoso.com/ghcr-proxy"])]).tidy();
    assert_eq!(kept, saved(&[("docker.io", &["https://mirror.gcr.io"]), ("ghcr.io", &["https://harbor.contoso.com/ghcr-proxy"])]));
    assert_eq!(dropped, 2);
}

fn policy(value: serde_json::Value) -> crate::policy::Policy {
    crate::policy::from_value("policy.json", serde_json::json!({ "registries": { "mirrors": value } }))
}

#[test]
fn a_policy_sets_the_registries_it_names_and_locks_them() {
    let locked = managed(&policy(serde_json::json!({ "ghcr.io": ["harbor.contoso.com/ghcr-proxy"], "docker.io": ["https://mirror.contoso.com"] }))).unwrap();
    assert_eq!((locked.locked, locked.registries[0].0.as_str()), (true, "docker.io"), "Docker Hub first");
    let mine = saved(&[("docker.io", &["mirror.gcr.io"]), ("quay.io", &["harbor.contoso.com/quay-proxy"])]);
    let merged = merge(Some(&mine), Some(&locked));
    let summary: Vec<(&str, bool, &str)> = merged.iter().map(|u| (u.upstream.as_str(), u.locked, u.mirrors[0].url.as_str())).collect();
    assert_eq!(
        summary,
        [
            ("docker.io", true, "https://mirror.contoso.com"),
            ("ghcr.io", true, "https://harbor.contoso.com/ghcr-proxy"),
            ("quay.io", false, "https://harbor.contoso.com/quay-proxy")
        ],
        "the policy's registries replace yours; the rest of yours stay"
    );
    assert_eq!(merged[0].source.as_deref(), Some("policy.json"));

    let unlocked = managed(&policy(serde_json::json!({ "value": { "docker.io": ["https://mirror.contoso.com"] }, "locked": false }))).unwrap();
    let start = merge(None, Some(&unlocked));
    assert_eq!((start.len(), start[0].locked, start[0].source.as_deref()), (1, false, None), "where Quayside starts");
    assert_eq!(merge(Some(&mine), Some(&unlocked)), merge(Some(&mine), None), "until something's saved");
    assert_eq!(merge(Some(&Saved::default()), Some(&unlocked)), Vec::new(), "removing them all is saving something");
    assert!(managed(&crate::policy::Policy::default()).is_none());
}

#[test]
fn saving_keeps_the_registries_a_locked_policy_sets() {
    let locked = managed(&policy(serde_json::json!({ "docker.io": ["https://mirror.contoso.com"] }))).unwrap();
    let mine = saved(&[("docker.io", &["https://mirror.contoso.com"]), ("quay.io", &["harbor.contoso.com/quay-proxy"])]);
    assert_eq!(
        kept_for_saving(&mine, Some(&locked)).unwrap(),
        saved(&[("quay.io", &["https://harbor.contoso.com/quay-proxy"])]),
        "the policy's registry stays out of the file"
    );
    let changed = saved(&[("docker.io", &["https://mirror.gcr.io"])]);
    assert!(kept_for_saving(&changed, Some(&locked)).unwrap_err().contains("Your organization sets the mirrors for Docker Hub"));
    assert!(kept_for_saving(&saved(&[]), Some(&locked)).is_err(), "it can't be removed either");
    let unlocked = Managed { locked: false, ..locked };
    assert_eq!(kept_for_saving(&changed, Some(&unlocked)).unwrap(), saved(&[("docker.io", &["https://mirror.gcr.io"])]));
}

#[test]
fn mirrors_saved_by_0_12_0_still_load() {
    let file: Saved = crate::persist::fixtures::load("v0.12.0/mirrors.json");
    let (tidy, dropped) = file.tidy();
    assert_eq!(dropped, 0);
    let merged = merge(Some(&tidy), None);
    assert_eq!(merged.iter().map(|u| u.upstream.as_str()).collect::<Vec<_>>(), ["docker.io", "ghcr.io"]);
    assert_eq!(merged[0].mirrors[1].namespace.as_deref(), Some("dockerhub-proxy"));
}

// ───────────── Reads through mirrors ─────────────

/// A registry on 127.0.0.1 that answers fixed routes (`"GET /v2/app/manifests/1.0"`) and keeps
/// every request line it's sent. Anything else is 404.
struct Stub {
    host: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// A route the stub answers: the request line without its version, a status, and headers.
type Route = (String, u16, Vec<(&'static str, String)>);

async fn stub(routes: Vec<Route>) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else { return };
            let (routes, log) = (routes.clone(), log.clone());
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_string();
                let asked = line.rsplit_once(' ').map(|(l, _)| l.to_string()).unwrap_or_default();
                log.lock().unwrap().push(asked.clone());
                let (status, headers) = routes.iter().find(|(r, ..)| *r == asked).map(|(_, s, h)| (*s, h.clone())).unwrap_or((404, Vec::new()));
                let body = b"{}";
                let mut head = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
                for (k, v) in headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = socket.write_all(head.as_bytes()).await;
                if !asked.starts_with("HEAD") {
                    let _ = socket.write_all(body).await;
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    Stub { host, seen }
}

/// A mirror that's down: it takes each connection and drops it without a word. Counts them.
async fn down_counting() -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let count = Arc::new(Mutex::new(0));
    let counter = count.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            *counter.lock().unwrap() += 1;
            drop(socket);
        }
    });
    (host, count)
}

async fn down() -> String {
    down_counting().await.0
}

fn ok(route: &str) -> Route {
    (route.to_string(), 200, Vec::new())
}

fn image(registry: &Stub) -> ImageRef {
    ImageRef { registry: registry.host.clone(), api: registry.host.clone(), repository: "app".into(), reference: "1.0".into() }
}

#[tokio::test]
async fn reads_try_each_mirror_in_order_then_the_registry() {
    let registry = stub(vec![ok("GET /v2/app/manifests/1.0")]).await;
    let missing = stub(vec![]).await;
    let dead = parse_mirror(&format!("http://{}", down().await)).unwrap();
    let empty = parse_mirror(&format!("http://{}", missing.host)).unwrap();
    let mut reader = Registry::with_mirrors(image(&registry), vec![dead.clone(), empty.clone()]).unwrap();
    let answer = reader.request(Method::GET, "manifests/1.0", None).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert!(reader.via().is_none(), "the registry answered");
    assert_eq!(missing.seen(), ["GET /v2/app/manifests/1.0"], "the second mirror was asked after the first failed");
    assert_eq!(registry.seen(), ["GET /v2/app/manifests/1.0"]);
    assert!(!usable(&dead), "a mirror that couldn't be reached is skipped from now on");
    assert!(usable(&empty), "one that answered without the image isn't");
    assert_eq!((usage(&empty).passed, usage(&empty).served), (1, 0));
    assert!(usage(&dead).problem.is_some_and(|p| p.contains("Couldn't reach")));
}

#[tokio::test]
async fn a_mirror_that_has_it_answers_and_the_registry_isnt_asked() {
    let registry = stub(vec![ok("GET /v2/app/manifests/1.0")]).await;
    let mirror = stub(vec![ok("GET /v2/app/manifests/1.0"), ok("GET /v2/app/blobs/sha256:abc")]).await;
    let m = parse_mirror(&format!("http://{}", mirror.host)).unwrap();
    let mut reader = Registry::with_mirrors(image(&registry), vec![m.clone()]).unwrap();
    assert_eq!(reader.request(Method::GET, "manifests/1.0", None).await.unwrap().status(), StatusCode::OK);
    assert_eq!(reader.via().map(|m| m.url.clone()), Some(m.url.clone()));
    assert_eq!(reader.request(Method::GET, "blobs/sha256:abc", None).await.unwrap().status(), StatusCode::OK);
    assert!(registry.seen().is_empty(), "{:?}", registry.seen());
    assert_eq!(usage(&m).served, 2);
    assert!(usage(&m).last_served_ms.is_some());
}

#[tokio::test]
async fn a_mirrors_answer_stands_when_the_registry_cant_be_reached() {
    let mirror = stub(vec![]).await;
    let m = parse_mirror(&format!("http://{}", mirror.host)).unwrap();
    let gone = down().await;
    let image = ImageRef { registry: gone.clone(), api: gone, repository: "app".into(), reference: "9.9".into() };
    let mut reader = Registry::with_mirrors(image, vec![m]).unwrap();
    let answer = reader.request(Method::GET, "manifests/9.9", None).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NOT_FOUND, "the mirror's \"not found\" rather than \"couldn't reach\"");
}

#[tokio::test]
async fn a_mirror_with_a_path_serves_the_registry_under_it() {
    let mirror = stub(vec![ok("HEAD /v2/dockerhub-proxy/library/alpine/manifests/3.21")]).await;
    let m = parse_mirror(&format!("http://{}/dockerhub-proxy", mirror.host)).unwrap();
    let image = crate::layers::remote::parse_reference("alpine:3.21").unwrap();
    let mut reader = Registry::mirror_only(image, m).unwrap();
    assert_eq!(reader.request(Method::HEAD, "manifests/3.21", None).await.unwrap().status(), StatusCode::OK);
    assert_eq!(mirror.seen(), ["HEAD /v2/dockerhub-proxy/library/alpine/manifests/3.21"]);
}

/// Tests that change the list Quayside keeps take turns.
static LIST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Reads ask a mirror that's down once, then skip it for ten minutes: the first read pays for
/// the failed connection, and the reads after it go straight to the registry.
#[tokio::test]
async fn a_mirror_that_is_down_costs_one_connection_in_ten_minutes() {
    let _turn = LIST.lock().await;
    let registry = stub(vec![ok("GET /v2/app/manifests/1.0")]).await;
    let (dead_host, connections) = down_counting().await;
    let before = SAVED.read_safe().clone();
    *SAVED.write_safe() = Some(Some(saved(&[(&registry.host, &[&format!("http://{dead_host}")])])));
    let dead = parse_mirror(&format!("http://{dead_host}")).unwrap();
    assert_eq!(for_upstream(&registry.host), std::slice::from_ref(&dead));

    let mut times = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        let mut reader = Registry::new(image(&registry)).unwrap();
        assert_eq!(reader.request(Method::GET, "manifests/1.0", None).await.unwrap().status(), StatusCode::OK);
        times.push(started.elapsed());
    }
    let left_out = for_upstream(&registry.host);
    *SAVED.write_safe() = before;
    eprintln!("reads with a mirror that's down: first {:?}, then {:?} and {:?}", times[0], times[1], times[2]);
    assert!(left_out.is_empty(), "the mirror that's down is left out: {left_out:?}");
    assert_eq!(*connections.lock().unwrap(), 1, "one connection to the mirror that's down, for three reads");
    assert_eq!(registry.seen().len(), 3);
    let skipped = usage(&dead).skipped_until_ms.unwrap();
    let left = skipped.saturating_sub(crate::engine::build::now_ms());
    assert!(left > 9 * 60 * 1000 && left <= 10 * 60 * 1000, "{left} ms");
}

// ───────────── Health and Test ─────────────

#[tokio::test]
async fn mirror_health_is_kept_for_ten_minutes() {
    let mirror = stub(vec![ok("GET /v2/")]).await;
    let m = parse_mirror(&format!("http://{}", mirror.host)).unwrap();
    let list = vec![Upstream { upstream: "docker.io".into(), label: "Docker Hub".into(), mirrors: vec![m], locked: false, source: None }];
    let first = probe::health(&list, false).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].health, probe::Health::Warn, "plain HTTP: {}", first[0].summary);
    assert!(first[0].summary.contains("over plain HTTP"));
    let started = Instant::now();
    let again = probe::health(&list, false).await;
    eprintln!("health kept: read again in {:?}", started.elapsed());
    assert_eq!(again, first);
    assert_eq!(mirror.seen(), ["GET /v2/"], "the second look was the kept answer");
    probe::health(&list, true).await;
    assert_eq!(mirror.seen().len(), 2, "refresh checks again");
}

fn hub(mirror: &Mirror) -> Upstream {
    Upstream { upstream: "docker.io".into(), label: "Docker Hub".into(), mirrors: vec![mirror.clone()], locked: false, source: None }
}

#[tokio::test]
async fn the_test_checks_the_api_then_a_known_image() {
    let digest = format!("sha256:{}", "a".repeat(64));
    let mirror = stub(vec![ok("GET /v2/"), ("HEAD /v2/library/alpine/manifests/latest".into(), 200, vec![("docker-content-digest", digest.clone())])]).await;
    let m = parse_mirror(&format!("http://{}", mirror.host)).unwrap();
    let sent = Mutex::new(0);
    let report = probe::test(&m, &hub(&m), &|_| *sent.lock().unwrap() += 1).await;
    let steps: Vec<(&str, crate::http::probe::StepStatus)> = report.steps.iter().map(|s| (s.id, s.status)).collect();
    use crate::http::probe::StepStatus::*;
    assert_eq!(steps, [("connect", Warn), ("api", Pass), ("serves", Pass)], "{report:?}");
    assert!(report.steps[2].summary.contains("library/alpine:latest, sha256:aaaaaaaaaaaa"), "{}", report.steps[2].summary);
    let verdict = report.verdict.unwrap();
    assert_eq!(verdict.status, Warn, "plain HTTP");
    assert!(verdict.summary.contains("works as a mirror of Docker Hub"), "{}", verdict.summary);
    assert!(*sent.lock().unwrap() >= 4, "the report is sent as it fills in");
    assert_eq!(probe::kept(&m.url, "docker.io").unwrap().health, probe::Health::Warn);
}

#[tokio::test]
async fn the_test_says_what_a_mirror_is_missing() {
    let empty = stub(vec![ok("GET /v2/")]).await;
    let m = parse_mirror(&format!("http://{}", empty.host)).unwrap();
    let report = probe::test(&m, &hub(&m), &|_| {}).await;
    let verdict = report.verdict.unwrap();
    assert_eq!(verdict.status, crate::http::probe::StepStatus::Fail);
    assert!(verdict.summary.contains("doesn't look like a mirror of Docker Hub"), "{}", verdict.summary);
    assert!(verdict.fix.unwrap().contains("a path of its own"));

    let basic = || vec![("www-authenticate", "Basic realm=\"harbor\"".to_string())];
    let private = stub(vec![(String::from("GET /v2/"), 401, basic()), (String::from("HEAD /v2/library/alpine/manifests/latest"), 401, basic())]).await;
    let m = parse_mirror(&format!("http://{}", private.host)).unwrap();
    let report = probe::test(&m, &hub(&m), &|_| {}).await;
    let verdict = report.verdict.unwrap();
    assert_eq!((verdict.status, verdict.action), (crate::http::probe::StepStatus::Warn, Some(probe::MirrorAction::SignIn)), "{verdict:?}");

    let site = stub(vec![]).await;
    let m = parse_mirror(&format!("http://{}", site.host)).unwrap();
    let report = probe::test(&m, &hub(&m), &|_| {}).await;
    assert_eq!(report.steps.len(), 2, "nothing after the API step that failed");
    assert!(report.verdict.unwrap().summary.contains("isn't a registry at this address"));

    let gone = parse_mirror(&format!("http://{}", down().await)).unwrap();
    let report = probe::test(&gone, &hub(&gone), &|_| {}).await;
    assert_eq!(report.steps.len(), 1);
    assert_eq!(report.verdict.unwrap().status, crate::http::probe::StepStatus::Fail);
    assert!(!usable(&gone), "reads skip it too");
}
