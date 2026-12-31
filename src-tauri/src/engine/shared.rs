//! One container list per engine at a time (docs/performance.md). The window's own list, the Apps,
//! dev container and Sandboxes lists, the Engines page's glance, the k3d status and background
//! readers all ask `Backend::containers`, often within the same second; asked together, they're
//! answered from one `ps`. A caller who asks while a list runs gets its answer, and a list that
//! arrived less than `REUSE` ago answers too, unless the engine changed since it started: a command
//! that changes it, an event it sent or a request to its Docker API ends the reuse.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use tokio::{sync::OnceCell, time::Instant};

use super::{
    Backend,
    error::EngineResult,
    model::{Container, EngineKind, PodOf},
};
use crate::locks::LockExt;

/// How long a list that arrived answers everyone who asks, while the engine doesn't change.
pub const REUSE: Duration = Duration::from_secs(2);

/// What one `ps` returns: the containers, and the Podman pod each one is in by container ID.
pub type Listing = (Vec<Container>, HashMap<String, PodOf>);

/// Which engine a list is of: its kind and how it's reached. Docker Engine here and Docker Engine
/// over SSH, or in two WSL distros, are different engines.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    kind: EngineKind,
    exe: PathBuf,
    prefix: Vec<String>,
}

impl Key {
    fn of(backend: &Backend) -> Key {
        Key { kind: backend.kind, exe: backend.exe.clone(), prefix: backend.prefix.clone() }
    }
}

/// One `ps`, and everyone waiting on it. The answer keeps when it arrived.
struct Run {
    /// The engine's generation when it started; a change since makes it too old to answer.
    generation: u64,
    answer: OnceCell<(Instant, EngineResult<Arc<Listing>>)>,
}

impl Run {
    /// Whether this run answers someone asking now: it's still running, or its list arrived less
    /// than `REUSE` ago, and nothing changed the engine since it started. A failed list answers
    /// only those who asked while it ran.
    fn answers(&self, generation: u64) -> bool {
        self.generation == generation
            && match self.answer.get() {
                None => true,
                Some((arrived, Ok(_))) => arrived.elapsed() < REUSE,
                Some((_, Err(_))) => false,
            }
    }
}

#[derive(Default)]
struct Engine {
    /// Counts the changes to the engine Quayside knows of.
    generation: u64,
    run: Option<Arc<Run>>,
}

static ENGINES: LazyLock<Mutex<HashMap<Key, Engine>>> = LazyLock::new(Default::default);

/// The engine's containers, from the list running now, one that arrived less than `REUSE` ago, or
/// a new one `list` makes. `fresh` always makes a new one, which those who ask after it then share.
pub(super) fn containers<'a, F>(backend: &'a Backend, fresh: bool, list: F) -> impl Future<Output = EngineResult<Listing>> + 'a
where
    F: Future<Output = EngineResult<Listing>> + 'a,
{
    // A `ps` future is large in a debug build, and held inline it sat twice in the future of every
    // caller of `Backend::containers`, enough to overflow a test thread's stack in the live tests.
    let list = Box::pin(list);
    async move {
        let run = {
            let mut engines = ENGINES.lock_safe();
            let engine = engines.entry(Key::of(backend)).or_default();
            let generation = engine.generation;
            match engine.run.as_ref().filter(|run| !fresh && run.answers(generation)) {
                Some(run) => run.clone(),
                None => {
                    let run = Arc::new(Run { generation, answer: OnceCell::new() });
                    engine.run = Some(run.clone());
                    run
                }
            }
        };
        // Whoever gets here first lists; the rest wait for it. One that's dropped part way (a caller's
        // timeout) hands the list to the next one waiting, which runs its own.
        let (_, answer) = run
            .answer
            .get_or_init(|| async {
                let listed = list.await.map(Arc::new);
                (Instant::now(), listed)
            })
            .await;
        match answer {
            Ok(listing) => Ok(Listing::clone(listing)),
            Err(e) => Err(e.clone()),
        }
    }
}

/// The engine changed: a list started before now answers no one who asks from now on.
pub fn changed(backend: &Backend) {
    if let Some(engine) = ENGINES.lock_safe().get_mut(&Key::of(backend)) {
        engine.generation += 1;
    }
}

/// Ends the reuse of engines' lists when dropped. A program Quayside starts that changes an engine
/// with docker commands of its own, which `ran` doesn't see (the Dev Container CLI, k3d), holds one
/// while it runs, so a list taken after it sees what it did, however it ended.
#[must_use]
pub struct Changing(Option<Key>);

impl Changing {
    /// For a program that changes `backend`'s engine.
    pub fn of(backend: &Backend) -> Changing {
        Changing(Some(Key::of(backend)))
    }

    /// For a program that reaches its engine a way of its own, so any engine may have changed.
    pub fn every() -> Changing {
        Changing(None)
    }
}

impl Drop for Changing {
    fn drop(&mut self) {
        for (key, engine) in ENGINES.lock_safe().iter_mut() {
            if self.0.as_ref().is_none_or(|changed| changed == key) {
                engine.generation += 1;
            }
        }
    }
}

/// A command finished: `exe` with `args`, its engine's prefix included. One that may have changed
/// an engine's containers ends the reuse of that engine's list; one that only read leaves it.
pub fn ran(exe: &Path, args: &[String]) {
    let mut engines = ENGINES.lock_safe();
    for (key, engine) in engines.iter_mut() {
        if key.exe == exe && args.starts_with(&key.prefix) && !reads_only(&args[key.prefix.len()..]) {
            engine.generation += 1;
        }
    }
}

/// Whether an engine command, after its prefix, only reads: nothing it does adds, removes, renames,
/// starts or stops a container. A command Quayside doesn't know as a read counts as a change.
pub(crate) fn reads_only(args: &[String]) -> bool {
    let word = |i: usize| args.get(i).map_or("", String::as_str);
    match word(0) {
        "ps" | "list" | "images" | "inspect" | "stats" | "version" | "info" | "logs" | "events" | "top" | "port" | "diff" | "history" | "search" | "save"
        | "export" | "cp" | "exec" | "wait" | "login" | "logout" | "generate" => true,
        "container" => matches!(word(1), "ls" | "list" | "inspect" | "top" | "port" | "diff" | "logs" | "stats" | "export" | "wait" | "exists"),
        "image" => matches!(word(1), "ls" | "list" | "inspect" | "history" | "save" | "exists"),
        "volume" | "network" | "secret" => matches!(word(1), "ls" | "list" | "inspect" | "exists"),
        "system" => matches!(word(1), "df" | "info" | "events"),
        "context" => matches!(word(1), "ls" | "list" | "inspect" | "show"),
        "pod" => matches!(word(1), "ps" | "ls" | "list" | "inspect" | "top" | "stats" | "exists" | "logs"),
        "machine" => matches!(word(1), "ls" | "list" | "inspect" | "info"),
        "buildx" | "builder" => matches!(word(1), "ls" | "du" | "inspect" | "version" | "imagetools" | "history"),
        "manifest" => word(1) == "inspect",
        "kube" => word(1) == "generate",
        "compose" => compose_reads(&args[1..]),
        _ => false,
    }
}

/// `compose`'s own options come before its command: `compose -p shop -f compose.yaml ps`.
fn compose_reads(args: &[String]) -> bool {
    const WITH_VALUE: [&str; 10] =
        ["-p", "--project-name", "-f", "--file", "--project-directory", "--env-file", "--profile", "--ansi", "--progress", "--parallel"];
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        if WITH_VALUE.contains(&arg) {
            rest.next();
        } else if !arg.starts_with('-') {
            return matches!(arg, "ps" | "ls" | "config" | "images" | "top" | "version" | "port" | "logs" | "events" | "exec" | "wait" | "stats");
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::engine::error::EngineError;

    /// A backend of its own for each test, so tests running at once don't share lists.
    fn backend(name: &str) -> Backend {
        Backend { kind: EngineKind::Docker, exe: PathBuf::from(format!("shared-test-{name}")), prefix: vec!["--context".into(), name.into()] }
    }

    fn container(name: &str) -> Container {
        Container {
            id: format!("{name}-id"),
            name: name.into(),
            image: "alpine".into(),
            command: None,
            state: crate::engine::model::ContainerState::Running,
            health: None,
            status: "Up".into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        }
    }

    /// Lists `name`, counting each list it makes, after `delay`.
    async fn list(count: &AtomicUsize, name: &str, delay: Duration) -> EngineResult<Listing> {
        count.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(delay).await;
        Ok((vec![container(name)], HashMap::new()))
    }

    fn s(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn callers_who_ask_while_a_list_runs_get_its_answer() {
        let (b, count) = (backend("at-once"), AtomicUsize::new(0));
        let ask = || containers(&b, false, list(&count, "web", Duration::from_millis(400)));
        let (first, second, third) = tokio::join!(ask(), ask(), ask());
        assert_eq!(count.load(Ordering::SeqCst), 1, "one ps for three callers");
        for answer in [first, second, third] {
            assert_eq!(answer.unwrap().0[0].name, "web");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_answers_for_two_seconds_after_it_arrives() {
        let (b, count) = (backend("reuse"), AtomicUsize::new(0));
        containers(&b, false, list(&count, "web", Duration::from_millis(300))).await.unwrap();
        tokio::time::advance(REUSE - Duration::from_millis(100)).await;
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1, "reused within two seconds of arriving");
        tokio::time::advance(Duration::from_millis(200)).await;
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2, "listed again after that");
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_ends_the_reuse_even_of_a_list_still_running() {
        let (b, count) = (backend("changed"), AtomicUsize::new(0));
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        changed(&b);
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2, "a change since the list started ends its reuse");

        // A list that started before the change can't answer someone who asks after it.
        tokio::time::advance(REUSE).await;
        let slow = containers(&b, false, list(&count, "before", Duration::from_millis(500)));
        let after = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            changed(&b);
            containers(&b, false, list(&count, "after", Duration::ZERO)).await
        };
        let (slow, after) = tokio::join!(slow, after);
        assert_eq!(slow.unwrap().0[0].name, "before");
        assert_eq!(after.unwrap().0[0].name, "after");
        assert_eq!(count.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn a_caller_that_must_have_a_fresh_list_gets_one_and_shares_it() {
        let (b, count) = (backend("fresh"), AtomicUsize::new(0));
        containers(&b, false, list(&count, "old", Duration::ZERO)).await.unwrap();
        let fresh = containers(&b, true, list(&count, "new", Duration::ZERO)).await.unwrap();
        assert_eq!((count.load(Ordering::SeqCst), fresh.0[0].name.as_str()), (2, "new"));
        let next = containers(&b, false, list(&count, "unused", Duration::ZERO)).await.unwrap();
        assert_eq!((count.load(Ordering::SeqCst), next.0[0].name.as_str()), (2, "new"), "the fresh list answers those who ask after it");
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_list_answers_only_those_who_waited_for_it() {
        let (b, count) = (backend("failed"), AtomicUsize::new(0));
        let fail = || async {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(200)).await;
            Err::<Listing, _>(EngineError::Timeout(30))
        };
        let (first, second) = tokio::join!(containers(&b, false, fail()), containers(&b, false, fail()));
        assert!(matches!((first, second), (Err(EngineError::Timeout(30)), Err(EngineError::Timeout(30)))));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2, "the next caller lists again");
    }

    #[tokio::test(start_paused = true)]
    async fn engines_and_ways_of_reaching_one_list_apart() {
        let count = AtomicUsize::new(0);
        let (here, there) = (backend("here"), backend("there"));
        containers(&here, false, list(&count, "a", Duration::ZERO)).await.unwrap();
        let other = containers(&there, false, list(&count, "b", Duration::ZERO)).await.unwrap();
        assert_eq!((count.load(Ordering::SeqCst), other.0[0].name.as_str()), (2, "b"));
    }

    /// Through `Backend::containers` and real processes, counted in the call log. The engine is a
    /// program that ignores what it's asked and prints nothing: an engine with no containers.
    #[tokio::test]
    async fn backend_lists_start_one_process_until_a_command_changes_the_engine() {
        let tag = format!("shared-e2e-{}", std::process::id());
        let (exe, words) =
            if cfg!(windows) { (PathBuf::from(r"C:\Windows\System32\cmd.exe"), ["/c", "rem"]) } else { (PathBuf::from("/bin/sh"), ["-c", "true"]) };
        let b = Backend { kind: EngineKind::Docker, exe, prefix: vec![words[0].into(), words[1].into(), tag.clone()] };
        let started = || crate::telemetry::since(0).into_iter().filter(|c| c.detail.contains(&tag)).count();
        let (first, second) = tokio::join!(b.containers(), b.containers());
        assert!(first.unwrap().is_empty() && second.unwrap().is_empty());
        b.containers().await.unwrap();
        assert_eq!(started(), 1, "one ps for two callers at once and one just after");
        b.container_action("web", crate::engine::ContainerAction::Stop).await.unwrap();
        b.containers().await.unwrap();
        assert_eq!(started(), 3, "the stop, then a list of its own");
    }

    #[tokio::test(start_paused = true)]
    async fn a_command_that_changes_the_engine_ends_the_reuse_and_a_read_does_not() {
        let (b, count) = (backend("commands"), AtomicUsize::new(0));
        let argv = |args: &[&str]| b.prefix.iter().cloned().chain(s(args)).collect::<Vec<_>>();
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        let reads = [&["ps", "--all"][..], &["inspect", "web"], &["stats", "--no-stream"], &["compose", "-p", "shop", "-f", "c.yaml", "ps"], &["volume", "ls"]];
        for read in reads {
            ran(&b.exe, &argv(read));
        }
        ran(&b.exe, &s(&["stop", "web"]));
        ran(Path::new("other-program"), &argv(&["stop", "web"]));
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1, "reads, another engine's prefix and another program leave the list");
        ran(&b.exe, &argv(&["stop", "web"]));
        containers(&b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2, "a stop ends it");
    }

    #[tokio::test(start_paused = true)]
    async fn a_program_that_changes_an_engine_with_commands_of_its_own_ends_its_reuse_when_it_finishes() {
        let (docker, podman, count) = (backend("outside-docker"), backend("outside-podman"), AtomicUsize::new(0));
        for b in [&docker, &podman] {
            containers(b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        }
        {
            let _running = Changing::of(&docker);
            for b in [&docker, &podman] {
                containers(b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
            }
            assert_eq!(count.load(Ordering::SeqCst), 2, "while it runs, the lists are shared as before");
        }
        for b in [&docker, &podman] {
            containers(b, false, list(&count, "web", Duration::ZERO)).await.unwrap();
        }
        assert_eq!(count.load(Ordering::SeqCst), 3, "once it's done, its engine lists again and the other's list still answers");
    }

    #[test]
    fn reads_are_told_from_changes() {
        for read in [
            &["ps", "--all", "--no-trunc", "--format", "{{json .}}"][..],
            &["list", "--all", "--format", "json"],
            &["container", "inspect", "web"],
            &["system", "df"],
            &["pod", "ps", "--format", "json"],
            &["machine", "list"],
            &["logs", "--follow", "web"],
            &["events", "--format", "{{json .}}"],
            &["compose", "-f", "compose.yaml", "-p", "shop", "config"],
            &["buildx", "ls"],
            &["exec", "web", "cat", "/etc/hosts"],
        ] {
            assert!(reads_only(&s(read)), "{read:?} only reads");
        }
        for change in [
            &["run", "--detach", "nginx"][..],
            &["start", "web"],
            &["rm", "--force", "web"],
            &["container", "prune", "--force"],
            &["compose", "-p", "shop", "-f", "compose.yaml", "up", "-d"],
            &["compose", "-p", "ps", "down"],
            &["system", "prune"],
            &["system", "session", "terminate"],
            &["pod", "rm", "shop"],
            &["kube", "play", "pod.yaml"],
            &["machine", "stop"],
            &["--log-level", "debug", "ps"],
            &[],
        ] {
            assert!(!reads_only(&s(change)), "{change:?} may change the engine");
        }
    }
}
