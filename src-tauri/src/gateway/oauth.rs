//! Signing in to a remote MCP server, as MCP's authorization spec describes: the server's 401 names
//! its protected resource metadata (RFC 9728), which names its authorization server, whose own
//! metadata (RFC 8414) says where to send you. Quayside registers itself there (RFC 7591), opens
//! the sign-in page in your browser with PKCE (S256) and a resource indicator (RFC 8707), and hears
//! the answer on a one-time listener on 127.0.0.1. The tokens go to the credential store, and an
//! expired one is refreshed before it's sent.

use std::{sync::Arc, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::secrets;
use crate::{
    engine::error::{EngineError, EngineResult},
    telemetry::TimedSend,
};

/// Starts every error that means you need to sign in, so callers can tell it apart.
pub const SIGN_IN: &str = "Sign in needed: ";
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long Quayside waits for you to finish signing in.
pub const WAIT: Duration = Duration::from_secs(300);
/// A token this close to expiring is refreshed before it's sent.
const MARGIN_MS: u64 = 60_000;
const MAX_BODY: u64 = 1 << 20;

/// What a call is told when a server needs you to sign in first.
pub fn needs_sign_in(server: &str) -> EngineError {
    EngineError::Unsupported(format!("{SIGN_IN}{server} needs you to sign in. Open MCP servers on Quayside's AI page and choose Sign In, then try again."))
}

/// Opens the sign-in page: your browser in the app, the test itself in tests.
pub type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub access: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<u64>,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    pub resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// One server's sign-in, refreshed when it's about to expire.
pub struct Tokens {
    server: String,
    saved: tokio::sync::Mutex<Saved>,
}

impl Tokens {
    /// The sign-in saved for a server, if there is one.
    pub fn load(server: &str) -> Option<Arc<Tokens>> {
        let text = secrets::get(&secrets::oauth_name(server))?;
        let saved: Saved = serde_json::from_str(&text).ok()?;
        Some(Arc::new(Tokens { server: server.to_string(), saved: tokio::sync::Mutex::new(saved) }))
    }

    /// The access token to send, refreshed first when it's about to expire.
    pub async fn access(&self) -> Result<String, String> {
        let expiring = { self.saved.lock().await.expires_ms.is_some_and(|at| super::now_ms() + MARGIN_MS >= at) };
        if expiring && self.saved.lock().await.refresh.is_some() {
            self.refresh().await?;
        }
        Ok(self.saved.lock().await.access.clone())
    }

    /// Trades the refresh token for a new access token, and saves it.
    pub async fn refresh(&self) -> Result<(), String> {
        let mut saved = self.saved.lock().await;
        let refresh = saved.refresh.clone().ok_or("This sign-in can't be renewed. Sign in again.")?;
        let mut form = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh),
            ("client_id", saved.client_id.clone()),
            ("resource", saved.resource.clone()),
        ];
        if let Some(scope) = &saved.scope {
            form.push(("scope", scope.clone()));
        }
        let answer = token_request(&saved.token_endpoint, &form, saved.client_secret.as_deref()).await.map_err(|e| e.to_string())?;
        saved.access = answer.access;
        saved.expires_ms = answer.expires_ms;
        if answer.refresh.is_some() {
            saved.refresh = answer.refresh;
        }
        secrets::put(&secrets::oauth_name(&self.server), &serde_json::to_string(&*saved).unwrap_or_default()).map_err(|e| e.to_string())
    }
}

/// Forgets a server's sign-in.
pub fn sign_out(server: &str) {
    secrets::delete(&secrets::oauth_name(server));
}

/// Whether a server has a saved sign-in.
pub fn signed_in(server: &str) -> bool {
    secrets::get(&secrets::oauth_name(server)).is_some()
}

fn client_for(url: &reqwest::Url) -> EngineResult<reqwest::Client> {
    let purpose = if super::loopback_url(url) { crate::http::Purpose::Loopback(TIMEOUT) } else { crate::http::Purpose::Api(TIMEOUT) };
    crate::http::client(purpose).map_err(|e| EngineError::Io(format!("Quayside couldn't set up a connection: {e}")))
}

/// An endpoint from metadata: https, or anything on this computer.
fn endpoint(value: Option<&Value>, what: &str) -> EngineResult<reqwest::Url> {
    let raw = value.and_then(Value::as_str).ok_or_else(|| EngineError::Unsupported(format!("The server's sign-in doesn't name its {what}.")))?;
    let url = reqwest::Url::parse(raw).map_err(|_| EngineError::Unsupported(format!("The server's {what} isn't a URL.")))?;
    if url.scheme() != "https" && !super::loopback_url(&url) {
        return Err(EngineError::Unsupported(format!("The server's {what} isn't on HTTPS, so Quayside doesn't sign in there.")));
    }
    Ok(url)
}

async fn get_json(url: &reqwest::Url) -> Option<Value> {
    let client = client_for(url).ok()?;
    let response = client.get(url.clone()).header("Accept", "application/json").send_timed().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    crate::http::json_capped::<Value>(response, MAX_BODY).await.ok()
}

/// Where a server's protected resource metadata may be, most specific first (RFC 9728 section 3).
pub fn resource_metadata_urls(server: &reqwest::Url) -> Vec<reqwest::Url> {
    let mut out = Vec::new();
    let origin = server.origin().ascii_serialization();
    let path = server.path().trim_end_matches('/');
    if !path.is_empty()
        && let Ok(url) = reqwest::Url::parse(&format!("{origin}/.well-known/oauth-protected-resource{path}"))
    {
        out.push(url);
    }
    if let Ok(url) = reqwest::Url::parse(&format!("{origin}/.well-known/oauth-protected-resource")) {
        out.push(url);
    }
    out
}

/// Where an authorization server's metadata may be (RFC 8414 section 3, then OpenID Connect's).
pub fn authorization_metadata_urls(issuer: &reqwest::Url) -> Vec<reqwest::Url> {
    let origin = issuer.origin().ascii_serialization();
    let path = issuer.path().trim_end_matches('/');
    let mut out = Vec::new();
    for candidate in [
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{origin}/.well-known/openid-configuration{path}"),
        format!("{origin}{path}/.well-known/openid-configuration"),
    ] {
        if let Ok(url) = reqwest::Url::parse(&candidate)
            && !out.contains(&url)
        {
            out.push(url);
        }
    }
    out
}

/// The resource a token is for: the server's URL without its fragment (RFC 8707).
pub fn resource_of(server: &reqwest::Url) -> String {
    let mut url = server.clone();
    url.set_fragment(None);
    url.to_string()
}

/// A random value for PKCE and `state`.
fn random(bytes: usize) -> EngineResult<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| EngineError::Io(format!("This computer didn't provide random numbers: {e}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// The PKCE challenge for a verifier (S256).
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Form fields, encoded as `application/x-www-form-urlencoded`.
pub fn form_body(fields: &[(&str, String)]) -> String {
    let mut url = reqwest::Url::parse("http://form.invalid/").expect("a fixed URL parses");
    url.query_pairs_mut().extend_pairs(fields.iter().map(|(k, v)| (*k, v.as_str())));
    url.query().unwrap_or_default().to_string()
}

struct Answer {
    access: String,
    refresh: Option<String>,
    expires_ms: Option<u64>,
}

async fn token_request(endpoint: &str, form: &[(&str, String)], secret: Option<&str>) -> EngineResult<Answer> {
    let url = reqwest::Url::parse(endpoint).map_err(|_| EngineError::Unsupported("The server's token endpoint isn't a URL.".into()))?;
    let client = client_for(&url)?;
    let mut request = client.post(url).header("Content-Type", "application/x-www-form-urlencoded").header("Accept", "application/json").body(form_body(form));
    if let (Some(secret), Some((_, id))) = (secret, form.iter().find(|(k, _)| *k == "client_id")) {
        request = request.basic_auth(id, Some(secret));
    }
    let response = request
        .send_timed()
        .await
        .map_err(|e| EngineError::Command { message: "Quayside couldn't reach the server's sign-in.".into(), detail: Some(e.to_string()) })?;
    let status = response.status();
    let body: Value = crate::http::json_capped(response, MAX_BODY)
        .await
        .map_err(|e| EngineError::Command { message: "The server's sign-in sent something Quayside can't read.".into(), detail: Some(e.to_string()) })?;
    if !status.is_success() {
        let why = body.get("error_description").or_else(|| body.get("error")).and_then(Value::as_str).unwrap_or("no reason given");
        return Err(EngineError::Command { message: format!("The server's sign-in refused: {}", super::catalog::clean(why, 200)), detail: None });
    }
    let access = body
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| EngineError::Command { message: "The server's sign-in sent no access token.".into(), detail: None })?;
    if body.get("token_type").and_then(Value::as_str).is_some_and(|t| !t.eq_ignore_ascii_case("bearer")) {
        return Err(EngineError::Unsupported("The server's sign-in gave a kind of token Quayside doesn't send.".into()));
    }
    Ok(Answer {
        access: access.to_string(),
        refresh: body.get("refresh_token").and_then(Value::as_str).map(str::to_string),
        expires_ms: body.get("expires_in").and_then(Value::as_u64).map(|s| super::now_ms() + s.min(10 * 365 * 86_400) * 1000),
    })
}

/// What a server's sign-in needs, from its metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub authorization: reqwest::Url,
    pub token: reqwest::Url,
    pub registration: Option<reqwest::Url>,
    pub scope: Option<String>,
    pub resource: String,
}

/// Reads where to sign in: the protected resource metadata (from the 401, or found at its
/// well-known place), then its authorization server's metadata.
pub async fn discover(server: &reqwest::Url, named: Option<&str>) -> EngineResult<Plan> {
    let mut places: Vec<reqwest::Url> = named.and_then(|n| reqwest::Url::parse(n).ok()).into_iter().collect();
    places.extend(resource_metadata_urls(server));
    let mut resource_meta = None;
    for place in &places {
        if let Some(found) = get_json(place).await {
            resource_meta = Some(found);
            break;
        }
    }
    let issuers: Vec<reqwest::Url> = match &resource_meta {
        Some(meta) => meta
            .get("authorization_servers")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).filter_map(|s| reqwest::Url::parse(s).ok()).collect())
            .unwrap_or_default(),
        // Servers from before RFC 9728 put the authorization server's metadata at their own origin.
        None => reqwest::Url::parse(&server.origin().ascii_serialization()).ok().into_iter().collect(),
    };
    let scope = resource_meta
        .as_ref()
        .and_then(|m| m.get("scopes_supported"))
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty());
    for issuer in issuers.iter().filter(|i| i.scheme() == "https" || super::loopback_url(i)) {
        for place in authorization_metadata_urls(issuer) {
            let Some(meta) = get_json(&place).await else { continue };
            let methods: Vec<&str> = meta
                .get("code_challenge_methods_supported")
                .and_then(Value::as_array)
                .map(|m| m.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !methods.contains(&"S256") {
                return Err(EngineError::Unsupported("The server's sign-in doesn't offer PKCE (S256), which Quayside needs to sign in safely.".into()));
            }
            return Ok(Plan {
                authorization: endpoint(meta.get("authorization_endpoint"), "sign-in page")?,
                token: endpoint(meta.get("token_endpoint"), "token endpoint")?,
                registration: meta.get("registration_endpoint").map(|r| endpoint(Some(r), "registration endpoint")).transpose()?,
                scope,
                resource: resource_of(server),
            });
        }
    }
    Err(EngineError::Unsupported("Quayside didn't find where this server signs you in. Give it a token in its settings instead.".into()))
}

/// Registers Quayside with the authorization server, for this one redirect address.
async fn register(endpoint: &reqwest::Url, redirect: &str) -> EngineResult<(String, Option<String>)> {
    let client = client_for(endpoint)?;
    let metadata = json!({
        "client_name": "Quayside",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let response = client
        .post(endpoint.clone())
        .json(&metadata)
        .send_timed()
        .await
        .map_err(|e| EngineError::Command { message: "Quayside couldn't register with the server's sign-in.".into(), detail: Some(e.to_string()) })?;
    let status = response.status();
    let body: Value = crate::http::json_capped(response, MAX_BODY).await.unwrap_or(Value::Null);
    let id = body.get("client_id").and_then(Value::as_str).filter(|_| status.is_success()).ok_or_else(|| EngineError::Command {
        message: format!("The server's sign-in didn't register Quayside ({status})."),
        detail: body.get("error_description").and_then(Value::as_str).map(str::to_string),
    })?;
    Ok((id.to_string(), body.get("client_secret").and_then(Value::as_str).map(str::to_string)))
}

/// What the browser brought back to the listener: the code, or why there's none.
pub fn callback(request_line: &str, state: &str) -> Result<String, String> {
    let target = request_line.split_whitespace().nth(1).ok_or("The sign-in came back without an address.")?;
    let url = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).map_err(|_| "The sign-in came back with an address Quayside can't read.")?;
    if url.path() != "/callback" {
        return Err("That isn't the sign-in's answer.".into());
    }
    let pairs: std::collections::HashMap<String, String> = url.query_pairs().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if pairs.get("state").map(String::as_str) != Some(state) {
        return Err("The sign-in's answer didn't match the request Quayside made, so it was ignored.".into());
    }
    if let Some(error) = pairs.get("error") {
        return Err(match error.as_str() {
            "access_denied" => "You declined the sign-in.".to_string(),
            other => format!("The sign-in failed: {}", super::catalog::clean(pairs.get("error_description").unwrap_or(&other.to_string()), 200)),
        });
    }
    pairs.get("code").filter(|c| !c.is_empty()).cloned().ok_or_else(|| "The sign-in came back without a code.".into())
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Quayside</title><body style=\"font:16px system-ui;margin:3rem\"><h1>Signed in</h1><p>You can close this tab and go back to Quayside.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Quayside</title><body style=\"font:16px system-ui;margin:3rem\"><h1>Not signed in</h1><p>Go back to Quayside, which says what happened.</p>";

/// Waits on the listener for the browser to come back with the code.
async fn hear(listener: tokio::net::TcpListener, state: &str) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf)).await.ok().and_then(Result::ok).unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]);
        let line = head.lines().next().unwrap_or_default();
        // Browsers ask for a favicon too; that isn't the answer.
        if !line.starts_with("GET /callback") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        let result = callback(line, state);
        let page = if result.is_ok() { DONE_PAGE } else { FAILED_PAGE };
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        let _ = stream.shutdown().await;
        return result;
    }
}

/// Asks the server without a token, so its 401 names where its sign-in is described.
async fn probe(server: &reqwest::Url) -> Option<String> {
    let client = client_for(server).ok()?;
    let hello = json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "Quayside", "version": env!("CARGO_PKG_VERSION") } },
    });
    let response = client.post(server.clone()).header("Accept", "application/json, text/event-stream").json(&hello).send_timed().await.ok()?;
    if response.status() != reqwest::StatusCode::UNAUTHORIZED {
        return None;
    }
    response.headers().get(reqwest::header::WWW_AUTHENTICATE).and_then(|v| v.to_str().ok()).and_then(super::remote::resource_metadata)
}

/// Signs in to a server: discovery, registration, the browser, and the token. Saves the tokens.
pub async fn sign_in(server_id: &str, url: &reqwest::Url, open: Opener) -> EngineResult<()> {
    let named = probe(url).await;
    let plan = discover(url, named.as_deref()).await?;
    let registration = plan.registration.clone().ok_or_else(|| {
        EngineError::Unsupported(
            "This server's sign-in doesn't let apps register themselves, so Quayside can't sign in to it. Give it a token in its settings instead.".into(),
        )
    })?;
    // Loopback only: nothing else on the network can answer the sign-in.
    let listener =
        tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| EngineError::Io(format!("Quayside couldn't listen for the sign-in: {e}")))?;
    let port = listener.local_addr().map_err(|e| EngineError::Io(e.to_string()))?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let (client_id, client_secret) = register(&registration, &redirect).await?;
    let verifier = random(32)?;
    let state = random(16)?;
    let mut page = plan.authorization.clone();
    {
        let mut q = page.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("code_challenge", &challenge(&verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .append_pair("resource", &plan.resource);
        if let Some(scope) = &plan.scope {
            q.append_pair("scope", scope);
        }
    }
    open(page.as_str()).map_err(|e| EngineError::Io(format!("Quayside couldn't open your browser: {e}")))?;
    let code = match tokio::time::timeout(WAIT, hear(listener, &state)).await {
        Ok(Ok(code)) => code,
        Ok(Err(why)) => return Err(EngineError::InvalidInput(why)),
        Err(_) => return Err(EngineError::InvalidInput("Nobody finished signing in within 5 minutes. Sign in again when you're ready.".into())),
    };
    let form = [
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id.clone()),
        ("code_verifier", verifier),
        ("resource", plan.resource.clone()),
    ];
    let answer = token_request(plan.token.as_str(), &form, client_secret.as_deref()).await?;
    let saved = Saved {
        access: answer.access,
        refresh: answer.refresh,
        expires_ms: answer.expires_ms,
        token_endpoint: plan.token.to_string(),
        client_id,
        client_secret,
        resource: plan.resource,
        scope: plan.scope,
    };
    secrets::put(&secrets::oauth_name(server_id), &serde_json::to_string(&saved).map_err(|e| EngineError::Io(e.to_string()))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_looked_for_where_the_specs_put_it() {
        let server = reqwest::Url::parse("https://api.example.com/mcp/").unwrap();
        let places: Vec<String> = resource_metadata_urls(&server).iter().map(ToString::to_string).collect();
        assert_eq!(
            places,
            ["https://api.example.com/.well-known/oauth-protected-resource/mcp", "https://api.example.com/.well-known/oauth-protected-resource"]
        );
        let issuer = reqwest::Url::parse("https://auth.example.com/tenant1").unwrap();
        let places: Vec<String> = authorization_metadata_urls(&issuer).iter().map(ToString::to_string).collect();
        assert_eq!(
            places,
            [
                "https://auth.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://auth.example.com/.well-known/openid-configuration/tenant1",
                "https://auth.example.com/tenant1/.well-known/openid-configuration"
            ]
        );
        assert_eq!(resource_of(&reqwest::Url::parse("https://api.example.com/mcp#x").unwrap()), "https://api.example.com/mcp");
    }

    #[test]
    fn pkce_and_forms_are_encoded_as_the_specs_say() {
        // RFC 7636 appendix B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(
            form_body(&[("grant_type", "authorization_code".into()), ("redirect_uri", "http://127.0.0.1:5/callback".into())]),
            "grant_type=authorization_code&redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2Fcallback"
        );
    }

    #[test]
    fn the_browsers_answer_is_checked_against_the_request() {
        assert_eq!(callback("GET /callback?code=abc&state=s1 HTTP/1.1", "s1"), Ok("abc".to_string()));
        assert!(callback("GET /callback?code=abc&state=other HTTP/1.1", "s1").unwrap_err().contains("didn't match"));
        assert_eq!(callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1").unwrap_err(), "You declined the sign-in.");
        assert!(callback("GET /other?code=abc&state=s1 HTTP/1.1", "s1").is_err());
    }
}
