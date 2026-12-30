//! Launching a template on each engine: Valkey, small and quick to start, from the real catalog.
//! The password Quayside made has to work, and be needed, over the port it published on 127.0.0.1.
//!
//! ```text
//! cargo test --lib -- --ignored templates::live --test-threads=1
//! ```

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{
    launch::{self, Context, Event, Request, StepStatus},
    plan,
    records::{self, Memory, Secrets},
};
use crate::{
    engine::{Backend, ObjectType, model::EngineKind},
    live::on_every_engine,
};

/// A host port for this engine, as `live::port` picks them, so one engine's leftovers can't block another's.
fn port(b: &Backend) -> u16 {
    26379
        + match b.kind {
            EngineKind::Wslc => 0,
            EngineKind::Docker => 100,
            EngineKind::Podman => 200,
            EngineKind::Apple => 300,
            EngineKind::WindowsContainers => 400,
        }
}

/// Sends RESP commands to the server on 127.0.0.1:`port` and returns what it answered.
async fn ask(port: u16, commands: &[&[&str]]) -> String {
    let mut stream =
        tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(("127.0.0.1", port))).await.expect("connects in time").expect("connects");
    let mut out = String::new();
    for command in commands {
        out.push_str(&format!("*{}\r\n", command.len()));
        for part in *command {
            out.push_str(&format!("${}\r\n{part}\r\n", part.len()));
        }
    }
    stream.write_all(out.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let mut buf = [0u8; 256];
    // Each command answers one line.
    while answer.iter().filter(|&&b| b == b'\n').count() < commands.len() {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await.expect("answers in time").unwrap();
        if n == 0 {
            break;
        }
        answer.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&answer).into_owned()
}

on_every_engine!(launches_valkey);

async fn launches_valkey(b: Backend) {
    let dir = crate::live::temp_dir("templates");
    // A launch's name has at most 40 characters, so it's the test's own, with nothing added.
    let name = crate::live::name();
    let _ = b.remove(ObjectType::Container, &name, true).await;
    let _ = b.remove(ObjectType::Volume, &format!("{name}-data"), false).await;
    let secrets = Memory::default();
    let token = CancellationToken::new();
    let free = |p: u16, protocol: &str| plan::port_free(p, protocol);
    let cx = Context { backend: &b, data_dir: &dir, secrets: &secrets, token: &token, port_free: &free };
    let mut request = Request::new("valkey", &name);
    request.ports.insert("valkey".into(), port(&b));

    let started = std::time::Instant::now();
    let mut events = Vec::new();
    let outcome = launch::launch(&cx, &request, &mut |e| events.push(e))
        .await
        .unwrap_or_else(|e| panic!("{} couldn't launch Valkey: {e} {:?}", b.kind.display_name(), e.detail()));
    eprintln!("{}: launched Valkey in {:.1} s", b.kind.display_name(), started.elapsed().as_secs_f64());
    assert!(outcome.ready, "Valkey said it was ready");
    let finished: Vec<(&str, StepStatus)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Step { id, status, .. } if *status != StepStatus::Running => Some((id.as_str(), *status)),
            _ => None,
        })
        .collect();
    assert_eq!(finished.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ["pull", "volumes", "start", "ready"]);
    assert!(finished.iter().all(|(_, s)| matches!(s, StepStatus::Done | StepStatus::Skipped)), "{finished:?}");

    let launch = &outcome.launch;
    assert_eq!(launch.bind, "127.0.0.1");
    assert_eq!(launch.volumes, [format!("{name}-data")]);
    let container = b.containers().await.unwrap().into_iter().find(|c| c.name == name).expect("the container is listed");
    let published = container.ports.iter().find(|p| p.host_port == Some(port(&b))).expect("its port is published");
    assert!(published.host_ip.as_deref().is_none_or(|ip| ip == "127.0.0.1"), "published on {:?}", published.host_ip);
    let inspect = b.inspect(ObjectType::Container, &name).await.unwrap();
    assert_eq!(inspect.pointer("/Config/Labels/dev.quayside.template.launch").and_then(|v| v.as_str()), Some(launch.id.as_str()));
    assert!(b.volumes().await.unwrap().iter().any(|v| v.name == format!("{name}-data")));

    let password = secrets.read(&launch.id).unwrap().get("password").cloned().expect("the password is in the store");
    assert!(ask(port(&b), &[&["PING"]]).await.starts_with("-NOAUTH"), "Valkey needs the password");
    let answer = ask(port(&b), &[&["AUTH", &password], &["PING"]]).await;
    assert_eq!(answer, "+OK\r\n+PONG\r\n");
    assert_eq!(records::load(&dir).launches.len(), 1);

    let again = launch::launch(&cx, &request, &mut |_| {}).await.err().expect("a second launch with the same name is refused");
    assert!(again.to_string().contains("already"), "{again}");

    launch::remove(&b, &dir, &secrets, &launch.id, true, &token).await.unwrap();
    assert!(b.containers().await.unwrap().iter().all(|c| c.name != name), "the container is gone");
    assert!(b.volumes().await.unwrap().iter().all(|v| v.name != format!("{name}-data")), "and its volume");
    assert!(secrets.read(&launch.id).unwrap().is_empty(), "and its password");
    assert!(records::load(&dir).launches.is_empty(), "and Quayside's record of it");
    let _ = std::fs::remove_dir_all(&dir);
}
