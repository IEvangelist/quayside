//! How far away a remote engine is. While it's the engine in use, one SSH session runs `cat` on the
//! host, and every 30 seconds Quayside sends it a line and times the echo: the network's round trip
//! and SSH's, nothing the engine does, for a few bytes. Each reading goes to the window as
//! `remote://latency`, so nothing polls for it. The connection test uses the same echo for its
//! round-trip step.

use std::{
    collections::HashMap,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
};
use tokio_util::sync::CancellationToken;

use super::ssh::{self, Mode, Target};
use crate::{engine::cli, locks::LockExt};

pub const EVENT: &str = "remote://latency";
/// How often a reading is taken.
const EVERY: Duration = Duration::from_secs(30);
/// An echo that takes longer than this is no answer.
const WAIT: Duration = Duration::from_secs(10);
/// Round trips at or above this read as slow: each refresh takes a few of them.
pub const SLOW_MS: u32 = 150;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// Nothing measured yet.
    Measuring,
    Near,
    Slow,
    /// The host didn't answer.
    Lost,
}

/// The latest reading for a remote engine.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Latency {
    pub id: String,
    pub ms: Option<u32>,
    pub reach: Reach,
    pub at_ms: u64,
    pub reason: Option<String>,
}

pub fn reach_of(ms: u32) -> Reach {
    if ms >= SLOW_MS { Reach::Slow } else { Reach::Near }
}

/// The middle of the readings, in whole milliseconds.
pub fn median(samples: &[Duration]) -> Option<u32> {
    let mut ms: Vec<u128> = samples.iter().map(Duration::as_millis).collect();
    ms.sort_unstable();
    let n = ms.len();
    if n == 0 {
        return None;
    }
    let mid = if n % 2 == 1 { ms[n / 2] } else { (ms[n / 2 - 1] + ms[n / 2]) / 2 };
    Some(mid.min(u32::MAX as u128) as u32)
}

/// A `cat` running on the host over SSH, for echoes.
pub struct Echo {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    sent: u64,
}

impl Echo {
    /// Starts the session and times its first echo, which includes signing in.
    pub async fn open(target: &Target) -> Result<(Echo, Duration), String> {
        let args = target.command(Mode::Normal, &["cat".to_string()], false);
        let mut cmd = cli::command(&target.ssh, &args);
        cmd.stdin(Stdio::piped());
        let started = Instant::now();
        let mut child = cmd.spawn().map_err(|e| format!("Quayside couldn't start ssh: {e}"))?;
        cli::contain(&child);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err("ssh started without its pipes.".into());
        };
        let mut echo = Echo { child, stdin, stdout: BufReader::new(stdout), sent: 0 };
        match echo.ping().await {
            Ok(_) => Ok((echo, started.elapsed())),
            Err(e) => Err(echo.why(e).await),
        }
    }

    /// One echo's round trip.
    pub async fn ping(&mut self) -> Result<Duration, String> {
        self.sent += 1;
        let line = format!("quayside-{}\n", self.sent);
        let started = Instant::now();
        self.stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
        self.stdin.flush().await.map_err(|e| e.to_string())?;
        let mut back = String::new();
        match tokio::time::timeout(WAIT, self.stdout.read_line(&mut back)).await {
            Err(_) => Err(format!("The host didn't answer within {} seconds.", WAIT.as_secs())),
            Ok(Err(e)) => Err(e.to_string()),
            Ok(Ok(0)) => Err("The SSH session ended.".into()),
            Ok(Ok(_)) if back.trim_end() == line.trim_end() => Ok(started.elapsed()),
            Ok(Ok(_)) => Err(format!("The host echoed something else: {}", back.trim())),
        }
    }

    /// Why the session failed: what ssh printed, explained when it says.
    async fn why(mut self, fallback: String) -> String {
        let _ = self.child.start_kill();
        let mut stderr = String::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), pipe.read_to_string(&mut stderr)).await;
        }
        match ssh::explain(&stderr) {
            Some(failure) => failure.message("The host"),
            None => cli::meaningful_lines(&stderr).last().map(|l| l.to_string()).unwrap_or(fallback),
        }
    }

    /// `count` echoes after the first.
    pub async fn sample(&mut self, count: usize) -> Result<Vec<Duration>, String> {
        let mut samples = Vec::with_capacity(count);
        for _ in 0..count {
            samples.push(self.ping().await?);
        }
        Ok(samples)
    }
}

static LAST: Mutex<Option<HashMap<String, Latency>>> = Mutex::new(None);
static RUNNING: Mutex<Option<HashMap<String, CancellationToken>>> = Mutex::new(None);

/// The latest reading for engine `id`.
pub fn last(id: &str) -> Option<Latency> {
    LAST.lock_safe().as_ref().and_then(|m| m.get(id).cloned())
}

fn now_ms() -> u64 {
    crate::engine::build::now_ms()
}

fn record(app: &AppHandle, reading: Latency) {
    LAST.lock_safe().get_or_insert_with(HashMap::new).insert(reading.id.clone(), reading.clone());
    let _ = app.emit(EVENT, reading);
}

/// Takes readings for engine `id` until it stops being the engine in use.
pub fn start(app: AppHandle, id: String, target: Target) {
    let cancel = CancellationToken::new();
    if let Some(previous) = RUNNING.lock_safe().get_or_insert_with(HashMap::new).insert(id.clone(), cancel.clone()) {
        previous.cancel();
    }
    record(&app, Latency { id: id.clone(), ms: None, reach: Reach::Measuring, at_ms: now_ms(), reason: None });
    tauri::async_runtime::spawn(async move {
        let mut backoff = 5;
        loop {
            let opened = tokio::select! {
                _ = cancel.cancelled() => return,
                opened = Echo::open(&target) => opened,
            };
            match opened {
                Ok((mut echo, _)) => {
                    backoff = 5;
                    loop {
                        let reading = tokio::select! {
                            _ = cancel.cancelled() => return,
                            reading = echo.ping() => reading,
                        };
                        match reading {
                            Ok(rtt) => {
                                let ms = rtt.as_millis().min(u32::MAX as u128) as u32;
                                record(&app, Latency { id: id.clone(), ms: Some(ms), reach: reach_of(ms), at_ms: now_ms(), reason: None });
                            }
                            Err(reason) => {
                                record(&app, Latency { id: id.clone(), ms: None, reach: Reach::Lost, at_ms: now_ms(), reason: Some(reason) });
                                break;
                            }
                        }
                        tokio::select! {
                            _ = cancel.cancelled() => return,
                            _ = tokio::time::sleep(EVERY) => {}
                        }
                    }
                }
                Err(reason) => record(&app, Latency { id: id.clone(), ms: None, reach: Reach::Lost, at_ms: now_ms(), reason: Some(reason) }),
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_secs(backoff)) => {}
            }
            backoff = (backoff * 2).min(60);
        }
    });
}

/// Stops taking readings for engine `id`.
pub fn stop(id: &str) {
    if let Some(cancel) = RUNNING.lock_safe().as_mut().and_then(|m| m.remove(id)) {
        cancel.cancel();
    }
}

pub fn stop_all() {
    let all: Vec<CancellationToken> = RUNNING.lock_safe().as_mut().map(|m| m.drain().map(|(_, c)| c).collect()).unwrap_or_default();
    for cancel in all {
        cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_sort_into_near_and_slow() {
        assert_eq!(reach_of(12), Reach::Near);
        assert_eq!(reach_of(SLOW_MS - 1), Reach::Near);
        assert_eq!(reach_of(SLOW_MS), Reach::Slow);
        let ms = |v: &[u64]| v.iter().map(|m| Duration::from_millis(*m)).collect::<Vec<_>>();
        assert_eq!(median(&ms(&[40, 12, 30])), Some(30));
        assert_eq!(median(&ms(&[10, 20, 30, 41])), Some(25));
        assert_eq!(median(&[]), None);
    }
}
