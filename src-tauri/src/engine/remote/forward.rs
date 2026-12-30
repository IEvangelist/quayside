//! A pipe (Windows) or socket (macOS and Linux) Quayside serves for one remote engine, so this
//! computer's docker CLI and Docker clients reach it without an SSH client of their own. Each
//! request goes to the engine over `ssh … <engine> system dial-stdio`, a process whose stdin and
//! stdout carry a connection to the engine's daemon. Those connections are kept between requests
//! (HTTP keep-alive), so a refresh costs a round trip rather than a new SSH sign-in, and a host
//! sees a handful of sessions rather than one per command. A stream (events, followed logs, a
//! terminal) has a connection to itself while it lasts.
//!
//! Only this user's processes can open it, as with Quayside's Docker API pipe (`mcp::pipe`).

use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::BodyExt;
use hyper::{
    body::{Body as _, Frame, Incoming, SizeHint},
    client::conn::http1::SendRequest,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;

use crate::{
    dockerapi::{
        proxy::{self, Body},
        upstream::ProcessIo,
    },
    engine::cli,
    locks::LockExt,
    mcp::pipe,
};

/// Connections kept for the next request, at most.
const MAX_IDLE_CONNECTIONS: usize = 4;
/// A kept connection older than this is dropped rather than used: the engine may have let it go.
const MAX_IDLE: Duration = Duration::from_secs(240);

/// The pipe or socket for a remote engine. Debug builds keep their own, apart from the installed app's.
pub fn address(id: &str) -> String {
    let debug = if cfg!(debug_assertions) { "-debug" } else { "" };
    #[cfg(windows)]
    {
        format!(r"\\.\pipe\quayside-remote-{id}{debug}")
    }
    #[cfg(unix)]
    {
        pipe::private_path(&format!("remote-{id}{debug}.sock")).display().to_string()
    }
}

/// The address as a docker CLI's `--host` (and `DOCKER_HOST`) takes it.
pub fn docker_host(address: &str) -> String {
    crate::dockerapi::docker_host(address)
}

/// Connections to the engine's daemon, kept between requests.
pub struct Upstream {
    exe: PathBuf,
    args: Vec<String>,
    idle: Mutex<Vec<(SendRequest<Body>, Instant)>>,
    made: std::sync::atomic::AtomicU64,
}

impl Upstream {
    pub fn new(exe: PathBuf, args: Vec<String>) -> Arc<Self> {
        Arc::new(Self { exe, args, idle: Mutex::new(Vec::new()), made: std::sync::atomic::AtomicU64::new(0) })
    }

    /// A connection ready for a request: a kept one when there is one, else a new one. The flag
    /// says whether it was kept, so a request that finds it gone can try a new one.
    async fn sender(&self) -> Result<(SendRequest<Body>, bool), String> {
        loop {
            let Some((mut sender, at)) = self.idle.lock_safe().pop() else { break };
            if at.elapsed() > MAX_IDLE || sender.is_closed() {
                continue;
            }
            // An idle connection is ready at once; one that's gone answers with an error.
            if let Ok(Ok(())) = tokio::time::timeout(Duration::from_secs(2), sender.ready()).await {
                return Ok((sender, true));
            }
        }
        self.connect().await.map(|s| (s, false))
    }

    async fn connect(&self) -> Result<SendRequest<Body>, String> {
        self.made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let io = ProcessIo::from_command(cli::command(&self.exe, &self.args)).map_err(|e| format!("Quayside couldn't start ssh: {e}"))?;
        let (mut sender, connection) = hyper::client::conn::http1::Builder::new().handshake(TokioIo::new(io)).await.map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            let _ = connection.with_upgrades().await;
        });
        sender.ready().await.map_err(|e| e.to_string())?;
        Ok(sender)
    }

    fn give_back(&self, sender: SendRequest<Body>) {
        if sender.is_closed() {
            return;
        }
        let mut idle = self.idle.lock_safe();
        // Connections nobody took for a while go now, rather than wait for a request to find them stale.
        idle.retain(|(kept, at)| at.elapsed() <= MAX_IDLE && !kept.is_closed());
        if idle.len() < MAX_IDLE_CONNECTIONS {
            idle.push((sender, Instant::now()));
        }
    }

    /// `GET path` from the engine's own API, over a kept connection, its body read whole; the
    /// connection is kept again for the next request. An error means the engine couldn't be
    /// reached; an answer the engine gave, whatever its status, comes back as it is. A kept
    /// connection the engine let go is replaced, since a GET is safe to send again.
    pub async fn get(self: &Arc<Self>, path: &str) -> Result<(StatusCode, Bytes), String> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (mut sender, kept) = self.sender().await?;
            let request = Request::get(path).header(http::header::HOST, "docker").body(proxy::empty_body()).map_err(|e| e.to_string())?;
            let response = match sender.send_request(request).await {
                Ok(response) => response,
                Err(_) if kept && attempt < 3 => continue,
                Err(e) => return Err(e.to_string()),
            };
            let status = response.status();
            let body = match response.into_body().collect().await {
                Ok(body) => body.to_bytes(),
                Err(_) if kept && attempt < 3 => continue,
                Err(e) => return Err(e.to_string()),
            };
            self.give_back(sender);
            return Ok((status, body));
        }
    }

    /// How many connections it has made, each an SSH sign-in on the host.
    pub fn connections_made(&self) -> u64 {
        self.made.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Opens a connection and sends `GET /_ping` over it, so the first real request doesn't wait
    /// for SSH. Returns the ping's round trip and the API version the engine names.
    pub async fn warm(self: &Arc<Self>) -> Result<(Duration, Option<String>), String> {
        let (mut sender, _) = self.sender().await?;
        let request = Request::get("/_ping").header(http::header::HOST, "docker").body(proxy::empty_body()).map_err(|e| e.to_string())?;
        let started = Instant::now();
        let response = sender.send_request(request).await.map_err(|e| e.to_string())?;
        let elapsed = started.elapsed();
        let status = response.status();
        let api = response.headers().get("api-version").and_then(|v| v.to_str().ok()).map(str::to_string);
        let _ = response.into_body().collect().await;
        if !status.is_success() {
            return Err(format!("The engine answered {status}."));
        }
        self.give_back(sender);
        Ok((elapsed, api))
    }

    pub fn drain(&self) {
        self.idle.lock_safe().clear();
    }

    /// Sends `GET /_ping` over each kept connection that has sat for `after`, without making a new
    /// one, so an engine that lets an idle connection go keeps it. Podman's service, started by its
    /// socket as hosts usually run it, lets a connection go after 10 s without a request.
    pub async fn keep_warm(self: &Arc<Self>, after: Duration) {
        let kept = self.idle.lock_safe().len();
        for _ in 0..kept {
            let next = {
                let mut idle = self.idle.lock_safe();
                let sat = idle.iter().position(|(_, at)| at.elapsed() >= after);
                sat.map(|i| idle.remove(i))
            };
            let Some((mut sender, _)) = next else { return };
            let Ok(request) = Request::get("/_ping").header(http::header::HOST, "docker").body(proxy::empty_body()) else { return };
            let pinged = tokio::time::timeout(Duration::from_secs(10), async {
                sender.ready().await.ok()?;
                let response = sender.send_request(request).await.ok()?;
                response.into_body().collect().await.ok()
            })
            .await;
            if let Ok(Some(_)) = pinged {
                self.give_back(sender);
            }
        }
    }

    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.idle.lock_safe().len()
    }
}

/// A response body that hands its connection back for the next request once it has been read to
/// the end. Dropped before that, the connection goes with it.
struct Returning {
    inner: Incoming,
    sender: Option<SendRequest<Body>>,
    upstream: Weak<Upstream>,
}

impl Returning {
    fn give_back(&mut self) {
        if let (Some(sender), Some(upstream)) = (self.sender.take(), self.upstream.upgrade()) {
            upstream.give_back(sender);
        }
    }
}

impl hyper::body::Body for Returning {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(None) = polled {
            self.give_back();
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for Returning {
    fn drop(&mut self) {
        if self.inner.is_end_stream() {
            self.give_back();
        }
    }
}

/// Joins an upgraded client connection to the engine's, as the Docker API endpoint does: input
/// that ends goes on as a half-close, and the client's side closes when the engine's output ends.
async fn join<C, U>(client: C, upstream: U)
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt;
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let (mut upstream_read, mut upstream_write) = tokio::io::split(upstream);
    let input = async {
        let _ = tokio::io::copy(&mut client_read, &mut upstream_write).await;
        let _ = upstream_write.shutdown().await;
        std::future::pending::<()>().await
    };
    let output = async {
        let _ = tokio::io::copy(&mut upstream_read, &mut client_write).await;
        let _ = client_write.flush().await;
    };
    tokio::select! {
        () = output => {}
        () = input => {}
    }
}

/// What a client sees when the engine can't be reached: the daemon's error shape, so the docker CLI
/// prints the message.
fn unreachable(label: &str, why: &str) -> Response<Body> {
    proxy::error(StatusCode::BAD_GATEWAY, format!("Quayside couldn't reach the engine on {label} over SSH: {why}"))
}

async fn handle(upstream: Arc<Upstream>, label: Arc<str>, mut req: Request<Incoming>) -> Response<Body> {
    let client_upgrade = proxy::wants_upgrade(req.headers()).then(|| hyper::upgrade::on(&mut req));
    let mut req = req.map(BodyExt::boxed);
    // A kept connection can be gone by the time it's used. A request that wasn't sent goes again on
    // a new connection; one that was sent can't be repeated safely.
    let mut attempt = 0;
    let mut response = loop {
        attempt += 1;
        let (mut sender, kept) = match upstream.sender().await {
            Ok(found) => found,
            Err(e) => return unreachable(&label, &e),
        };
        match sender.try_send_request(req).await {
            Ok(response) => {
                if response.status() != StatusCode::SWITCHING_PROTOCOLS {
                    let (parts, body) = response.into_parts();
                    let body = Returning { inner: body, sender: Some(sender), upstream: Arc::downgrade(&upstream) };
                    return Response::from_parts(parts, body.boxed());
                }
                break response;
            }
            Err(mut failed) => match failed.take_message() {
                Some(unsent) if kept && attempt < 3 => req = unsent,
                _ => return unreachable(&label, &failed.into_error().to_string()),
            },
        }
    };
    if let Some(client) = client_upgrade {
        let upgraded = hyper::upgrade::on(&mut response);
        tokio::spawn(async move {
            if let (Ok(client), Ok(upgraded)) = (client.await, upgraded.await) {
                join(TokioIo::new(client), TokioIo::new(upgraded)).await;
            }
        });
    }
    response.map(BodyExt::boxed)
}

async fn serve<S>(stream: S, upstream: Arc<Upstream>, label: Arc<str>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let service = service_fn(move |req: Request<Incoming>| {
        let (upstream, label) = (upstream.clone(), label.clone());
        async move { Ok::<_, Infallible>(handle(upstream, label, req).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).with_upgrades().await;
}

/// One remote engine's endpoint, while it's the engine in use.
pub struct Forwarder {
    pub address: String,
    pub upstream: Arc<Upstream>,
    command: Vec<String>,
    cancel: CancellationToken,
}

impl Forwarder {
    pub fn docker_host(&self) -> String {
        docker_host(&self.address)
    }

    fn stop(&self) {
        self.cancel.cancel();
        self.upstream.drain();
    }
}

static RUNNING: Mutex<Option<HashMap<String, Arc<Forwarder>>>> = Mutex::new(None);

/// Serves `address` for the engine `id`, reaching it with `exe args` (ssh and its dial-stdio
/// command). An endpoint already serving the same command keeps serving.
pub async fn start(id: &str, address: String, exe: PathBuf, args: Vec<String>, label: &str) -> io::Result<Arc<Forwarder>> {
    let mut command = vec![exe.display().to_string()];
    command.extend(args.iter().cloned());
    if let Some(running) = RUNNING.lock_safe().get_or_insert_with(HashMap::new).get(id).filter(|f| f.command == command && f.address == address) {
        return Ok(running.clone());
    }
    stop(id);
    let mut listener = pipe::Listener::bind_messages(&address).await?;
    let upstream = Upstream::new(exe, args);
    let cancel = CancellationToken::new();
    let forwarder = Arc::new(Forwarder { address, upstream: upstream.clone(), command, cancel: cancel.clone() });
    RUNNING.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), forwarder.clone());
    let label: Arc<str> = Arc::from(label);
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                _ = cancel.cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok(Some(stream)) => {
                    tokio::spawn(serve(stream, upstream.clone(), label.clone()));
                }
                Ok(None) => {}
                Err(e) => {
                    crate::telemetry::warn("Remote engine · listen", &*label, &e.to_string());
                    return;
                }
            }
        }
    });
    Ok(forwarder)
}

/// The endpoint serving engine `id`, while it does.
pub fn running(id: &str) -> Option<Arc<Forwarder>> {
    RUNNING.lock_safe().as_ref().and_then(|m| m.get(id).cloned())
}

/// Stops serving engine `id`; its kept connections close.
pub fn stop(id: &str) {
    if let Some(forwarder) = RUNNING.lock_safe().as_mut().and_then(|m| m.remove(id)) {
        forwarder.stop();
    }
}

/// Stops every endpoint, on exit.
pub fn stop_all() {
    let all: Vec<Arc<Forwarder>> = RUNNING.lock_safe().as_mut().map(|m| m.drain().map(|(_, f)| f).collect()).unwrap_or_default();
    for forwarder in all {
        forwarder.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_read_as_docker_hosts() {
        let address = address("0a1b2c3d");
        assert!(address.contains("remote-0a1b2c3d"));
        if cfg!(windows) {
            assert_eq!(docker_host(r"\\.\pipe\quayside-remote-0a1b2c3d"), "npipe:////./pipe/quayside-remote-0a1b2c3d");
        } else {
            assert_eq!(docker_host("/run/user/1000/quayside-1000/remote-0a1b2c3d.sock"), "unix:///run/user/1000/quayside-1000/remote-0a1b2c3d.sock");
        }
    }

    /// A stand-in for `ssh … docker system dial-stdio`: a small program that answers HTTP on its
    /// stdin and stdout, counting the connections it was started for. On Windows it's PowerShell,
    /// whose first start on a busy CI runner has taken longer than 30 s, so the tests below allow
    /// two minutes: they check what's forwarded, not how fast.
    fn fake_daemon() -> (PathBuf, Vec<String>) {
        if cfg!(windows) {
            let script = r#"$i=[Console]::OpenStandardInput();$o=[Console]::OpenStandardOutput();$r=New-Object IO.StreamReader($i);while(($l=$r.ReadLine()) -ne $null){if($l -eq ''){$b=[Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Length: 2`r`nApi-Version: 1.47`r`n`r`nOK");$o.Write($b,0,$b.Length);$o.Flush()}}"#;
            (
                PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
                vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script.into()],
            )
        } else {
            let script = r#"while IFS= read -r l; do l=$(printf '%s' "$l" | tr -d '\r'); if [ -z "$l" ]; then printf 'HTTP/1.1 200 OK\r\nContent-Length: 2\r\nApi-Version: 1.47\r\n\r\nOK'; fi; done"#;
            (PathBuf::from("sh"), vec!["-c".into(), script.into()])
        }
    }

    #[tokio::test]
    async fn requests_reuse_one_connection_and_streams_hand_it_back() {
        let (exe, args) = fake_daemon();
        let upstream = Upstream::new(exe, args);
        let (first, api) = upstream.warm().await.expect("the fake daemon answers a ping");
        assert!(first < Duration::from_secs(120));
        assert_eq!(api.as_deref(), Some("1.47"));
        assert_eq!(upstream.kept(), 1, "the ping's connection is kept");
        for _ in 0..3 {
            upstream.warm().await.unwrap();
            assert_eq!(upstream.kept(), 1, "each request takes the kept connection and gives it back");
        }
        upstream.drain();
        assert_eq!(upstream.kept(), 0);
    }

    /// The fake daemon, hanging up after 2 s without a request, as Podman's service does after 10 s.
    fn fake_daemon_letting_go() -> (PathBuf, Vec<String>) {
        if cfg!(windows) {
            let script = r#"$i=[Console]::OpenStandardInput();$o=[Console]::OpenStandardOutput();$r=New-Object IO.StreamReader($i);while($true){$t=$r.ReadLineAsync();if(-not $t.Wait(2000)){exit};$l=$t.Result;if($l -eq $null){exit};if($l -eq ''){$b=[Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Length: 2`r`nApi-Version: 1.47`r`n`r`nOK");$o.Write($b,0,$b.Length);$o.Flush()}}"#;
            (
                PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
                vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script.into()],
            )
        } else {
            let script = r#"while IFS= read -r -t 2 l; do l=${l%$'\r'}; if [ -z "$l" ]; then printf 'HTTP/1.1 200 OK\r\nContent-Length: 2\r\nApi-Version: 1.47\r\n\r\nOK'; fi; done"#;
            (PathBuf::from("bash"), vec!["-c".into(), script.into()])
        }
    }

    #[tokio::test]
    async fn pings_keep_a_connection_the_engine_would_let_go() {
        let (exe, args) = fake_daemon_letting_go();
        let upstream = Upstream::new(exe, args);
        upstream.warm().await.expect("the fake daemon answers a ping");
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(200)).await;
            upstream.keep_warm(Duration::from_millis(600)).await;
        }
        upstream.warm().await.unwrap();
        assert_eq!(upstream.connections_made(), 1, "pings kept the first connection past the daemon's 2 s");

        tokio::time::sleep(Duration::from_secs(3)).await;
        upstream.warm().await.unwrap();
        assert_eq!(upstream.connections_made(), 2, "a connection left without pings is let go, and replaced");
    }

    #[tokio::test]
    async fn the_endpoint_serves_requests_from_the_pipe() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (exe, args) = fake_daemon();
        let id = format!("t{:07x}", crate::telemetry::random_u64() as u32 >> 4);
        let address = pipe::test_address(&format!("remote-{id}"));
        let forwarder = start(&id, address.clone(), exe, args, "build-box").await.unwrap();
        for _ in 0..2 {
            let mut client = pipe::connect_named(&address).await.expect("the endpoint answers this user");
            client.write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\n\r\n").await.unwrap();
            let mut buf = vec![0u8; 256];
            let n = tokio::time::timeout(Duration::from_secs(120), client.read(&mut buf)).await.unwrap().unwrap();
            let text = String::from_utf8_lossy(&buf[..n]);
            assert!(text.starts_with("HTTP/1.1 200 OK"), "{text}");
            assert!(text.to_lowercase().contains("api-version: 1.47"), "{text}");
        }
        assert!(running(&id).is_some());
        // The last response hands its connection back as its body ends, on the server's task.
        let deadline = Instant::now() + Duration::from_secs(5);
        while forwarder.upstream.kept() == 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(forwarder.upstream.kept(), 1, "both clients' requests went over one connection");
        stop(&id);
        assert!(running(&id).is_none());
    }
}
