//! Turning bursts of file changes into one action per service. Pure and clock-free: every call
//! takes `now`, so the timing is testable without waiting.
//!
//! - Changes wait for a quiet spell (`quiet`) before they run, so a save that touches ten files, or
//!   a `git checkout` that touches a thousand, is one sync. A steady stream still runs every
//!   `max_wait`, so nothing waits forever.
//! - Each service runs one action at a time. Changes that arrive meanwhile gather into exactly one
//!   follow-up, never a pile.
//! - A change that asks for a rebuild while one is still building supersedes it: the caller cancels
//!   the build, and it starts over with everything both asked for. Once a rebuild has started
//!   replacing containers it's left to finish, and the new change follows it.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

/// How long changes must stop before they run.
pub const QUIET: Duration = Duration::from_millis(400);
/// The longest a change waits while others keep arriving.
pub const MAX_WAIT: Duration = Duration::from_secs(2);

/// What happened at a path, as far as copying is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// A file changed, appeared or went away: copy it if it's there, delete it if it isn't.
    Path,
    /// A folder appeared (created or moved in): copy everything in it.
    Tree,
}

/// Everything one action covers for one service.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    /// Changed paths, by the index of the rule that claimed them.
    pub rules: BTreeMap<usize, BTreeMap<PathBuf, Change>>,
    /// The latest file that asked for a rebuild, when one did.
    pub rebuild: Option<PathBuf>,
}

impl Batch {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.rebuild.is_none()
    }

    fn add(&mut self, rule: usize, path: PathBuf, change: Change, rebuild: bool) {
        if rebuild {
            self.rebuild = Some(path.clone());
        }
        let paths = self.rules.entry(rule).or_default();
        let entry = paths.entry(path).or_insert(change);
        *entry = (*entry).max(change);
    }

    /// Folds `newer` in; its rebuild reason wins, since it's the latest.
    fn absorb(&mut self, newer: Batch) {
        for (rule, paths) in newer.rules {
            for (path, change) in paths {
                self.add(rule, path, change, false);
            }
        }
        if newer.rebuild.is_some() {
            self.rebuild = newer.rebuild;
        }
    }
}

#[derive(Debug)]
struct Running {
    batch: Batch,
    /// A newer change asked for a rebuild, so this one was told to stop.
    superseded: bool,
    /// The rebuild has started replacing containers, so it isn't cancelled anymore.
    committed: bool,
}

#[derive(Debug, Default)]
struct Lane {
    pending: Batch,
    first: Option<Instant>,
    last: Option<Instant>,
    running: Option<Running>,
}

impl Lane {
    fn due_at(&self, quiet: Duration, max_wait: Duration) -> Option<Instant> {
        if self.running.is_some() || self.pending.is_empty() {
            return None;
        }
        Some((self.last? + quiet).min(self.first? + max_wait))
    }
}

/// How an action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    /// It reported an error, so what it took may not have landed.
    Failed,
    Cancelled,
}

#[derive(Debug)]
pub struct Scheduler {
    lanes: BTreeMap<String, Lane>,
    quiet: Duration,
    max_wait: Duration,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new(QUIET, MAX_WAIT)
    }
}

impl Scheduler {
    pub fn new(quiet: Duration, max_wait: Duration) -> Self {
        Self { lanes: BTreeMap::new(), quiet, max_wait }
    }

    /// Records a change for a service. Returns true when it supersedes that service's rebuild in
    /// flight, which the caller should cancel; it reruns with everything once it stops.
    pub fn record(&mut self, service: &str, rule: usize, path: PathBuf, change: Change, rebuild: bool, now: Instant) -> bool {
        let lane = self.lanes.entry(service.to_string()).or_default();
        lane.pending.add(rule, path, change, rebuild);
        lane.first.get_or_insert(now);
        lane.last = Some(now);
        match &mut lane.running {
            Some(run) if rebuild && run.batch.rebuild.is_some() && !run.committed && !run.superseded => {
                run.superseded = true;
                true
            }
            _ => false,
        }
    }

    /// When the next batch is due, if any is waiting. Nothing waiting means nothing to wake for.
    pub fn deadline(&self) -> Option<Instant> {
        self.lanes.values().filter_map(|l| l.due_at(self.quiet, self.max_wait)).min()
    }

    /// Takes every batch that's due, marking its service busy until `finish`.
    pub fn take_due(&mut self, now: Instant) -> Vec<(String, Batch)> {
        let (quiet, max_wait) = (self.quiet, self.max_wait);
        let mut due = Vec::new();
        for (service, lane) in &mut self.lanes {
            if lane.due_at(quiet, max_wait).is_some_and(|at| at <= now) {
                let batch = std::mem::take(&mut lane.pending);
                lane.first = None;
                lane.last = None;
                lane.running = Some(Running { batch: batch.clone(), superseded: false, committed: false });
                due.push((service.clone(), batch));
            }
        }
        due
    }

    /// A rebuild has started replacing containers; from here it runs to the end.
    pub fn commit(&mut self, service: &str) {
        if let Some(run) = self.lanes.get_mut(service).and_then(|l| l.running.as_mut()) {
            run.committed = true;
        }
    }

    /// An action ended. A rebuild cancelled because newer changes superseded it hands its work back,
    /// so the next run covers both; one cancelled for any other reason (you cancelled it) is dropped.
    /// Returns whether the work was handed back.
    pub fn finish(&mut self, service: &str, outcome: Outcome) -> bool {
        let Some(lane) = self.lanes.get_mut(service) else { return false };
        let Some(run) = lane.running.take() else { return false };
        if outcome == Outcome::Cancelled && run.superseded {
            let newer = std::mem::replace(&mut lane.pending, run.batch);
            lane.pending.absorb(newer);
            return true;
        }
        false
    }

    pub fn busy(&self) -> bool {
        self.lanes.values().any(|l| l.running.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    #[test]
    fn a_burst_becomes_one_batch_after_a_quiet_spell() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        assert_eq!(s.deadline(), None, "nothing waiting, nothing to wake for");
        s.record("web", 0, path("a.js"), Change::Path, false, t0);
        s.record("web", 0, path("b.js"), Change::Path, false, t0 + ms(100));
        s.record("web", 0, path("a.js"), Change::Path, false, t0 + ms(250));
        assert_eq!(s.deadline(), Some(t0 + ms(650)));
        assert!(s.take_due(t0 + ms(649)).is_empty());
        let due = s.take_due(t0 + ms(650));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1.rules[&0].len(), 2);
        assert!(s.busy());
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn a_steady_stream_still_runs_every_max_wait() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        let mut t = t0;
        let mut batches = 0;
        while t < t0 + ms(4500) {
            s.record("web", 0, path(&format!("f{}", (t - t0).as_millis())), Change::Path, false, t);
            for _ in s.take_due(t) {
                batches += 1;
                s.finish("web", Outcome::Finished);
            }
            t += ms(100);
        }
        assert_eq!(batches, 2, "one at 2 s and one at 4 s, though changes never stopped");
    }

    #[test]
    fn changes_during_an_action_become_exactly_one_follow_up() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        s.record("web", 0, path("a"), Change::Path, false, t0);
        assert_eq!(s.take_due(t0 + ms(400)).len(), 1);
        for i in 0..5 {
            assert!(!s.record("web", 0, path(&format!("b{i}")), Change::Path, false, t0 + ms(500 + i * 10)));
        }
        assert!(s.take_due(t0 + ms(2000)).is_empty(), "busy services wait");
        assert_eq!(s.deadline(), None);
        s.finish("web", Outcome::Finished);
        let due = s.take_due(t0 + ms(2000));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1.rules[&0].len(), 5);
    }

    #[test]
    fn a_new_rebuild_supersedes_one_still_building() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        s.record("api", 1, path("package.json"), Change::Path, true, t0);
        s.record("api", 0, path("src/a.js"), Change::Path, false, t0);
        assert_eq!(s.take_due(t0 + ms(400)).len(), 1);
        assert!(!s.record("api", 0, path("src/b.js"), Change::Path, false, t0 + ms(500)), "a sync change waits for the rebuild");
        assert!(s.record("api", 1, path("package-lock.json"), Change::Path, true, t0 + ms(600)), "cancel the build");
        assert!(!s.record("api", 1, path("package.json"), Change::Path, true, t0 + ms(650)), "asked once only");
        s.finish("api", Outcome::Cancelled);
        let due = s.take_due(t0 + ms(1050));
        assert_eq!(due.len(), 1);
        let batch = &due[0].1;
        assert_eq!(batch.rebuild, Some(path("package.json")), "the latest reason");
        assert_eq!(batch.rules[&0].len(), 2, "the cancelled batch's changes carry over");
        assert_eq!(batch.rules[&1].len(), 2);
    }

    #[test]
    fn a_committed_rebuild_finishes_and_you_can_cancel_without_a_rerun() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        s.record("api", 1, path("package.json"), Change::Path, true, t0);
        s.take_due(t0 + ms(400));
        s.commit("api");
        assert!(!s.record("api", 1, path("package.json"), Change::Path, true, t0 + ms(500)), "replacing containers isn't interrupted");
        s.finish("api", Outcome::Finished);
        assert_eq!(s.take_due(t0 + ms(900)).len(), 1, "the change follows it");

        // Cancelled by you, not superseded: its work is dropped.
        s.finish("api", Outcome::Cancelled);
        assert!(s.take_due(t0 + ms(5000)).is_empty());
        assert!(!s.busy());
    }

    #[test]
    fn services_run_independently_and_folders_outrank_files() {
        let t0 = Instant::now();
        let mut s = Scheduler::new(ms(400), ms(2000));
        s.record("web", 0, path("public"), Change::Path, false, t0);
        s.record("web", 0, path("public"), Change::Tree, false, t0);
        s.record("web", 0, path("public"), Change::Path, false, t0);
        s.record("worker", 0, path("job.py"), Change::Path, false, t0 + ms(300));
        let due = s.take_due(t0 + ms(400));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].1.rules[&0][&path("public")], Change::Tree);
        assert_eq!(s.deadline(), Some(t0 + ms(700)));
        assert_eq!(s.take_due(t0 + ms(700))[0].0, "worker");
    }
}
