//! What a follow sends the window (E7 in docs/retrospectives/0.12.md). Lines go out in batches of
//! `BATCH` as they're read, as they always have, but a Logs tab's view takes at most `TICK_LINES`
//! of them in each `TICK` from its follows between them. A container logging in a tight loop used
//! to send hundreds of batches a second, more than the window can draw, and pinned it.
//!
//! Past the allowance a follow holds what it reads, the newest `TICK_LINES` lines, dropping older
//! ones as newer ones come. When the allowance comes back it sends what it held, after a marker
//! saying how many lines it dropped, which the window shows as a row: "Skipped 12,345 lines to
//! keep up". Neither the view nor the window ever sees a dropped line, so a query and the lines
//! shown always agree.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use tauri::ipc::Channel;

use super::views::Feed;
use crate::engine::logs::LogLine;

/// A follow sends what it has read once there's this much, and on every tick.
pub const BATCH: usize = 500;
/// The most lines a view takes from its follows in a tick, between them.
pub const TICK_LINES: usize = 5_000;
/// How long a tick's allowance lasts.
pub const TICK: Duration = Duration::from_millis(100);

/// What a view's follows may still send in the current tick: `TICK_LINES`, every `TICK`.
#[derive(Debug, Clone)]
pub struct Allowance {
    from: Instant,
    used: usize,
}

impl Allowance {
    pub fn new(now: Instant) -> Self {
        Self { from: now, used: 0 }
    }

    /// Takes up to `want` lines from this tick's allowance, starting a new tick once one has
    /// passed, and says how many it took.
    pub fn take(&mut self, want: usize, now: Instant) -> usize {
        if now.saturating_duration_since(self.from) >= TICK {
            self.from = now;
            self.used = 0;
        }
        let n = want.min(TICK_LINES - self.used);
        self.used += n;
        n
    }
}

/// Lines a follow has read and not sent yet, and how many it dropped to keep the newest.
#[derive(Debug, Default)]
pub struct Backlog {
    held: VecDeque<LogLine>,
    skipped: u64,
    /// When the newest line dropped was written, for the marker, so it sorts where the gap is.
    skipped_at: Option<String>,
}

impl Backlog {
    /// Lines read since the last send. Those the allowance lets through go now, unless earlier
    /// lines are still waiting; the rest wait for the tick.
    pub fn read(&mut self, batch: &mut Vec<LogLine>, allow: &mut dyn FnMut(usize) -> usize, send: &mut dyn FnMut(Vec<LogLine>)) {
        if batch.is_empty() {
            return;
        }
        if self.held.is_empty() && self.skipped == 0 {
            let n = allow(batch.len());
            if n == batch.len() {
                send(std::mem::take(batch));
                return;
            }
            let rest = batch.split_off(n);
            if n > 0 {
                send(std::mem::take(batch));
            }
            self.hold(rest);
        } else {
            let lines = std::mem::take(batch);
            self.hold(lines);
        }
    }

    /// On each tick: sends what's waiting, oldest first, as far as the allowance goes, after the
    /// marker for any lines dropped before them.
    pub fn tick(&mut self, allow: &mut dyn FnMut(usize) -> usize, send: &mut dyn FnMut(Vec<LogLine>)) {
        if self.held.is_empty() {
            return;
        }
        let n = allow(self.held.len());
        if n > 0 {
            self.flush(n, send);
        }
    }

    /// When the stream ends, everything waiting goes, allowance or not: there's no more to come.
    pub fn finish(&mut self, send: &mut dyn FnMut(Vec<LogLine>)) {
        if !self.held.is_empty() || self.skipped > 0 {
            self.flush(self.held.len(), send);
        }
    }

    /// Lines waiting to go.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.held.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    fn hold(&mut self, lines: Vec<LogLine>) {
        for line in lines {
            if self.held.len() == TICK_LINES
                && let Some(gone) = self.held.pop_front()
            {
                self.skipped += 1;
                if gone.timestamp.is_some() {
                    self.skipped_at = gone.timestamp;
                }
            }
            self.held.push_back(line);
        }
    }

    fn flush(&mut self, n: usize, send: &mut dyn FnMut(Vec<LogLine>)) {
        let mut out = Vec::with_capacity(n + 1);
        if self.skipped > 0 {
            out.push(LogLine { stream: "stdout", timestamp: self.skipped_at.take(), skipped: Some(self.skipped), ..LogLine::default() });
            self.skipped = 0;
            // A stack frame whose entry was dropped starts an entry of its own, in the view and the window alike.
            let mut started = [false, false];
            for line in &mut self.held {
                let stream = usize::from(line.stream == "stderr");
                if !started[stream] {
                    line.cont = false;
                    started[stream] = true;
                }
                if started == [true, true] {
                    break;
                }
            }
        }
        out.extend(self.held.drain(..n));
        send(out);
    }
}

/// A follow's way to the window: its lines go through the view it feeds, which numbers them and
/// marks whether each matches the view's query, then over the channel, within the view's
/// allowance (or a follow's own, when it feeds no view).
pub struct Outbox<'a> {
    feed: Option<&'a Feed>,
    channel: &'a Channel<Vec<LogLine>>,
    own: Allowance,
    backlog: Backlog,
}

impl<'a> Outbox<'a> {
    pub fn new(feed: Option<&'a Feed>, channel: &'a Channel<Vec<LogLine>>) -> Self {
        Self { feed, channel, own: Allowance::new(Instant::now()), backlog: Backlog::default() }
    }

    /// Lines read since the last send: call once there are `BATCH` of them, and on every tick.
    pub fn read(&mut self, batch: &mut Vec<LogLine>, now: Instant) {
        let Self { feed, channel, own, backlog } = self;
        backlog.read(batch, &mut |want| allow(*feed, own, want, now), &mut |lines| send(*feed, channel, lines));
    }

    /// The stream's tick, after `read`.
    pub fn tick(&mut self, now: Instant) {
        let Self { feed, channel, own, backlog } = self;
        backlog.tick(&mut |want| allow(*feed, own, want, now), &mut |lines| send(*feed, channel, lines));
    }

    /// The stream ended.
    pub fn finish(&mut self) {
        let Self { feed, channel, backlog, .. } = self;
        backlog.finish(&mut |lines| send(*feed, channel, lines));
    }
}

fn allow(feed: Option<&Feed>, own: &mut Allowance, want: usize, now: Instant) -> usize {
    match feed {
        Some(feed) => feed.allow(want, now),
        None => own.take(want, now),
    }
}

fn send(feed: Option<&Feed>, channel: &Channel<Vec<LogLine>>, mut lines: Vec<LogLine>) {
    if let Some(feed) = feed {
        feed.push(&mut lines);
    }
    let _ = channel.send(lines);
}
