//! Keep Containers' hold on Ryuk. Ryuk, Testcontainers' reaper, removes a session's containers about
//! 10 seconds after the last connection to it closes, and on most engines it talks to the engine
//! directly rather than through Quayside, so holding requests alone can't stop it. While a session
//! is kept, Quayside connects to its Ryuk as one more client, on 127.0.0.1 at the port the session's
//! inspect showed, and sends the session's own filter: Ryuk then waits for Quayside's connection
//! too, even after the test process exits. Release closes the connection and Ryuk cleans up as it
//! would have.

use std::{net::Ipv4Addr, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};
use tokio_util::sync::CancellationToken;

use super::recorder::Recorder;

const CONNECT: Duration = Duration::from_secs(3);
const ACK: Duration = Duration::from_secs(5);

/// Ryuk's filter lines for a session: one per label Testcontainers' libraries write its ID under.
/// Ryuk answers each with `ACK`.
pub fn filters(sid: &str) -> String {
    super::hook::SESSION_LABELS.iter().map(|key| format!("label={key}={sid}\n")).collect()
}

/// Holds the session's Ryuk until `cancel`.
pub(super) fn link(rec: &'static Recorder, sid: String, port: u16, cancel: CancellationToken) {
    tauri::async_runtime::spawn(async move {
        let result = hold(rec, &sid, port, &cancel).await;
        rec.link_held(&sid, false);
        if let Err(reason) = result {
            crate::telemetry::warn("Test sessions · Ryuk", format!("127.0.0.1:{port}"), &reason);
        }
    });
}

async fn hold(rec: &Recorder, sid: &str, port: u16, cancel: &CancellationToken) -> Result<(), String> {
    let connect = tokio::time::timeout(CONNECT, TcpStream::connect((Ipv4Addr::LOCALHOST, port)));
    let stream = tokio::select! {
        () = cancel.cancelled() => return Ok(()),
        connected = connect => connected.map_err(|_| "Ryuk didn't answer in time.".to_string())?.map_err(|e| format!("Quayside couldn't reach Ryuk: {e}"))?,
    };
    let mut stream = BufReader::new(stream);
    stream.get_mut().write_all(filters(sid).as_bytes()).await.map_err(|e| format!("Quayside couldn't talk to Ryuk: {e}"))?;
    let acks = async {
        let mut line = String::new();
        for _ in super::hook::SESSION_LABELS {
            line.clear();
            stream.read_line(&mut line).await.ok().filter(|n| *n > 0)?;
            line.trim().eq_ignore_ascii_case("ACK").then_some(())?;
        }
        Some(())
    };
    match tokio::time::timeout(ACK, acks).await {
        Ok(Some(())) => {}
        _ => return Err("What answered on Ryuk's port didn't acknowledge the session.".into()),
    }
    rec.link_held(sid, true);
    crate::telemetry::event(crate::telemetry::Level::Info, "tests.ryuk_held", "Keep Containers holds a test session's Ryuk", &[]);
    let mut rest = [0u8; 64];
    loop {
        tokio::select! {
            () = cancel.cancelled() => return Ok(()),
            read = stream.read(&mut rest) => match read {
                // Ryuk left: removed, or the engine stopped.
                Ok(0) | Err(_) => return Ok(()),
                Ok(_) => {}
            },
        }
    }
}
