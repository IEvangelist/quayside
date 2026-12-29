//! A remote MCP server on 127.0.0.1 that wants a sign-in, and its authorization server, for tests:
//! protected resource metadata (RFC 9728), authorization server metadata (RFC 8414), registration
//! (RFC 7591), PKCE (S256), refresh, sessions and event streams. Nothing opens a browser: the test
//! plays it, following the sign-in page's redirect back to Quayside's listener itself.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};

use super::{
    Server, oauth,
    plan::Source,
    runtime::{Gateway, Phase, Stopped},
};
use crate::{
    engine::{Backend, model::EngineKind},
    locks::LockExt,
};

/// What the stand-in saw and how it behaves.
#[derive(Default)]
pub struct Seen {
    /// Tokens it takes now.
    pub valid: Vec<String>,
    /// Every Authorization header that reached the MCP endpoint, in order.
    pub bearers: Vec<String>,
    /// The sign-in page's request, as the browser brought it.
    pub authorize: BTreeMap<String, String>,
    pub registered: Vec<Value>,
    pub tokens_issued: usize,
    /// Methods the MCP endpoint answered, and whether each came with the session it gave.
    pub methods: Vec<(String, bool)>,
    pub deleted: bool,
    /// Leaves S256 out of its metadata, which Quayside refuses.
    pub no_pkce: bool,
}

pub struct Standin {
    pub origin: String,
    pub seen: Arc<Mutex<Seen>>,
}

fn reply(status: StatusCode, headers: &[(&str, &str)], body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    for (k, v) in headers {
        response.headers_mut().insert(http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
    }
    response
}

fn json_reply(value: Value) -> Response<Full<Bytes>> {
    reply(StatusCode::OK, &[("Content-Type", "application/json")], value.to_string())
}

fn form(body: &[u8]) -> BTreeMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{}", String::from_utf8_lossy(body))).unwrap().query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

impl Standin {
    pub async fn start() -> Standin {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen { valid: vec!["token-1".into()], ..Seen::default() }));
        let (served, at) = (seen.clone(), origin.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (seen, origin) = (served.clone(), at.clone());
                tokio::spawn(async move {
                    let service = service_fn(move |req| answer(seen.clone(), origin.clone(), req));
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
        Standin { origin, seen }
    }

    pub fn url(&self) -> String {
        format!("{}/mcp", self.origin)
    }

    /// Plays the browser: opens the sign-in page, which sends it straight back to Quayside.
    pub fn browser(&self) -> oauth::Opener {
        Arc::new(|page: &str| {
            let page = page.to_string();
            tokio::spawn(async move {
                let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build().unwrap();
                let answer = client.get(&page).send().await.unwrap();
                let back = answer.headers().get("location").unwrap().to_str().unwrap().to_string();
                assert!(back.starts_with("http://127.0.0.1:"), "the sign-in comes back to this computer only: {back}");
                client.get(&back).send().await.unwrap();
            });
            Ok(())
        })
    }
}

async fn answer(seen: Arc<Mutex<Seen>>, origin: String, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let query: BTreeMap<String, String> = reqwest::Url::parse(&format!("http://x{}", req.uri()))
        .map(|u| u.query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect())
        .unwrap_or_default();
    let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let (bearer, session) = (header("authorization"), header("mcp-session-id"));
    let body = req.into_body().collect().await.map(|b| b.to_bytes().to_vec()).unwrap_or_default();
    let mut seen = seen.lock_safe();
    let resource = format!("{origin}/mcp");
    Ok(match (method, path.as_str()) {
        (Method::GET, "/.well-known/oauth-protected-resource/mcp") => {
            json_reply(json!({ "resource": resource, "authorization_servers": [format!("{origin}/auth")], "scopes_supported": ["tools"] }))
        }
        (Method::GET, "/.well-known/oauth-authorization-server/auth") => json_reply(json!({
            "issuer": format!("{origin}/auth"),
            "authorization_endpoint": format!("{origin}/auth/authorize"),
            "token_endpoint": format!("{origin}/auth/token"),
            "registration_endpoint": format!("{origin}/auth/register"),
            "code_challenge_methods_supported": if seen.no_pkce { json!(["plain"]) } else { json!(["S256"]) },
        })),
        (Method::POST, "/auth/register") => {
            seen.registered.push(serde_json::from_slice(&body).unwrap_or(Value::Null));
            reply(StatusCode::CREATED, &[("Content-Type", "application/json")], json!({ "client_id": "client-1" }).to_string())
        }
        (Method::GET, "/auth/authorize") => {
            let back = format!("{}?code=code-1&state={}", query["redirect_uri"], query["state"]);
            seen.authorize = query;
            reply(StatusCode::FOUND, &[("Location", &back)], "")
        }
        (Method::POST, "/auth/token") => {
            let f = form(&body);
            let ok = match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") => {
                    f.get("code").map(String::as_str) == Some("code-1")
                        && f.get("client_id").map(String::as_str) == Some("client-1")
                        && f.get("resource") == Some(&resource)
                        && f.get("redirect_uri") == seen.authorize.get("redirect_uri")
                        && f.get("code_verifier").map(|v| oauth::challenge(v)).as_ref() == seen.authorize.get("code_challenge")
                }
                Some("refresh_token") => f.get("refresh_token").map(String::as_str) == Some("refresh-1") && f.get("resource") == Some(&resource),
                _ => false,
            };
            if !ok {
                return Ok(reply(StatusCode::BAD_REQUEST, &[("Content-Type", "application/json")], json!({ "error": "invalid_grant" }).to_string()));
            }
            seen.tokens_issued += 1;
            let token = format!("token-{}", seen.tokens_issued);
            seen.valid.push(token.clone());
            json_reply(json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "refresh_token": "refresh-1" }))
        }
        (Method::DELETE, "/mcp") => {
            seen.deleted = session.as_deref() == Some("session-1");
            reply(StatusCode::OK, &[], "")
        }
        (Method::POST, "/mcp") => {
            seen.bearers.push(bearer.clone().unwrap_or_default());
            let signed_in = bearer.as_deref().and_then(|b| b.strip_prefix("Bearer ")).is_some_and(|t| seen.valid.iter().any(|v| v == t));
            if !signed_in {
                let challenge = format!("Bearer error=\"invalid_token\", resource_metadata=\"{origin}/.well-known/oauth-protected-resource/mcp\"");
                return Ok(reply(StatusCode::UNAUTHORIZED, &[("WWW-Authenticate", &challenge)], ""));
            }
            let message: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let name = message["method"].as_str().unwrap_or_default().to_string();
            seen.methods.push((name.clone(), session.as_deref() == Some("session-1")));
            let id = message["id"].clone();
            match name.as_str() {
                "initialize" => {
                    let version = message["params"]["protocolVersion"].clone();
                    let result =
                        json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": "standin", "version": "1.0.0" } });
                    reply(
                        StatusCode::OK,
                        &[("Content-Type", "application/json"), ("Mcp-Session-Id", "session-1")],
                        json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string(),
                    )
                }
                n if n.starts_with("notifications/") => reply(StatusCode::ACCEPTED, &[], ""),
                "tools/list" => {
                    let tools = json!([{ "name": "echo", "description": "Says the text back.", "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } } } }]);
                    let event = format!("event: message\ndata: {}\n\n", json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools } }));
                    reply(StatusCode::OK, &[("Content-Type", "text/event-stream")], event)
                }
                "tools/call" => {
                    let text = format!("echo: {}", message["params"]["arguments"]["text"].as_str().unwrap_or_default());
                    json_reply(json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text }] } }))
                }
                _ => json_reply(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "no such method" } })),
            }
        }
        _ => reply(StatusCode::NOT_FOUND, &[], ""),
    })
}

/// A remote server record, saved in `dir`.
pub fn remote(dir: &std::path::Path, name: &str, url: &str) -> Server {
    let server = Server { source: Source::Remote { url: url.into() }, ..super::tests::added(dir, name, &[]) };
    let saved = server.clone();
    super::change(dir, move |list| {
        list.retain(|s| s.name != saved.name);
        list.push(saved);
        Ok(())
    })
    .unwrap();
    server
}

fn gateway(dir: &std::path::Path) -> Arc<Gateway> {
    let backend = Backend { kind: EngineKind::Docker, exe: dir.join("no-engine"), prefix: Vec::new() };
    Gateway::for_tests(dir.to_path_buf(), Arc::new(super::launch::EngineLaunch { backend, dir: dir.to_path_buf() }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_server_asks_for_a_sign_in_and_gets_one_in_the_browser() {
    let standin = Standin::start().await;
    let dir = super::tests::dir("remote-sign-in");
    let server = remote(&dir, "standin", &standin.url());
    let g = gateway(&dir);

    let refused = g.call(&server, "echo", None, "Test Agent").await.unwrap_err();
    assert!(refused.starts_with(oauth::SIGN_IN), "{refused}");
    assert_eq!(g.phase(&server.id), Some(Phase::SignIn), "its lamp asks for a sign-in");

    let url = reqwest::Url::parse(&standin.url()).unwrap();
    oauth::sign_in(&server.id, &url, standin.browser()).await.unwrap();
    assert!(oauth::signed_in(&server.id));
    {
        let seen = standin.seen.lock_safe();
        let page = &seen.authorize;
        assert_eq!((page["response_type"].as_str(), page["code_challenge_method"].as_str(), page["client_id"].as_str()), ("code", "S256", "client-1"));
        assert_eq!((page["resource"].as_str(), page["scope"].as_str()), (standin.url().as_str(), "tools"));
        assert!(page["redirect_uri"].starts_with("http://127.0.0.1:") && page["redirect_uri"].ends_with("/callback"), "{}", page["redirect_uri"]);
        assert_eq!(seen.registered[0]["token_endpoint_auth_method"], "none");
    }

    let result = g.call(&server, "echo", json!({ "text": "hi" }).as_object().cloned(), "Test Agent").await.unwrap();
    assert_eq!(result.content[0].as_text().unwrap().text, "echo: hi");
    assert_eq!(g.phase(&server.id), None);
    assert_eq!(standin.seen.lock_safe().bearers.last().map(String::as_str), Some("Bearer token-1"));

    standin.seen.lock_safe().valid = Vec::new();
    standin.seen.lock_safe().valid.push("token-2".into());
    let result = g.call(&server, "echo", json!({ "text": "again" }).as_object().cloned(), "Test Agent").await.unwrap();
    assert_eq!(result.content[0].as_text().unwrap().text, "echo: again", "an expired token is renewed once and the call goes on");
    assert_eq!(standin.seen.lock_safe().bearers.last().map(String::as_str), Some("Bearer token-2"));
    let saved: oauth::Saved = serde_json::from_str(&super::secrets::get(&super::secrets::oauth_name(&server.id)).unwrap()).unwrap();
    assert_eq!(saved.access, "token-2", "and kept for next time");
    {
        let seen = standin.seen.lock_safe();
        assert!(
            seen.methods.iter().filter(|(m, _)| m != "initialize").all(|(_, with_session)| *with_session),
            "every message after the first carries the session: {:?}",
            seen.methods
        );
        assert!(seen.methods.iter().any(|(m, _)| m == "tools/list"), "the list came back as an event stream");
    }

    g.stop(&server, Stopped::By("you")).await.unwrap();
    for _ in 0..40 {
        if standin.seen.lock_safe().deleted {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(standin.seen.lock_safe().deleted, "stopping ends the server's session");
    oauth::sign_out(&server.id);
    assert!(!oauth::signed_in(&server.id));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_without_pkce_is_refused() {
    let standin = Standin::start().await;
    standin.seen.lock_safe().no_pkce = true;
    let url = reqwest::Url::parse(&standin.url()).unwrap();
    let opened = Arc::new(Mutex::new(0));
    let counted = opened.clone();
    let opener: oauth::Opener = Arc::new(move |_| {
        *counted.lock_safe() += 1;
        Ok(())
    });
    let refused = oauth::sign_in("0badc0de", &url, opener).await.unwrap_err().to_string();
    assert!(refused.contains("PKCE"), "{refused}");
    assert_eq!(*opened.lock_safe(), 0, "no browser opens");
    assert!(standin.seen.lock_safe().registered.is_empty());
}
