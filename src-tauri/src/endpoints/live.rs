//! Endpoints on a real engine: nginx published on 127.0.0.1 is listed, answers as HTTP with its
//! page's title, and a program holds its host port; a port with nothing listening behind it gives
//! no reply (or reads as closed); and `collect` reports both the way agents see them. Ports are
//! published on 127.0.0.1 only, with the engine picking the host port.
//!
//! ```text
//! cargo test --lib -- --ignored endpoints::live --test-threads=1
//! ```

use std::time::{Duration, Instant};

use super::*;
use crate::{
    engine::{ObjectType, PortSpec, RunSpec},
    live::{ALPINE, NGINX, ensure_image, named, on_every_engine, temp_dir},
};

async fn clear(b: &Backend, containers: [&str; 2]) {
    for name in containers {
        let _ = b.remove(ObjectType::Container, name, true).await;
    }
}

fn loopback(port: u16) -> PortSpec {
    PortSpec { host_ip: Some("127.0.0.1".into()), host_port: None, container_port: port, protocol: "tcp".into() }
}

async fn answer(check: &str) -> probe::Answer {
    let targets = probe::parse_asked(&[check.to_string()], &[]).unwrap();
    let probe = probe::probe_all(&targets, true).await.remove(0);
    eprintln!("{check} answered {:?} in {} ms", probe.answer, probe.ms);
    probe.answer
}

async fn published_ports_are_probed(b: Backend) {
    let (web_name, quiet_name) = (named("web"), named("quiet"));
    clear(&b, [&web_name, &quiet_name]).await;
    ensure_image(&b, NGINX).await;
    ensure_image(&b, ALPINE).await;
    b.run_container(&RunSpec { name: Some(web_name.clone()), image: NGINX.into(), ports: vec![loopback(80)], ..Default::default() }).await.unwrap();
    // Nothing listens on port 9 inside.
    b.run_container(&RunSpec {
        name: Some(quiet_name.clone()),
        image: ALPINE.into(),
        command: Some("sleep 300".into()),
        ports: vec![loopback(9)],
        ..Default::default()
    })
    .await
    .unwrap();

    let containers = b.containers().await.unwrap();
    let list = build(Some(b.kind), &containers, &[], &[]);
    let find = |name: &str| {
        list.iter().find(|e| matches!(&e.target, Target::Container { name: n, .. } if n == name)).cloned().unwrap_or_else(|| panic!("{name} isn't in {list:?}"))
    };
    let web = find(&web_name);
    assert_eq!((web.reach, web.protocol, web.phase), (Reach::ThisComputer, Protocol::Tcp, Phase::Live), "{web:?}");
    let check = web.check.clone().expect("a live TCP port is checked");

    // nginx takes a moment to start listening.
    let started = Instant::now();
    let page = loop {
        let page = answer(&check).await;
        if matches!(page, probe::Answer::Http { .. }) || started.elapsed() > Duration::from_secs(30) {
            break page;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert_eq!(
        page,
        probe::Answer::Http { status: 200, title: Some("Welcome to nginx!".into()), content_type: Some("text/html".into()), landed: None, redirect: None },
        "{}",
        web.address
    );
    let held = owners::owners(&[web.host_port]).await.unwrap();
    eprintln!("{} is held by {held:?}", web.address);
    assert!(held.iter().any(|o| o.protocol == Protocol::Tcp), "something listens on {}", web.address);

    let quiet = find(&quiet_name);
    let nothing = answer(&quiet.check.clone().expect("checked")).await;
    eprintln!("nothing listening behind {}: {nothing:?}", quiet.address);
    // Rootless Podman's port forwarder accepts the connection itself, and with nothing behind it,
    // sometimes holds it open longer than the probe listens, which reads as a quiet TCP service.
    let held_open = b.kind == EngineKind::Podman && matches!(nothing, probe::Answer::Tcp { banner: None, .. });
    assert!(matches!(nothing, probe::Answer::NoReply | probe::Answer::Closed) || held_open, "{nothing:?}");

    let listed = collect(Some(&b), &temp_dir("endpoints"), &[]).await.unwrap();
    let agent = listed.iter().find(|l| l.endpoint.host_port == web.host_port).unwrap_or_else(|| panic!("{listed:?}"));
    assert!(matches!(agent.answer, Some(probe::Answer::Http { status: 200, .. })) && !agent.held_by.is_empty(), "{agent:?}");
    clear(&b, [&web_name, &quiet_name]).await;
}

on_every_engine!(published_ports_are_probed);
