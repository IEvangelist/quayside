//! Remote servers over MCP's Streamable HTTP transport: each message Quayside sends is a POST, and
//! the server answers with JSON or a short event stream. Quayside keeps the session the server
//! gives (`Mcp-Session-Id`), sends the headers you configured or your sign-in (`oauth`), and never
//! follows a redirect, so neither goes anywhere the server's entry didn't name.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use rmcp::{
    RoleClient,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::Transport as McpTransport,
};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, mpsc};

use super::oauth;
use crate::{locks::LockExt, telemetry::TimedSend};

/// The most POSTs in flight at once for one server.
const IN_FLIGHT: usize = 8;
/// The most one response may hold, and one event within it.
const MAX_RESPONSE: usize = 16 << 20;
const MAX_EVENT: usize = 4 << 20;
const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";

/// What one connection shares between its requests.
struct Shared {
    url: reqwest::Url,
    client: reqwest::Client,
    /// Headers from the server's settings, secret ones included. Never logged.
    headers: Vec<(String, String)>,
    sign_in: Option<Arc<oauth::Tokens>>,
    session: Mutex<Option<String>>,
    version: Mutex<Option<String>>,
    /// Set when the server answered 401 and no sign-in could answer it.
    needs_sign_in: Arc<AtomicBool>,
    to_client: mpsc::Sender<RxJsonRpcMessage<RoleClient>>,
    gate: Semaphore,
}

/// A remote server's connection, for rmcp's client.
pub struct Transport {
    incoming: mpsc::Receiver<RxJsonRpcMessage<RoleClient>>,
    shared: Arc<Shared>,
}

impl Transport {
    /// A connection to `url`, with these headers and, when you signed in, your tokens.
    pub fn new(url: reqwest::Url, headers: Vec<(String, String)>, sign_in: Option<Arc<oauth::Tokens>>, timeout: Duration) -> Result<Transport, String> {
        let purpose = if super::loopback_url(&url) { crate::http::Purpose::Loopback(timeout) } else { crate::http::Purpose::Mcp(timeout) };
        let client = crate::http::client(purpose).map_err(|e| format!("Quayside couldn't set up a connection: {e}"))?;
        let (to_client, incoming) = mpsc::channel(64);
        let shared = Arc::new(Shared {
            url,
            client,
            headers,
            sign_in,
            session: Mutex::default(),
            version: Mutex::default(),
            needs_sign_in: Arc::default(),
            to_client,
            gate: Semaphore::new(IN_FLIGHT),
        });
        Ok(Transport { incoming, shared })
    }

    /// Set once the server has said it needs a sign-in that Quayside doesn't have.
    pub fn sign_in_flag(&self) -> Arc<AtomicBool> {
        self.shared.needs_sign_in.clone()
    }
}

/// The error a JSON-RPC request gets when its POST failed, so the caller hears why at once.
fn failure(id: &Value, message: &str) -> Option<RxJsonRpcMessage<RoleClient>> {
    serde_json::from_value(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } })).ok()
}

/// The `resource_metadata` a 401's `WWW-Authenticate: Bearer` names, if it names one.
pub fn resource_metadata(header: &str) -> Option<String> {
    let at = header.find("resource_metadata=")?;
    let rest = &header[at + "resource_metadata=".len()..];
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split([',', ' ']).next()?,
    };
    reqwest::Url::parse(value).ok().filter(|u| u.scheme() == "https" || super::loopback_url(u)).map(|u| u.to_string())
}

impl Shared {
    async fn deliver(&self, message: Value) {
        if let Some(version) = message.pointer("/result/protocolVersion").and_then(Value::as_str).filter(|v| v.len() <= 40) {
            *self.version.lock_safe() = Some(version.to_string());
        }
        if let Ok(parsed) = serde_json::from_value::<RxJsonRpcMessage<RoleClient>>(message) {
            let _ = self.to_client.send(parsed).await;
        }
    }

    async fn deliver_all(&self, body: Value) {
        match body {
            Value::Array(items) => {
                for item in items {
                    self.deliver(item).await;
                }
            }
            one => self.deliver(one).await,
        }
    }

    fn request(&self, body: &[u8], bearer: Option<&str>) -> reqwest::RequestBuilder {
        let mut request = self
            .client
            .post(self.url.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .body(body.to_vec());
        for (name, value) in &self.headers {
            request = request.header(name.as_str(), value.as_str());
        }
        if let Some(token) = bearer {
            request = request.bearer_auth(token);
        }
        if let Some(session) = self.session.lock_safe().clone() {
            request = request.header(SESSION_HEADER, session);
        }
        if let Some(version) = self.version.lock_safe().clone() {
            request = request.header(VERSION_HEADER, version);
        }
        request
    }

    /// Sends one message and hands what comes back to the client.
    async fn exchange(&self, body: &[u8]) -> Result<(), String> {
        let mut refreshed = false;
        loop {
            let bearer = match &self.sign_in {
                Some(tokens) => Some(tokens.access().await?),
                None => None,
            };
            let response = self.request(body, bearer.as_deref()).send_timed().await.map_err(|e| format!("Quayside couldn't reach the server: {e}"))?;
            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                if let Some(tokens) = self.sign_in.as_ref().filter(|_| !refreshed) {
                    refreshed = true;
                    if tokens.refresh().await.is_ok() {
                        continue;
                    }
                }
                self.needs_sign_in.store(true, Ordering::SeqCst);
                return Err(format!("{}{}", oauth::SIGN_IN, "The server asked Quayside to sign in."));
            }
            if status == reqwest::StatusCode::NOT_FOUND && self.session.lock_safe().is_some() {
                *self.session.lock_safe() = None;
                return Err("The server ended its session. Quayside starts a new one on the next call.".into());
            }
            if status.is_redirection() {
                return Err(format!("The server answered {status}, sending Quayside elsewhere, which it doesn't follow."));
            }
            if !status.is_success() {
                return Err(format!("The server answered {status}."));
            }
            if let Some(session) = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_graphic()))
            {
                *self.session.lock_safe() = Some(session.to_string());
            }
            if status == reqwest::StatusCode::ACCEPTED {
                return Ok(());
            }
            let streamed = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("text/event-stream"));
            return if streamed { self.read_events(response).await } else { self.read_json(response).await };
        }
    }

    async fn read_json(&self, response: reqwest::Response) -> Result<(), String> {
        let bytes = crate::http::read_capped(response, MAX_RESPONSE as u64).await.map_err(|e| format!("The server's answer didn't arrive whole: {e}"))?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let body: Value = serde_json::from_slice(&bytes).map_err(|e| format!("The server sent something that isn't JSON: {e}"))?;
        self.deliver_all(body).await;
        Ok(())
    }

    /// Reads a response's event stream until it ends: each event's `data` is one message.
    async fn read_events(&self, mut response: reqwest::Response) -> Result<(), String> {
        let mut pending: Vec<u8> = Vec::new();
        let mut data = String::new();
        let mut total = 0usize;
        loop {
            let chunk = response.chunk().await.map_err(|e| format!("The server's event stream broke off: {e}"))?;
            let Some(chunk) = chunk else { break };
            total += chunk.len();
            if total > MAX_RESPONSE {
                return Err("The server's answer was larger than Quayside takes.".into());
            }
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim_end_matches(['\n', '\r']);
                if line.is_empty() {
                    if !data.is_empty() {
                        if let Ok(message) = serde_json::from_str::<Value>(&data) {
                            self.deliver_all(message).await;
                        }
                        data.clear();
                    }
                } else if let Some(value) = line.strip_prefix("data:") {
                    if data.len() + value.len() > MAX_EVENT {
                        return Err("One of the server's events was larger than Quayside takes.".into());
                    }
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(value.strip_prefix(' ').unwrap_or(value));
                }
            }
        }
        if !data.is_empty()
            && let Ok(message) = serde_json::from_str::<Value>(&data)
        {
            self.deliver_all(message).await;
        }
        Ok(())
    }
}

impl McpTransport<RoleClient> for Transport {
    type Error = std::io::Error;

    fn send(&mut self, item: TxJsonRpcMessage<RoleClient>) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        let shared = self.shared.clone();
        async move {
            let value = serde_json::to_value(&item).map_err(std::io::Error::other)?;
            let body = serde_json::to_vec(&value).map_err(std::io::Error::other)?;
            let id = value.get("method").and(value.get("id")).filter(|id| !id.is_null()).cloned();
            // A tool's answer may take as long as the tool, so other messages don't wait for it.
            tokio::spawn(crate::telemetry::propagate(async move {
                let Ok(_permit) = shared.gate.acquire().await else { return };
                if let Err(message) = shared.exchange(&body).await
                    && let Some(answer) = id.as_ref().and_then(|id| failure(id, &message))
                {
                    let _ = shared.to_client.send(answer).await;
                }
            }));
            Ok(())
        }
    }

    fn receive(&mut self) -> impl std::future::Future<Output = Option<RxJsonRpcMessage<RoleClient>>> + Send {
        self.incoming.recv()
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        let session = self.shared.session.lock_safe().take();
        if let Some(session) = session {
            let ending = self.shared.client.delete(self.shared.url.clone()).header(SESSION_HEADER, session);
            let _ = tokio::time::timeout(Duration::from_secs(5), ending.send_timed()).await;
        }
        self.incoming.close();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_401_names_where_to_sign_in() {
        assert_eq!(
            resource_metadata(r#"Bearer error="invalid_token", resource_metadata="https://api.example.com/.well-known/oauth-protected-resource""#).as_deref(),
            Some("https://api.example.com/.well-known/oauth-protected-resource")
        );
        assert_eq!(resource_metadata("Bearer resource_metadata=https://a.example/m, scope=x").as_deref(), Some("https://a.example/m"));
        assert_eq!(resource_metadata(r#"Bearer resource_metadata="http://evil.example/m""#), None, "metadata comes over https");
        assert_eq!(resource_metadata(r#"Bearer resource_metadata="http://127.0.0.1:9/m""#).as_deref(), Some("http://127.0.0.1:9/m"));
        assert_eq!(resource_metadata("Basic realm=x"), None);
    }

    #[test]
    fn a_failed_post_answers_its_request() {
        let answer = failure(&json!(7), "The server answered 500.").unwrap();
        let value = serde_json::to_value(&answer).unwrap();
        assert_eq!((value["id"].clone(), value["error"]["message"].clone()), (json!(7), json!("The server answered 500.")));
    }
}
