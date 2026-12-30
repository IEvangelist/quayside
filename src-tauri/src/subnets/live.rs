//! Network create options on a real engine: Suggest a Free Subnet picks a block nothing here uses,
//! a network made with it (gateway, IP range, labels, internal, and IPv6 and DNS servers where the
//! engine takes them) reads back from inspect as asked, a second network on the same subnet is
//! refused in plain words, and the next suggestion goes around the first. On Linux, Docker Engine
//! also makes a macvlan network on the interface the default route uses.
//!
//! Every test removes the networks it made (named from `live::name()`) even when it fails: its
//! body runs in a task of its own, and the networks go once that task ends, however it ends.
//!
//! ```text
//! cargo test --lib -- --ignored subnets::live --test-threads=1
//! ```

use std::future::Future;

use serde_json::Value;

use super::*;
use crate::{
    engine::{
        EnvVar, ObjectType,
        model::EngineKind,
        networks::{Driver, NetworkSpec, subnets_of},
    },
    live::{named, on_every_engine},
};

/// Whether a network is one the running test made.
fn ours(network: &str) -> bool {
    network.starts_with(&format!("{}-", crate::live::name()))
}

async fn clear(b: &Backend) {
    if let Ok(list) = b.networks().await {
        for n in list.into_iter().filter(|n| ours(&n.name)) {
            if let Err(e) = b.remove(ObjectType::Network, &n.name, true).await {
                eprintln!("couldn't remove {}: {e}", n.name);
            }
        }
    }
    forget();
}

/// Runs `body`, then removes every network it made, whether it passed or panicked.
async fn cleaned(b: &Backend, body: impl Future<Output = ()> + Send + 'static) {
    clear(b).await;
    let ended = tokio::spawn(crate::live::current().scope(body)).await;
    clear(b).await;
    let left: Vec<String> = b.networks().await.unwrap_or_default().into_iter().map(|n| n.name).filter(|n| ours(n)).collect();
    if let Err(e) = ended {
        std::panic::resume_unwind(e.into_panic());
    }
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// A field from either inspect shape: Docker's `Internal`, Podman's `internal`.
fn get<'a>(v: &'a Value, docker: &str, podman: &str) -> Option<&'a Value> {
    v.pointer(docker).or_else(|| v.pointer(podman))
}

async fn create_with_options(b: Backend) {
    let engine = b.clone();
    cleaned(&b, async move {
        let b = engine;
        let cold = suggest_for(&b, Family::Ipv4, None, Duration::ZERO).await.unwrap();
        let warm = suggest_for(&b, Family::Ipv4, None, Duration::from_secs(60)).await.unwrap();
        eprintln!(
            "{}: suggested {} clear of {} networks and {} routes (VPNs: {:?}): {:.1} ms reading, {:.3} ms from the read space",
            b.kind.display_name(),
            cold.subnet,
            cold.networks,
            cold.routes,
            cold.vpns,
            cold.ms,
            warm.ms
        );
        assert!(cold.fresh && !warm.fresh);
        assert_eq!(cold.subnet, warm.subnet, "the same space gives the same block");
        let subnet = cidr::parse(&cold.subnet).unwrap();
        let (seen, _) = space(&b, Duration::ZERO).await;
        assert!(seen.used.iter().all(|u| !u.block.overlaps(subnet)), "{subnet} overlaps {:?}", seen.used);

        let range = Block { family: Family::Ipv4, start: subnet.start + 128, len: 25 };
        let mut spec = NetworkSpec {
            name: named("options"),
            subnet: Some(subnet.to_string()),
            gateway: cold.gateway.clone(),
            ip_range: Some(range.to_string()),
            internal: true,
            labels: vec![EnvVar { key: "com.example.team".into(), value: "payments".into() }],
            ..Default::default()
        };
        // WSL Containers takes one subnet, so its IPv6 network is the next test's.
        let ipv6 = if b.kind == EngineKind::Wslc { None } else { Some(suggest_for(&b, Family::Ipv6, None, Duration::from_secs(60)).await.unwrap().subnet) };
        spec.ipv6 = ipv6.is_some();
        spec.ipv6_subnet = ipv6.clone();
        if b.kind == EngineKind::Podman {
            spec.dns = vec!["1.1.1.1".into(), "9.9.9.9".into()];
        }
        let id = b.create_network_with(&spec).await.unwrap();
        eprintln!("created {} ({id})", spec.name);

        let inspect = b.inspect(ObjectType::Network, &spec.name).await.unwrap();
        let subnets: Vec<Block> = subnets_of(&inspect.to_string()).into_iter().map(|s| s.block).collect();
        assert!(subnets.contains(&subnet), "{inspect:#}");
        if let Some(v6) = &ipv6 {
            assert!(subnets.contains(&cidr::parse(v6).unwrap()), "{inspect:#}");
        }
        let text = inspect.to_string();
        assert!(text.contains(cold.gateway.as_deref().unwrap()), "the gateway: {inspect:#}");
        // Docker writes the range back as it was given. Podman writes the addresses it leases: from
        // inside the range (its first address, the range's own, is skipped) to the range's last.
        let lease = inspect
            .pointer("/subnets")
            .and_then(Value::as_array)
            .and_then(|all| all.iter().find(|s| s["subnet"] == subnet.to_string()))
            .and_then(|s| s.get("lease_range"));
        match lease {
            Some(lease) => {
                assert_eq!(lease["end_ip"].as_str(), Some(range.last().to_string().as_str()), "the IP range: {inspect:#}");
                let start = lease["start_ip"].as_str().and_then(|s| s.parse::<std::net::IpAddr>().ok());
                assert!(start.is_some_and(|s| range.holds(s)), "the IP range: {inspect:#}");
            }
            None => assert!(text.contains(&range.to_string()), "the IP range: {inspect:#}"),
        }
        assert_eq!(get(&inspect, "/Internal", "/internal"), Some(&Value::Bool(true)), "{inspect:#}");
        assert_eq!(get(&inspect, "/Labels/com.example.team", "/labels/com.example.team").and_then(Value::as_str), Some("payments"), "{inspect:#}");
        if b.kind == EngineKind::Podman {
            assert_eq!(inspect.pointer("/network_dns_servers"), Some(&serde_json::json!(["1.1.1.1", "9.9.9.9"])), "{inspect:#}");
        }

        let clash = NetworkSpec { name: named("clash"), subnet: Some(subnet.to_string()), ..Default::default() };
        let refused = b.create_network_with(&clash).await.unwrap_err();
        assert!(refused.to_string().starts_with(&format!("Another network already uses addresses in {subnet}.")), "{refused}: {:?}", refused.detail());
        let twice = b.create_network_with(&NetworkSpec { name: spec.name.clone(), ..Default::default() }).await.unwrap_err();
        assert_eq!(twice.to_string(), format!("There's already a network named {}.", spec.name), "{:?}", twice.detail());

        let (after, _) = space(&b, Duration::ZERO).await;
        assert!(after.used.iter().any(|u| u.name == spec.name && u.block == subnet), "{:?}", after.used);
        let next = suggest_for(&b, Family::Ipv4, None, Duration::ZERO).await.unwrap();
        assert!(!cidr::parse(&next.subnet).unwrap().overlaps(subnet), "{} after {subnet}", next.subnet);
    })
    .await;
}

/// An IPv6 network from a suggested unique local subnet. On WSL Containers, which takes one subnet,
/// it's the only one given, and WSL Containers picks the IPv4 subnet itself.
async fn ipv6_network(b: Backend) {
    let engine = b.clone();
    cleaned(&b, async move {
        let b = engine;
        let v6 = suggest_for(&b, Family::Ipv6, None, Duration::ZERO).await.unwrap();
        assert!(v6.subnet.starts_with("fd") && v6.subnet.ends_with("::/64"), "{}", v6.subnet);
        let spec = NetworkSpec { name: named("v6"), ipv6: true, ipv6_subnet: Some(v6.subnet.clone()), ..Default::default() };
        b.create_network_with(&spec).await.unwrap();
        let inspect = b.inspect(ObjectType::Network, &spec.name).await.unwrap();
        let subnets: Vec<Block> = subnets_of(&inspect.to_string()).into_iter().map(|s| s.block).collect();
        assert!(subnets.contains(&cidr::parse(&v6.subnet).unwrap()), "{inspect:#}");
        assert_eq!(get(&inspect, "/EnableIPv6", "/ipv6_enabled"), Some(&Value::Bool(true)), "{inspect:#}");
    })
    .await;
}

/// A macvlan network on the interface this computer's default route uses, with the IP range at the
/// top of its network, as the dialog's Use This Network fills it in. Linux only: elsewhere the
/// engine runs in a VM and the driver is refused before anything runs.
async fn macvlan_on_the_lan(b: Backend) {
    if b.kind != EngineKind::Docker {
        return;
    }
    let engine = b.clone();
    cleaned(&b, async move {
        let b = engine;
        let spec =
            |parent: Option<String>, subnet: Option<String>| NetworkSpec { name: named("lan"), driver: Driver::Macvlan, parent, subnet, ..Default::default() };
        if !cfg!(target_os = "linux") {
            let refused = b.create_network_with(&spec(None, None)).await.unwrap_err();
            assert!(refused.to_string().contains("runs in a VM"), "{refused}");
            return;
        }
        let (seen, _) = space(&b, Duration::ZERO).await;
        let Some(lan) = seen.interfaces.iter().find(|i| i.default).cloned() else {
            return eprintln!("skipped: no interface carries the default route here: {:?}", seen.interfaces);
        };
        let block = cidr::parse(&lan.subnet).unwrap();
        let top = Block { family: Family::Ipv4, start: block.end() - 31, len: 27 };
        let mut lan_spec = spec(Some(lan.name.clone()), Some(lan.subnet.clone()));
        lan_spec.gateway = lan.gateway.clone();
        lan_spec.ip_range = Some(top.to_string());
        b.create_network_with(&lan_spec).await.unwrap();
        let inspect = b.inspect(ObjectType::Network, &lan_spec.name).await.unwrap();
        assert_eq!(inspect.pointer("/Driver").and_then(Value::as_str), Some("macvlan"), "{inspect:#}");
        assert_eq!(inspect.pointer("/Options/parent").and_then(Value::as_str), Some(lan.name.as_str()), "{inspect:#}");
        let missing = NetworkSpec { name: named("nowhere"), driver: Driver::Macvlan, parent: Some("quayside0".into()), ..Default::default() };
        let refused = b.create_network_with(&missing).await.unwrap_err();
        eprintln!("a missing parent: {refused} ({:?})", refused.detail());
    })
    .await;
}

on_every_engine!(create_with_options, ipv6_network, macvlan_on_the_lan);
