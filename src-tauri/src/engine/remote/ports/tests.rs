//! The forwards' life without ssh: a scripted runner stands in for it, so these check what the
//! registry and the supervisor do with each way a run can end. The live tests (`remote::live`) run
//! the real thing.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::*;
use crate::engine::model::{EngineKind, PortBinding};

/// What one run of the stand-in does.
#[derive(Clone, Debug)]
enum Act {
    /// Listens until it's cancelled.
    Listen,
    Drop,
    Fail(&'static str),
    Taken,
    /// The session's command ends on the host at once.
    SessionEnds,
}

#[derive(Default)]
struct Script {
    acts: VecDeque<Act>,
    /// The local port each run was given.
    ports: Vec<u16>,
    /// Whether each run carried a session.
    sessions: Vec<bool>,
    cancelled: usize,
}

fn runner(script: Arc<Mutex<Script>>) -> Runner {
    Arc::new(move |run: Run| {
        let script = script.clone();
        Box::pin(async move {
            let act = {
                let mut s = script.lock().unwrap();
                s.ports.push(run.local);
                s.sessions.push(run.with_session);
                s.acts.pop_front().unwrap_or(Act::Listen)
            };
            match act {
                Act::Listen => {
                    run.report.listening(run.ipv6, Duration::from_millis(5));
                    run.report.knocked();
                    run.cancel.cancelled().await;
                    script.lock().unwrap().cancelled += 1;
                    Ended::Cancelled
                }
                Act::Drop => Ended::Dropped { listened: Some(Duration::from_millis(10)), why: None },
                Act::Fail(code) => Ended::Failed(Problem::new(code, "build-box didn't accept the key.", Some("Add your key.".into()))),
                Act::Taken => Ended::PortTaken(Moved::Taken),
                Act::SessionEnds => Ended::SessionEnded,
            }
        })
    })
}

fn registry(acts: &[Act]) -> (&'static Forwards, Arc<Mutex<Script>>) {
    let script = Arc::new(Mutex::new(Script { acts: acts.iter().cloned().collect(), ..Script::default() }));
    let forwards: &'static Forwards = Box::leak(Box::new(Forwards::new(runner(script.clone()), || {})));
    (forwards, script)
}

fn session(id: &str) -> Session {
    Session {
        engine: RemoteRef { id: id.into(), name: "build-box".into(), host: "build-box.lan".into() },
        target: Target { ssh: PathBuf::from("ssh"), host: "build-box".into(), user: None, port: None, key: None, known_hosts: Vec::new(), control: None },
    }
}

/// A port nothing here listens on, for the host's port, so the forward keeps its number.
fn free_port() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port()
}

fn spec(container: &str, port: u16, host_port: u16, app: Option<&str>) -> Spec {
    Spec {
        container_id: format!("{container}0000000000000000"),
        container: container.into(),
        app: app.map(str::to_string),
        service: app.map(|_| "web".to_string()),
        container_port: port,
        host_ip: Some("0.0.0.0".into()),
        host_port,
        remote: format!("127.0.0.1:{host_port}"),
    }
}

async fn settled(rx: &mut watch::Receiver<bool>) {
    tokio::time::timeout(Duration::from_secs(20), rx.wait_for(|done| *done)).await.expect("settles").unwrap();
}

async fn until(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !check() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_forward_listens_on_the_hosts_port_and_stops_when_turned_off() {
    let (forwards, script) = registry(&[Act::Listen]);
    let s = session("e0000001");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let (id, mut rx) = forwards.start(&s, spec("aaaaaaaaaaaa", 80, port, None), false, Ok(())).unwrap();
    settled(&mut rx).await;
    let f = forwards.get(&id).unwrap();
    assert_eq!((f.state.clone(), f.local_port, f.moved), (ForwardState::Listening, port, None), "the host's port, free here");
    assert_eq!((f.host.as_str(), f.host_port, f.container_port), ("build-box.lan", port, 80));
    assert!(f.ready_ms.is_some());
    assert_eq!(forwards.start(&s, spec("aaaaaaaaaaaa", 80, port, None), false, Ok(())).unwrap().0, id, "forwarding it again keeps the one there is");
    assert_eq!(script.lock().unwrap().ports.len(), 1);
    let stopped = forwards.stop(&id).unwrap();
    assert_eq!(stopped.id, id);
    until("the run sees it's cancelled", || script.lock().unwrap().cancelled == 1).await;
    assert!(forwards.overview().forwards.is_empty());
    until("with no forwards, nothing follows the engine", || forwards.registry.lock_safe().follow.is_none()).await;
}

#[tokio::test]
async fn a_dropped_connection_comes_back_after_a_pause() {
    let (forwards, script) = registry(&[Act::Drop, Act::Listen]);
    let s = session("e0000002");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let (id, mut rx) = forwards.start(&s, spec("bbbbbbbbbbbb", 3000, port, None), false, Ok(())).unwrap();
    until("it waits to reconnect", || matches!(forwards.get(&id).map(|f| f.state), Some(ForwardState::Reconnecting { attempt: 1, retry_ms: 1000 }))).await;
    assert_eq!(forwards.get(&id).unwrap().restarts, 1);
    settled(&mut rx).await;
    until("it listens again", || forwards.get(&id).is_some_and(|f| f.state == ForwardState::Listening)).await;
    let ports = script.lock().unwrap().ports.clone();
    assert_eq!(ports, [port, port], "the same port here both times");
    forwards.stop(&id);
}

#[tokio::test]
async fn a_failure_that_needs_a_fix_stays_failed_until_tried_again() {
    let (forwards, script) = registry(&[Act::Fail("denied"), Act::Listen]);
    let s = session("e0000003");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let (id, mut rx) = forwards.start(&s, spec("cccccccccccc", 80, port, None), false, Ok(())).unwrap();
    settled(&mut rx).await;
    let f = forwards.get(&id).unwrap();
    assert_eq!(f.state, ForwardState::Failed);
    assert_eq!(f.problem.as_ref().map(|p| (p.code.as_str(), p.fix.as_deref())), Some(("denied", Some("Add your key."))));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(script.lock().unwrap().ports.len(), 1, "nothing starts it again by itself");
    let (again, mut rx) = forwards.start(&s, spec("cccccccccccc", 80, port, None), false, Ok(())).unwrap();
    assert_eq!(again, id);
    settled(&mut rx).await;
    assert_eq!(forwards.get(&id).unwrap().state, ForwardState::Listening, "Try Again starts it afresh");
    forwards.stop(&id);
}

#[tokio::test]
async fn a_port_taken_as_ssh_opens_it_moves_to_the_next() {
    let (forwards, script) = registry(&[Act::Taken, Act::Listen]);
    let s = session("e0000004");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let (id, mut rx) = forwards.start(&s, spec("dddddddddddd", 8080, port, None), false, Ok(())).unwrap();
    settled(&mut rx).await;
    let f = forwards.get(&id).unwrap();
    assert!(f.local_port > port, "{} after {port}", f.local_port);
    assert_eq!(f.moved, Some(Moved::Taken));
    assert_eq!(script.lock().unwrap().ports.first(), Some(&port));
    forwards.stop(&id);
}

#[tokio::test]
async fn an_account_that_cant_run_the_session_forwards_without_one() {
    let (forwards, script) = registry(&[Act::SessionEnds, Act::Listen]);
    let s = session("e0000010");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let (id, mut rx) = forwards.start(&s, spec("abababababab", 80, free_port(), None), false, Ok(())).unwrap();
    settled(&mut rx).await;
    assert_eq!(forwards.get(&id).unwrap().state, ForwardState::Listening);
    assert_eq!(script.lock().unwrap().sessions, [true, false], "at once, without a session, and without a pause");
    forwards.stop(&id);
}

#[tokio::test]
async fn the_ssh_configs_own_forwards_fail_a_forward_before_it_starts() {
    let (forwards, script) = registry(&[]);
    let s = session("e0000005");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let problem = Problem::new("sshConfig", "Your SSH config opens forwards of its own for build-box: LocalForward 5432 db:5432.", None);
    let (id, mut rx) = forwards.start(&s, spec("eeeeeeeeeeee", 80, free_port(), None), false, Err(problem.clone())).unwrap();
    settled(&mut rx).await;
    assert_eq!(forwards.get(&id).map(|f| (f.state, f.problem)), Some((ForwardState::Failed, Some(problem))));
    assert!(script.lock().unwrap().ports.is_empty(), "no ssh ran");
}

#[tokio::test]
async fn switching_engines_stops_every_forward() {
    let (forwards, script) = registry(&[Act::Listen, Act::Listen]);
    let s = session("e0000006");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let (_, mut a) = forwards.start(&s, spec("ffffffffffff", 80, free_port(), None), false, Ok(())).unwrap();
    let (_, mut b) = forwards.start(&s, spec("ffffffffffff", 443, free_port(), None), false, Ok(())).unwrap();
    settled(&mut a).await;
    settled(&mut b).await;
    assert_eq!(forwards.of("e0000006").len(), 2);
    forwards.engine_gone("e0000006");
    until("both runs end", || script.lock().unwrap().cancelled == 2).await;
    assert!(forwards.overview().forwards.is_empty() && forwards.overview().engine.is_none());
    assert!(
        matches!(forwards.start(&s, spec("ffffffffffff", 80, free_port(), None), false, Ok(())), Err(EngineError::EngineChanged)),
        "nothing starts for an engine not in use"
    );
    // Another engine in use takes over: the first one's forwards are gone already.
    let other = session("e0000007");
    forwards.set_engine(other.engine.clone(), Vec::new());
    assert!(forwards.of("e0000006").is_empty());
}

fn running(id: &str, name: &str, app: Option<&str>, host_port: u16, state: ContainerState) -> Container {
    Container {
        id: format!("{id}0000000000000000"),
        name: name.into(),
        image: "nginx:1.29-alpine".into(),
        command: None,
        state,
        health: None,
        status: String::new(),
        created_at: None,
        ports: vec![PortBinding { host_ip: Some("0.0.0.0".into()), host_port: Some(host_port), container_port: 80, protocol: "tcp".into() }],
        compose_project: app.map(str::to_string),
        compose_service: app.map(|_| "web".to_string()),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

#[tokio::test]
async fn an_app_keeps_its_ports_forwarded_as_containers_come_and_go() {
    let (forwards, _) = registry(&[]);
    let s = session("e0000008");
    forwards.set_engine(s.engine.clone(), vec!["shop".into()]);
    forwards.mark_config_checked("e0000008");
    let (web, admin, other) = (free_port(), free_port(), free_port());
    let list = vec![
        running("aaaa11112222", "shop-web-1", Some("shop"), web, ContainerState::Running),
        running("bbbb11112222", "shop-admin-1", Some("shop"), admin, ContainerState::Exited),
        running("cccc11112222", "blog-web-1", Some("blog"), other, ContainerState::Running),
    ];
    forwards.reconcile(Some(s.clone()), &list, forwards.mark()).await;
    let ids = |f: &Forwards| f.overview().forwards.iter().map(|f| (f.container.clone(), f.by_app)).collect::<Vec<_>>();
    assert_eq!(ids(forwards), [("shop-web-1".to_string(), true)], "the running container of the app that's switched on");
    // A container that starts later joins.
    let mut later = list.clone();
    later[1].state = ContainerState::Running;
    forwards.reconcile(Some(s.clone()), &later, forwards.mark()).await;
    assert_eq!(ids(forwards).len(), 2);
    // One stopped by hand stays off while its container runs, even with its app switched on.
    let admin_id = forward_id(&later[1].id, 80);
    forwards.stop(&admin_id);
    forwards.reconcile(Some(s.clone()), &later, forwards.mark()).await;
    assert!(forwards.get(&admin_id).is_none());
    // A container that stops takes its forward with it; started again, it's forwarded again.
    forwards.container_stopped(&later[1].id[..12]);
    forwards.reconcile(Some(s.clone()), &later, forwards.mark()).await;
    assert!(forwards.get(&admin_id).is_some(), "held back only until the container stopped");
    let mut stopped = later.clone();
    stopped[0].state = ContainerState::Exited;
    forwards.reconcile(Some(s.clone()), &stopped, forwards.mark()).await;
    assert!(forwards.get(&forward_id(&later[0].id, 80)).is_none(), "a list without it running settles it too");
    // Turning the app off stops what it kept forwarded.
    forwards.set_apps(Vec::new());
    forwards.stop_app("shop");
    assert!(forwards.overview().forwards.is_empty());
}

#[test]
fn pauses_double_up_to_thirty_seconds() {
    let mut backoff = Backoff::default();
    let secs: Vec<u64> = (0..8).map(|_| backoff.pause().as_secs()).collect();
    assert_eq!(secs, [1, 2, 4, 8, 16, 30, 30, 30]);
    assert_eq!(backoff.attempt(), 8);
    backoff.reset();
    assert_eq!(backoff.pause(), Duration::from_secs(1));
}

fn forward(state: ForwardState, local: u16) -> Forward {
    Forward {
        id: "aaaaaaaaaaaa:80".into(),
        engine: "e0000009".into(),
        container_id: "aaaaaaaaaaaa".into(),
        container: "shop-web-1".into(),
        app: Some("shop".into()),
        service: Some("web".into()),
        container_port: 80,
        host_ip: Some("0.0.0.0".into()),
        host_port: 8080,
        host: "build-box.lan".into(),
        local_port: local,
        moved: (local != 8080).then_some(Moved::Taken),
        ipv6: true,
        state,
        problem: None,
        by_app: false,
        started_ms: 0,
        restarts: 0,
        ready_ms: Some(400),
    }
}

#[test]
fn a_remote_engines_ports_read_from_here() {
    let containers = vec![
        running("aaaaaaaaaaaa", "shop-web-1", Some("shop"), 8080, ContainerState::Running),
        Container {
            ports: vec![PortBinding { host_ip: Some("127.0.0.1".into()), host_port: Some(5432), container_port: 5432, protocol: "tcp".into() }],
            ..running("bbbbbbbbbbbb", "db", None, 5432, ContainerState::Running)
        },
    ];
    let remote = RemoteRef { id: "e0000009".into(), name: "build-box".into(), host: "build-box.lan".into() };
    let mut list = crate::endpoints::build(Some(crate::engine::model::EngineKind::Docker), &containers, &[], &[]);
    localize_with(&mut list, &remote, &[forward(ForwardState::Listening, 8081)]);
    let web = list.iter().find(|e| e.id.contains("aaaaaaaaaaaa")).unwrap();
    assert_eq!((web.address.as_str(), web.host_port, web.check.as_deref()), ("localhost:8081", 8081, Some("127.0.0.1:8081")), "asked through its forward");
    let side = web.remote.as_ref().unwrap();
    assert_eq!((side.engine.as_str(), side.address.as_str(), side.port), ("build-box", "build-box.lan:8080", 8080));
    assert_eq!(side.forward.as_ref().map(|f| f.local_port), Some(8081));
    let db = list.iter().find(|e| e.id.contains("bbbbbbbbbbbb")).unwrap();
    assert_eq!((db.address.as_str(), db.check.as_deref()), ("build-box.lan:5432", None), "never asked here: 127.0.0.1:5432 here isn't its port");
    assert!(db.remote.as_ref().unwrap().forward.is_none());
    assert_eq!(list.iter().map(|e| e.host_port).collect::<Vec<_>>(), [5432, 8081], "in port order again");
    // A forward that isn't listening yet isn't asked.
    let mut list = crate::endpoints::build(Some(crate::engine::model::EngineKind::Docker), &containers, &[], &[]);
    localize_with(&mut list, &remote, &[forward(ForwardState::Starting, 8080)]);
    assert_eq!(list.iter().find(|e| e.id.contains("aaaaaaaaaaaa")).unwrap().check, None);
    let mut local = crate::endpoints::build(Some(crate::engine::model::EngineKind::Docker), &containers, &[], &[]);
    localize(&mut local, None);
    assert!(local.iter().all(|e| e.remote.is_none() && e.address.starts_with("localhost:")), "an engine here is left as it is");
}

/// Stands in for the engine's container list: one container, in `state`, publishing port 80 on
/// `host_port`, or an engine that doesn't answer. Counts the reads.
struct Engine {
    state: ContainerState,
    host_port: u16,
    answers: bool,
    reads: usize,
}

fn lister(id: &'static str, engine: Arc<Mutex<Engine>>) -> Lister {
    Arc::new(move || {
        let engine = engine.clone();
        Box::pin(async move {
            let mut e = engine.lock().unwrap();
            e.reads += 1;
            if !e.answers {
                return Err(EngineError::Timeout(10));
            }
            Ok(vec![running(id, "shop-web-1", None, e.host_port, e.state)])
        })
    })
}

/// Sends a container event, as the engine's stream does, until the follower has read the
/// containers once more: it subscribes when the first forward starts, a moment after.
async fn sent(container_id: &str, action: &str, engine: &Arc<Mutex<Engine>>) {
    let before = engine.lock().unwrap().reads;
    let event = crate::engine::model::EngineEvent {
        engine: EngineKind::Docker,
        generation: 1,
        object_type: "container".into(),
        action: action.into(),
        id: container_id.into(),
        name: Some("shop-web-1".into()),
        time: None,
        details: Default::default(),
    };
    for _ in 0..20 {
        crate::mcp::events::publish(&event);
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if engine.lock().unwrap().reads > before {
                // What the read found is settled right after it.
                tokio::time::sleep(Duration::from_millis(50)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    panic!("the follower never read the containers after {action}");
}

#[tokio::test]
async fn a_stop_that_arrives_after_the_container_started_again_keeps_its_forward() {
    let (forwards, _) = registry(&[Act::Listen, Act::Listen]);
    let s = session("e0000011");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let engine = Arc::new(Mutex::new(Engine { state: ContainerState::Running, host_port: port, answers: true, reads: 0 }));
    forwards.set_lister(lister("dddd11112222", engine.clone()));
    let web = spec("dddd11112222", 80, port, None);
    let (id, mut rx) = forwards.start(&s, web.clone(), false, Ok(())).unwrap();
    settled(&mut rx).await;
    // Podman reads its events from a file: a stop from the run before can arrive after the start.
    sent(&web.container_id, "cleanup", &engine).await;
    assert!(forwards.get(&id).is_some(), "the container runs, so its forward stays");
    engine.lock().unwrap().state = ContainerState::Exited;
    sent(&web.container_id, "died", &engine).await;
    until("a container that stopped takes its forward", || forwards.get(&id).is_none()).await;
}

#[tokio::test]
async fn a_container_running_again_on_another_port_loses_its_old_forward() {
    let (forwards, _) = registry(&[Act::Listen]);
    let s = session("e0000012");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let engine = Arc::new(Mutex::new(Engine { state: ContainerState::Running, host_port: free_port(), answers: true, reads: 0 }));
    forwards.set_lister(lister("eeee11112222", engine.clone()));
    let web = spec("eeee11112222", 80, free_port(), None);
    let (id, mut rx) = forwards.start(&s, web.clone(), false, Ok(())).unwrap();
    settled(&mut rx).await;
    sent(&web.container_id, "stop", &engine).await;
    until("the old run's port isn't forwarded anymore", || forwards.get(&id).is_none()).await;
}

#[tokio::test]
async fn a_stop_is_taken_at_its_word_when_the_engine_cant_be_read() {
    let (forwards, _) = registry(&[Act::Listen]);
    let s = session("e0000013");
    forwards.set_engine(s.engine.clone(), Vec::new());
    let port = free_port();
    let engine = Arc::new(Mutex::new(Engine { state: ContainerState::Running, host_port: port, answers: false, reads: 0 }));
    forwards.set_lister(lister("ffff11112222", engine.clone()));
    let web = spec("ffff11112222", 80, port, None);
    let (id, mut rx) = forwards.start(&s, web.clone(), false, Ok(())).unwrap();
    settled(&mut rx).await;
    sent(&web.container_id, "die", &engine).await;
    until("the forward goes", || forwards.get(&id).is_none()).await;
}

#[tokio::test]
async fn a_list_read_before_a_forward_started_leaves_it_be() {
    let (forwards, _) = registry(&[Act::Listen]);
    let s = session("e0000014");
    forwards.set_engine(s.engine.clone(), Vec::new());
    // The list was asked for, then the forward started from a newer view, then the list came.
    let mark = forwards.mark();
    let (id, mut rx) = forwards.start(&s, spec("abcd11112222", 80, free_port(), None), false, Ok(())).unwrap();
    settled(&mut rx).await;
    forwards.reconcile(None, &[], mark).await;
    assert!(forwards.get(&id).is_some(), "a list older than the forward doesn't settle it");
    forwards.reconcile(None, &[], forwards.mark()).await;
    assert!(forwards.get(&id).is_none(), "a newer one does");
}
