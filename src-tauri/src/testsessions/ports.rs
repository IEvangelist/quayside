//! Stable Ports: a container port from an image you pick also listens on a fixed port on
//! 127.0.0.1 while a test container from that image runs, forwarded to the random port
//! Testcontainers published. Connect a database tool to the fixed port once, and it reaches every
//! run's container.

use std::{
    collections::HashMap,
    io::ErrorKind,
    net::Ipv4Addr,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use super::recorder::{ForwardState, Recorder};
use crate::locks::LockExt;

const CONNECT: Duration = Duration::from_secs(3);
/// Rules kept at most.
pub const MAX_RULES: usize = 50;
/// How soon a stable port that couldn't listen tries again, and the longest it waits between tries.
const RETRY_FIRST: Duration = Duration::from_millis(100);
const RETRY_MOST: Duration = Duration::from_secs(5);
/// How long a port in use is tried before the forward says so. A connection to the listener that
/// just closed can keep the port busy that long: macOS keeps it while the connection lives.
const BUSY_FOR: Duration = Duration::from_secs(1);

/// An image's repository and tag, the way rules compare them: `postgres` for `postgres`,
/// `docker.io/library/postgres` and `index.docker.io/library/postgres:17`; digests left off.
fn reference(image: &str) -> (String, Option<String>) {
    let name = image.trim().split('@').next().unwrap_or_default().to_ascii_lowercase();
    let (repo, tag) = match name.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo.to_string(), Some(tag.to_string())),
        _ => (name, None),
    };
    let repo = repo.strip_prefix("docker.io/").or_else(|| repo.strip_prefix("index.docker.io/")).unwrap_or(&repo);
    let repo = repo.strip_prefix("library/").unwrap_or(repo);
    (repo.to_string(), tag)
}

/// Whether a container's image is the rule's: the same repository, and the same tag when the rule
/// names one.
pub fn matches(rule: &str, image: &str) -> bool {
    let (rule_repo, rule_tag) = reference(rule);
    let (repo, tag) = reference(image);
    !rule_repo.is_empty() && rule_repo == repo && rule_tag.is_none_or(|t| Some(t) == tag)
}

/// A rule as someone typed it, checked: the webview isn't trusted.
pub fn check(image: &str, container_port: u16, host_port: u16) -> Result<String, String> {
    let image = image.trim();
    let valid = image.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | ':' | '_' | '-' | '@'));
    if image.is_empty() || image.len() > 255 || !valid || image.starts_with(['-', '/', ':', '.']) {
        return Err("Give an image as you'd pull it, such as postgres or postgres:17-alpine.".into());
    }
    if container_port == 0 {
        return Err("Give the container's port, such as 5432.".into());
    }
    if host_port < 1024 {
        return Err("Pick a port from 1024 to 65535; lower ones need administrator rights.".into());
    }
    Ok(image.to_string())
}

/// Each stable port's turn: one listener on it at a time, and the next binds only once the last
/// has closed, so a port that listens again right after it closed never finds Quayside's own
/// listener still there.
fn turn(stable: u16) -> Arc<tokio::sync::Mutex<()>> {
    static TURNS: LazyLock<Mutex<HashMap<u16, Arc<tokio::sync::Mutex<()>>>>> = LazyLock::new(Mutex::default);
    TURNS.lock_safe().entry(stable).or_default().clone()
}

/// Listens on 127.0.0.1:`stable` until `cancel`, which the recorder does once no container wants
/// the port. Each connection goes to the port `target` holds as it arrives: a handover to the next
/// container changes `target`, and connections already open finish where they were going. A port
/// that's in use is tried again until it's free or no container wants it any more.
pub(super) fn listen(rec: &'static Recorder, stable: u16, id: u64, target: Arc<AtomicU16>, cancel: CancellationToken) {
    tauri::async_runtime::spawn(async move {
        // Dropped after `listener`, which is declared later, so the port is free when the next goes.
        let _turn = tokio::select! {
            () = cancel.cancelled() => return,
            turn = turn(stable).lock_owned() => turn,
        };
        let began = Instant::now();
        let mut wait = RETRY_FIRST;
        let listener = loop {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, stable)).await {
                Ok(listener) => break listener,
                Err(e) => {
                    if e.kind() != ErrorKind::AddrInUse || began.elapsed() >= BUSY_FOR {
                        rec.listener_state(stable, id, ForwardState::Failed(refusal(stable, &e)));
                    }
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = tokio::time::sleep(wait) => {}
                    }
                    wait = (wait * 2).min(RETRY_MOST);
                }
            }
        };
        rec.listener_state(stable, id, ForwardState::Listening);
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                accepted = listener.accept() => match accepted {
                    Ok((inbound, _)) => {
                        tauri::async_runtime::spawn(carry(inbound, target.load(Ordering::Relaxed), cancel.clone()));
                    }
                    // Out of sockets for a moment; pausing keeps it from spinning.
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                },
            }
        }
    });
}

/// Why a stable port couldn't listen, in words.
fn refusal(stable: u16, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("Another program listens on 127.0.0.1:{stable}."),
        std::io::ErrorKind::PermissionDenied => format!("This computer doesn't let Quayside listen on {stable}. On Windows, it may be a reserved port."),
        _ => format!("Quayside couldn't listen on 127.0.0.1:{stable}: {e}"),
    }
}

async fn carry(mut inbound: TcpStream, target: u16, cancel: CancellationToken) {
    let Ok(Ok(mut outbound)) = tokio::time::timeout(CONNECT, TcpStream::connect((Ipv4Addr::LOCALHOST, target))).await else { return };
    let _ = inbound.set_nodelay(true);
    let _ = outbound.set_nodelay(true);
    tokio::select! {
        () = cancel.cancelled() => {}
        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
    }
}
