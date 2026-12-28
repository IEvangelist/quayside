//! A fake engine and app for testing watch sessions without either: the engine records every call
//! and answers from what the test set up, and the app keeps the notices a session sends.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::sync::{Notify, mpsc::UnboundedSender};
use tokio_util::sync::CancellationToken;

use super::{Done, Engine, Env, Host, Notice, Watches, plan::Outcome};
use crate::{
    engine::{
        ContainerAction,
        error::{EngineError, EngineResult},
        model::{Container, ContainerState, EngineKind},
    },
    locks::LockExt,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Run(Vec<String>),
    Archive { container: String, archive: Vec<u8> },
    Containers,
    Action(String, ContainerAction),
}

#[derive(Default)]
struct EngineState {
    calls: Vec<Call>,
    containers: Vec<Container>,
    /// A command naming this argument fails with this message.
    fail: Option<(String, String)>,
    /// Listing containers fails, as when the engine is busy.
    unlisted: bool,
}

#[derive(Clone, Default)]
pub struct FakeEngine(Arc<Mutex<EngineState>>);

impl FakeEngine {
    pub fn calls(&self) -> Vec<Call> {
        self.0.lock_safe().calls.clone()
    }

    pub fn clear(&self) {
        self.0.lock_safe().calls.clear();
    }

    pub fn set_containers(&self, containers: Vec<Container>) {
        self.0.lock_safe().containers = containers;
    }

    pub fn fail_when(&self, arg: &str, message: &str) {
        self.0.lock_safe().fail = Some((arg.into(), message.into()));
    }

    pub fn set_unlisted(&self, unlisted: bool) {
        self.0.lock_safe().unlisted = unlisted;
    }

    /// Every `exec … rm` the engine ran, by the paths each named.
    pub fn removed(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Run(args) if args.get(2).is_some_and(|a| a == "rm") => Some(args[5..].to_vec()),
                _ => None,
            })
            .collect()
    }

    /// What each archive copied in carried, by path.
    pub fn copied(&self) -> Vec<BTreeMap<String, Entry>> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Archive { archive, .. } => Some(entries(&archive)),
                _ => None,
            })
            .collect()
    }
}

impl Engine for FakeEngine {
    fn run(&self, args: Vec<String>, _timeout: Duration) -> impl Future<Output = EngineResult<String>> + Send {
        let mut state = self.0.lock_safe();
        let failed = state.fail.as_ref().filter(|(arg, _)| args.contains(arg)).map(|(_, message)| message.clone());
        state.calls.push(Call::Run(args));
        std::future::ready(match failed {
            Some(message) => Err(EngineError::Command { message, detail: None }),
            None => Ok(String::new()),
        })
    }

    fn copy_archive(&self, container: &str, archive: Vec<u8>) -> impl Future<Output = EngineResult<()>> + Send {
        self.0.lock_safe().calls.push(Call::Archive { container: container.into(), archive });
        std::future::ready(Ok(()))
    }

    fn containers(&self) -> impl Future<Output = EngineResult<Vec<Container>>> + Send {
        let mut state = self.0.lock_safe();
        state.calls.push(Call::Containers);
        std::future::ready(if state.unlisted { Err(EngineError::Timeout(30)) } else { Ok(state.containers.clone()) })
    }

    fn container_action(&self, container: &str, action: ContainerAction) -> impl Future<Output = EngineResult<()>> + Send {
        self.0.lock_safe().calls.push(Call::Action(container.into(), action));
        std::future::ready(Ok(()))
    }
}

pub fn container(app: &str, service: &str, id: &str, state: ContainerState) -> Container {
    Container {
        id: id.into(),
        name: format!("{app}-{service}-1"),
        image: format!("{app}-{service}"),
        command: None,
        state,
        health: None,
        status: String::new(),
        created_at: None,
        ports: Vec::new(),
        compose_project: Some(app.into()),
        compose_service: Some(service.into()),
        compose_dir: None,
        compose_file: None,
        networks: Vec::new(),
        devcontainer: None,
    }
}

/// One entry in an archive: its mode and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub mode: u32,
    pub dir: bool,
    pub bytes: Vec<u8>,
}

pub fn entries(archive: &[u8]) -> BTreeMap<String, Entry> {
    use std::io::Read;
    let mut out = BTreeMap::new();
    for entry in tar::Archive::new(archive).entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().to_string_lossy().trim_end_matches('/').to_string();
        let (mode, dir) = (entry.header().mode().unwrap(), entry.header().entry_type().is_dir());
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        out.insert(path, Entry { mode, dir, bytes });
    }
    out
}

#[derive(Default)]
pub struct HostState {
    pub engine: FakeEngine,
    pub watches: Watches,
    pub notices: Mutex<Vec<Notice>>,
    /// Each rebuild asked for: the service and why.
    pub rebuilds: Mutex<Vec<(String, String)>>,
    /// Each rebuild's token, which the session cancels to stop it.
    pub tokens: Mutex<Vec<CancellationToken>>,
    /// Lets the rebuild in flight finish building and start replacing containers.
    pub commit: Notify,
    /// A rebuild has started replacing containers.
    pub committed: AtomicBool,
    /// Lets the rebuild in flight finish replacing containers.
    pub release: Notify,
    pub no_engine: bool,
}

/// The app, as a session sees it. A rebuild builds until `commit`, which can be cancelled, then
/// replaces containers until `release`, which can't, as the real one does.
#[derive(Clone, Default)]
pub struct FakeHost(pub Arc<HostState>);

impl FakeHost {
    pub fn engine(&self) -> &FakeEngine {
        &self.0.engine
    }

    pub fn notices(&self) -> Vec<Notice> {
        self.0.notices.lock_safe().clone()
    }

    /// The message of every event so far, oldest first.
    pub fn messages(&self) -> Vec<String> {
        self.notices().into_iter().filter_map(|n| n.event.map(|e| e.message)).collect()
    }
}

impl Host for FakeHost {
    type Engine = FakeEngine;

    fn notify(&self, notice: Notice) {
        self.0.notices.lock_safe().push(notice);
    }

    fn engine(&self, _kind: EngineKind) -> EngineResult<FakeEngine> {
        if self.0.no_engine { Err(EngineError::NoEngine) } else { Ok(self.0.engine.clone()) }
    }

    fn watches(&self) -> Option<&Watches> {
        Some(&self.0.watches)
    }

    fn rebuild(&self, _env: &Env<Self>, _engine: &FakeEngine, service: &str, reason: &str, token: CancellationToken, done: &UnboundedSender<Done>) -> impl Future<Output = Outcome> + Send {
        let (state, service, done) = (self.0.clone(), service.to_string(), done.clone());
        state.rebuilds.lock_safe().push((service.clone(), reason.to_string()));
        state.tokens.lock_safe().push(token.clone());
        async move {
            tokio::select! {
                _ = token.cancelled() => return Outcome::Cancelled,
                _ = state.commit.notified() => {}
            }
            let _ = done.send(Done::Committed(service));
            state.committed.store(true, Ordering::SeqCst);
            state.release.notified().await;
            Outcome::Finished
        }
    }
}
