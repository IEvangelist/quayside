//! Live cloud links, on every engine. The "cloud" is a second network holding a web server and a
//! relay gateway that runs the same script as the user's; the relay also serves a private DNS zone.
//! The link under test connects the "site" network to it, exactly as the Deploy page does, and a
//! plain container on the site network then fetches the web server by its private name.
//!
//! ```text
//! cargo test --lib -- --ignored cloudnet::live --test-threads=1
//! ```

use serde_json::Value;

use super::{
    LinkState, apply,
    config::{self, CloudLink, Protocol, Provider, Secrets},
    connect, deliver, disconnect, gateway_name, gateway_spec, ip_on, wait_for,
};
use crate::{
    engine::{Backend, ObjectType},
    live::{ALPINE, Made, claim, ensure_image, named, on_every_engine, run},
};

const SITE_SUBNET: &str = "192.168.210.0/24";
const CLOUD_SUBNET: &str = "192.168.220.0/24";

// The networks and containers each check makes, named from the test, so they're removed however
// it ends.
fn site() -> String {
    named("site")
}

fn cloud() -> String {
    named("cloud")
}

fn web() -> String {
    named("web")
}

fn app() -> String {
    named("app")
}

fn late() -> String {
    named("late")
}

fn link(id: &str, protocol: Protocol, network: &str, remote: &str) -> CloudLink {
    CloudLink {
        id: id.into(),
        name: id.into(),
        engine: crate::engine::model::EngineKind::Docker,
        network: network.into(),
        provider: Provider::SelfHosted,
        protocol,
        endpoint: String::new(),
        remote_cidrs: vec![remote.into()],
        dns_servers: vec![],
        dns_domains: vec![],
        tunnel_address: None,
        peer_public_key: None,
        public_key: None,
        local_id: None,
        remote_id: None,
        created_ms: 0,
    }
}

async fn clean(b: &Backend) {
    for name in [web(), app(), late(), gateway_name("live-site"), gateway_name("live-relay")] {
        let _ = b.remove(ObjectType::Container, &name, true).await;
    }
    for network in [site(), cloud()] {
        let _ = b.remove(ObjectType::Network, &network, false).await;
    }
}

async fn ip(b: &Backend, container: &str, network: &str) -> String {
    let inspect: Value = b.inspect(ObjectType::Container, container).await.unwrap();
    ip_on(&inspect, network).unwrap_or_else(|| panic!("{container} has no address on {network}"))
}

async fn exec(b: &Backend, container: &str, script: &str) -> String {
    run(b, &["exec", container, "sh", "-c", script]).await
}

/// The networks, the web server, a container that's on the site network before the link connects,
/// and the relay, started and waiting for its settings. Returns the relay's site and cloud addresses.
async fn setup(b: &Backend, relay: &CloudLink) -> (String, String) {
    clean(b).await;
    // Quayside names each link's gateway itself, so they're claimed rather than named from the test.
    for id in ["live-site", "live-relay"] {
        claim(b, Made::Container(gateway_name(id))).await;
    }
    ensure_image(b, ALPINE).await;
    ensure_image(b, "busybox:1.37").await;
    run(b, &["network", "create", "--subnet", SITE_SUBNET, &site()]).await;
    run(b, &["network", "create", "--subnet", CLOUD_SUBNET, &cloud()]).await;
    run(
        b,
        &["run", "--detach", "--name", &web(), "--network", &cloud(), "busybox:1.37", "sh", "-c", "echo hello-from-the-cloud > /i.html; httpd -f -p 80 -h /"],
    )
    .await;
    run(b, &["run", "--detach", "--name", &app(), "--network", &site(), ALPINE, "sleep", "600"]).await;
    b.run_container(&gateway_spec(b.kind, relay)).await.unwrap();
    run(b, &["network", "connect", &site(), &gateway_name(&relay.id)]).await;
    wait_for(b, &relay.id, |s| s == "waiting", super::INSTALL_TIMEOUT, "installing").await.unwrap();
    (ip(b, &gateway_name(&relay.id), &site()).await, ip(b, &gateway_name(&relay.id), &cloud()).await)
}

/// Starts the relay with its tunnel file, then serves `web.private.test` from it.
async fn start_relay(b: &Backend, relay: &CloudLink, tunnel: &str, cloud_ip: &str) {
    deliver(b, &relay.id, "tunnel.conf", tunnel).await.unwrap();
    deliver(b, &relay.id, "config", &config::shell_config(relay)).await.unwrap();
    wait_for(b, &relay.id, |s| s == "up", super::START_TIMEOUT, "starting").await.unwrap();
    let web_ip = ip(b, &web(), &cloud()).await;
    let name = gateway_name(&relay.id);
    exec(
        b,
        &name,
        &format!("dnsmasq --no-resolv --no-hosts --listen-address={cloud_ip} --bind-interfaces --local=/private.test/ --host-record=web.private.test,{web_ip}"),
    )
    .await;
}

/// The site link is up, the container that was already there and one started later both reach
/// the web server by name, and disconnecting takes it all back out.
async fn check_site(b: &Backend, site: &CloudLink, secrets: &Secrets) {
    let outcome = connect(b, site, secrets).await.unwrap_or_else(|e| panic!("connect: {e:?}"));
    assert_eq!(
        outcome.members.iter().map(|m| (m.name.as_str(), m.routed, m.dns)).collect::<Vec<_>>(),
        [(app().as_str(), true, Some(true))],
        "{:?}",
        outcome.members
    );
    let mut state = outcome.status.state;
    for _ in 0..20 {
        if state == LinkState::Connected {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        state = super::status(b, site).await.state;
    }
    assert_eq!(state, LinkState::Connected);

    assert_eq!(exec(b, &app(), "wget -qO- -T 5 http://web.private.test/i.html").await.trim(), "hello-from-the-cloud");
    // Names on the container network and on the internet still resolve. getent stops at the first
    // answer; nslookup also tries the runner's own search domains and fails when they don't know it.
    assert!(!exec(b, &app(), &format!("getent hosts {}", gateway_name(&site.id))).await.trim().is_empty());

    run(b, &["run", "--detach", "--name", &late(), "--network", &site.network, ALPINE, "sleep", "600"]).await;
    let applied = apply(b, site).await.unwrap();
    assert!(applied.iter().all(|m| m.routed), "{applied:?}");
    assert_eq!(exec(b, &late(), "wget -qO- -T 5 http://web.private.test/i.html").await.trim(), "hello-from-the-cloud");

    let gateway_ip = outcome.status.gateway_ip.clone().expect("the gateway has an address");
    disconnect(b, site).await.unwrap();
    assert!(b.inspect(ObjectType::Container, &gateway_name(&site.id)).await.is_err());
    assert!(!exec(b, &app(), "ip route").await.contains(CLOUD_SUBNET));
    assert!(!exec(b, &app(), "cat /etc/resolv.conf").await.contains(&format!("nameserver {gateway_ip}")));
    clean(b).await;
}

async fn wireguard(b: Backend) {
    let mut relay = link("live-relay", Protocol::Wireguard, &cloud(), "10.99.0.2/32");
    relay.tunnel_address = Some("10.99.0.1/24".into());
    let (relay_site_ip, relay_cloud_ip) = setup(&b, &relay).await;
    let (relay_key, relay_public) = config::generate_key().unwrap();
    let (site_key, site_public) = config::generate_key().unwrap();
    let relay_tunnel = format!("[Interface]\nPrivateKey = {relay_key}\nListenPort = 51820\n\n[Peer]\nPublicKey = {site_public}\nAllowedIPs = 10.99.0.2/32\n");
    // The relay's routes are only the tunnel's; it leaves the cloud network as itself.
    relay.remote_cidrs = vec![];
    start_relay(&b, &relay, &relay_tunnel, &relay_cloud_ip).await;
    exec(&b, &gateway_name(&relay.id), "iptables -t nat -A POSTROUTING -s 10.99.0.0/24 ! -o wg0 -j MASQUERADE").await;

    let mut site = link("live-site", Protocol::Wireguard, &site(), CLOUD_SUBNET);
    site.endpoint = format!("{relay_site_ip}:51820");
    site.tunnel_address = Some("10.99.0.2/32".into());
    site.peer_public_key = Some(relay_public);
    site.dns_servers = vec![relay_cloud_ip];
    site.dns_domains = vec!["private.test".into()];
    check_site(&b, &site, &Secrets { private_key: Some(site_key), ..Secrets::default() }).await;
}

async fn ipsec(b: Backend) {
    let mut relay = link("live-relay", Protocol::Ipsec, &cloud(), SITE_SUBNET);
    relay.endpoint = "site.quayside.test".into();
    relay.local_id = Some("cloud.quayside.test".into());
    relay.remote_id = Some("site.quayside.test".into());
    let (relay_site_ip, relay_cloud_ip) = setup(&b, &relay).await;
    let secrets = Secrets { psk: Some("live-shared-key-123".into()), ..Secrets::default() };
    // The relay answers whoever connects, as a cloud VPN gateway does.
    let relay_tunnel = config::swanctl_conf(&relay, CLOUD_SUBNET, &secrets)
        .unwrap()
        .replace("remote_addrs = site.quayside.test", "remote_addrs = %any")
        .replace("start_action = start", "start_action = none")
        .replace("close_action = start", "close_action = none");
    start_relay(&b, &relay, &relay_tunnel, &relay_cloud_ip).await;
    // The relay hands site traffic to the cloud network as its own. A real cloud routes the site's
    // range back to its VPN gateway instead, but Podman's bridge firewall drops packets on a
    // network whose source address isn't from it, so the stand-in cloud translates.
    exec(&b, &gateway_name(&relay.id), &format!("iptables -t nat -A POSTROUTING -s {SITE_SUBNET} -d {CLOUD_SUBNET} -j MASQUERADE")).await;

    let mut site = link("live-site", Protocol::Ipsec, &site(), CLOUD_SUBNET);
    site.endpoint = relay_site_ip;
    site.local_id = Some("site.quayside.test".into());
    site.remote_id = Some("cloud.quayside.test".into());
    site.dns_servers = vec![relay_cloud_ip];
    site.dns_domains = vec!["private.test".into()];
    check_site(&b, &site, &secrets).await;
}

on_every_engine!(wireguard, ipsec);
