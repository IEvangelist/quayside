//! The idle clock for the engine in use: when it was last in use, from signals that arrive on their
//! own (engine events, Docker API requests, actions in Quayside, agents and the command line).
//! Nothing here asks the engine anything. It's plain data with the time passed in, so tests run it
//! on a clock of their own.

use std::{collections::BTreeSet, time::Duration};

use tokio::time::Instant;

/// What a container event does to the set of running containers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Started,
    Stopped,
}

/// How an engine event changes what runs. Docker, WSL Containers and Apple's containers say `die`
/// and `destroy`; Podman says `died` and `remove`. A paused container still holds its memory, so
/// pausing changes nothing.
pub fn change(object_type: &str, action: &str) -> Option<Change> {
    if object_type != "container" {
        return None;
    }
    match action.split([':', ' ']).next().unwrap_or_default() {
        "start" | "restart" | "unpause" => Some(Change::Started),
        "die" | "died" | "stop" | "destroy" | "remove" | "oom" => Some(Change::Stopped),
        _ => None,
    }
}

/// What keeps the engine in use right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InUse {
    Running(usize),
    /// USB devices attached to WSL (`usb`): resting stops WSL, which detaches them.
    Devices(u32),
    Requests(u32),
}

impl InUse {
    pub fn describe(&self) -> String {
        match self {
            InUse::Running(1) => "1 container is running".into(),
            InUse::Running(n) => format!("{n} containers are running"),
            InUse::Devices(1) => "A USB device is attached to WSL, and resting would detach it".into(),
            InUse::Devices(n) => format!("{n} USB devices are attached to WSL, and resting would detach them"),
            InUse::Requests(1) => "A Docker client has a request open".into(),
            InUse::Requests(n) => format!("Docker clients have {n} requests open"),
        }
    }
}

#[derive(Debug)]
pub struct Idle {
    after: Duration,
    running: BTreeSet<String>,
    requests: u32,
    /// USB devices attached to WSL, each held by the `usb` module.
    devices: u32,
    /// When the engine was last in use: the last activity, the last request ending or the last
    /// container stopping.
    since: Instant,
}

impl Idle {
    pub fn new(after: Duration, now: Instant) -> Self {
        Self { after, running: BTreeSet::new(), requests: 0, devices: 0, since: now }
    }

    pub fn after(&self) -> Duration {
        self.after
    }

    pub fn set_after(&mut self, after: Duration) {
        self.after = after;
    }

    /// Replaces what runs with a fresh list, as read once when tracking starts and before resting.
    pub fn seed(&mut self, running: impl IntoIterator<Item = String>, now: Instant) {
        let was = self.running.len();
        self.running = running.into_iter().map(|id| short(&id)).collect();
        if was > 0 && self.running.is_empty() {
            self.since = now;
        }
    }

    /// Something used the engine: a request, an action, an agent's call.
    pub fn touch(&mut self, now: Instant) {
        if now > self.since {
            self.since = now;
        }
    }

    pub fn event(&mut self, id: &str, change: Change, now: Instant) {
        match change {
            Change::Started => {
                self.running.insert(short(id));
            }
            Change::Stopped => {
                if self.running.remove(&short(id)) && self.running.is_empty() {
                    self.since = now;
                }
            }
        }
    }

    /// A Docker client's request began; it keeps the engine in use until it ends.
    pub fn begin(&mut self, now: Instant) {
        self.requests += 1;
        self.touch(now);
    }

    pub fn end(&mut self, now: Instant) {
        self.requests = self.requests.saturating_sub(1);
        self.touch(now);
    }

    /// A USB device was attached to WSL; it keeps the engine in use until it's detached.
    pub fn attach(&mut self, now: Instant) {
        self.devices += 1;
        self.touch(now);
    }

    pub fn detach(&mut self, now: Instant) {
        self.devices = self.devices.saturating_sub(1);
        self.touch(now);
    }

    pub fn devices(&self) -> u32 {
        self.devices
    }

    pub fn running(&self) -> usize {
        self.running.len()
    }

    pub fn in_use(&self) -> Option<InUse> {
        if !self.running.is_empty() {
            return Some(InUse::Running(self.running.len()));
        }
        if self.devices > 0 {
            return Some(InUse::Devices(self.devices));
        }
        (self.requests > 0).then_some(InUse::Requests(self.requests))
    }

    /// When the engine rests if nothing happens before then; none while it's in use.
    pub fn deadline(&self) -> Option<Instant> {
        self.in_use().is_none().then(|| self.since + self.after)
    }

    pub fn due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|at| now >= at)
    }
}

/// Ids from events are 64 characters on Docker and Podman and 12 in some lists; the first 12 tell
/// containers apart.
fn short(id: &str) -> String {
    id.chars().take(12).collect()
}
