use super::*;
use crate::{
    engine::proxy::engines::ApplyState,
    netdiag::trace::{StepStatus, parse_probe},
};

const DNS_DESKTOP: &str = include_str!("../../../../tests/fixtures/doctor/dns-docker-desktop.txt");
const DNS_NXDOMAIN: &str = include_str!("../../../../tests/fixtures/doctor/dns-wslc-nxdomain.txt");
const VM_DESKTOP: &str = include_str!("../../../../tests/fixtures/doctor/vm-docker-desktop.txt");
const VM_WSLC: &str = include_str!("../../../../tests/fixtures/doctor/vm-wslc-session.txt");
const VM_SILENT: &str = include_str!("../../../../tests/fixtures/doctor/vm-wsl-nat-silent.txt");
const MTU_ALL: &str = include_str!("../../../../tests/fixtures/doctor/mtu-wslc.txt");
const MTU_NO_PING: &str = include_str!("../../../../tests/fixtures/doctor/mtu-no-ping.txt");
const MTU_VPN: &str = include_str!("../../../../tests/fixtures/doctor/mtu-vpn-1400.txt");

fn plan() -> Plan {
    Plan {
        kind: EngineKind::Docker,
        engine: "Docker Engine".into(),
        source: Some("api".into()),
        source_label: "api".into(),
        target: target(None).unwrap(),
        proxy: None,
        proxy_source: "Windows proxy settings".into(),
        windows: true,
        vm: true,
        wsl_vm: false,
        here: "this PC",
    }
}

fn cert(name: &str) -> CertInfo {
    CertInfo {
        fingerprint: format!("{:0>64}", name.len()),
        subject: name.into(),
        issuer: name.into(),
        not_before_ms: 0,
        not_after_ms: i64::MAX,
        self_signed: true,
        managed: false,
    }
}

fn chain(authority: &str, anchor: Anchor) -> Tls {
    let leaf =
        CertInfo { subject: "registry-1.docker.io".into(), issuer: authority.into(), self_signed: false, fingerprint: "ab".repeat(32), ..cert(authority) };
    Tls {
        chain: vec![leaf, cert(authority)],
        version: Some("TLS 1.3"),
        anchor,
        bytes_in: 4200,
        status_line: Some("HTTP/1.1 401 Unauthorized".into()),
        ..Tls::default()
    }
}

fn answer(addresses: &[&str]) -> Answer {
    Answer { server: Some("192.168.65.7".into()), addresses: addresses.iter().map(|s| s.to_string()).collect(), error: None, elapsed_ms: Some(20) }
}

/// Everything working, as Docker Desktop on this PC sees Docker Hub.
fn healthy() -> Facts {
    Facts {
        helper: Some(Ok(())),
        container_proxy: Some(ContainerProxy { from_container: true, ..ContainerProxy::default() }),
        container_dns: Some(answer(&["98.82.39.226"])),
        container_tcp: Some(Connection::Open),
        container_tls: Some(chain("Amazon Root CA 1", Anchor::Public)),
        mtu: Some(parse_mtu(&parse_probe(MTU_ALL))),
        vm: Some(parse_vm(&parse_probe(VM_DESKTOP))),
        host_dns: Some(answer(&["98.82.39.226"])),
        host_tcp: Some(Connection::Open),
        host_tls: Some(chain("Amazon Root CA 1", Anchor::Public)),
        target: Some(Ok(401)),
        dns_servers: vec!["192.168.1.1".into()],
        ..Facts::default()
    }
}

#[test]
fn targets_default_to_docker_hub_and_read_hosts_ports_and_urls() {
    let hub = target(None).unwrap();
    assert_eq!(
        (hub.host.as_str(), hub.port, hub.tls, hub.url.as_str(), hub.path.as_str()),
        ("registry-1.docker.io", 443, true, "https://registry-1.docker.io/", "/")
    );
    let port = target(Some("harbor.contoso.com:8443")).unwrap();
    assert_eq!((port.port, port.tls, port.url.as_str()), (8443, true, "https://harbor.contoso.com:8443/"));
    let plain = target(Some("example.com:80")).unwrap();
    assert!(!plain.tls);
    assert_eq!(plain.url, "http://example.com/");
    let url = target(Some("https://ghcr.io/v2/?n=1")).unwrap();
    assert_eq!((url.host.as_str(), url.path.as_str()), ("ghcr.io", "/v2/?n=1"));
    assert_eq!(target(Some("  ")).unwrap().host, DEFAULT_TARGET);
    assert!(target(Some("[2606:4700::6810:84e5]")).unwrap().url.starts_with("https://[2606:4700::6810:84e5]/"));
    for bad in ["localhost:5000", "127.0.0.1", "dns:53/udp", "-x", "ftp://example.com", "a b"] {
        assert!(target(Some(bad)).is_err(), "{bad}");
    }
}

#[test]
fn helper_commands_take_values_only_as_operands() {
    let image = "docker.io/library/busybox@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028";
    let joined = probe_args("quayside-helper-doctor-1", Some("df64d501cae3"), image).unwrap();
    assert_eq!(
        joined,
        [
            "run",
            "--detach",
            "--rm",
            "--name",
            "quayside-helper-doctor-1",
            "--label",
            HELPER_LABEL,
            "--network",
            "container:df64d501cae3",
            image,
            "sleep",
            "120"
        ]
    );
    assert!(!probe_args("quayside-helper-doctor-1", None, image).unwrap().iter().any(|a| a == "--network"), "a new container gets the default network");
    assert!(probe_args("quayside-helper-doctor-1", Some("--privileged"), image).is_err());
    assert!(probe_args("someone-else", None, image).is_err());
    assert!(pipe_args("quayside-helper-doctor-1", "-e", 443).is_err());
    assert_eq!(pipe_args("quayside-helper-doctor-1", "example.com", 443).unwrap(), ["exec", "-i", "quayside-helper-doctor-1", "nc", "example.com", "443"]);
    let wslc = vm_args(EngineKind::Wslc, "quayside-helper-doctor-vm-1", image, "example.com").unwrap();
    assert_eq!(wslc[..5], ["system", "session", "run", "sh", "-c"]);
    assert_eq!(wslc.last().map(String::as_str), Some("example.com"));
    let docker = vm_args(EngineKind::Docker, "quayside-helper-doctor-vm-1", image, "example.com").unwrap();
    assert!(docker.windows(2).any(|w| w == ["--network", "host"]));
    assert!(vm_args(EngineKind::Apple, "quayside-helper-doctor-vm-1", image, "example.com").is_err());
    assert_eq!(shown(EngineKind::Docker, &docker[..2], image), "docker run --rm");
    assert_eq!(shown(EngineKind::Wslc, &[image.to_string(), "a b".into()], image), "wslc busybox:1.37 'a b'");
    for script in [dns_script(), connect_script(), mtu_script(), VM_SCRIPT.to_string()] {
        assert!(script.contains("\"$1") || script.contains("h=$1"), "{script}");
    }
}

#[test]
fn lookups_read_from_busybox_and_bind() {
    let hub = Answer::from_probe(&parse_probe(DNS_DESKTOP));
    assert_eq!(hub.server.as_deref(), Some("192.168.65.7"));
    assert_eq!(hub.addresses.len(), 8);
    assert_eq!(hub.short(), "100.57.242.138, 98.82.39.226 and 6 more");
    let missing = Answer::from_probe(&parse_probe(DNS_NXDOMAIN));
    assert!(!missing.ok());
    assert_eq!(missing.error.as_deref(), Some("The name doesn't exist."));

    let wslc = parse_vm(&parse_probe(VM_WSLC));
    assert!(wslc.mirrored && !wslc.dns_tunneling());
    assert_eq!(wslc.answer.addresses.len(), 4, "bind's nslookup, IPv6 too");
    assert_eq!(wslc.addresses, ["192.168.1.46/24"]);
    let desktop = parse_vm(&parse_probe(VM_DESKTOP));
    assert!(!desktop.mirrored);
    assert_eq!((desktop.mtu, desktop.answer.server.as_deref()), (Some(1500), Some("192.168.65.7")));
    let silent = parse_vm(&parse_probe(VM_SILENT));
    assert!(silent.dns_tunneling() && !silent.answer.ok());
    assert_eq!(silent.answer.error.as_deref(), Some("The DNS server didn't answer."));
}

#[test]
fn answers_that_point_at_different_worlds_are_split() {
    assert!(split_answers(&answer(&["10.20.30.40"]), &answer(&["52.1.2.3"])), "a VPN's private answer against the public one");
    assert!(!split_answers(&answer(&["52.1.2.3"]), &answer(&["54.9.8.7"])), "different CDN addresses are normal");
    assert!(!split_answers(&answer(&["10.0.0.1"]), &answer(&["192.168.1.9"])));
    assert!(!split_answers(&answer(&["2001:db8::1"]), &answer(&["10.0.0.1"])), "no IPv4 on one side says nothing");
}

#[test]
fn proxy_variables_read_in_either_case_with_sign_ins_masked() {
    let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    let found = container_proxy(
        &env(&[("https_proxy", "http://alice:s3cret@proxy.contoso.com:8080"), ("NO_PROXY", "localhost,.corp")]),
        "registry-1.docker.io",
        true,
        true,
    );
    assert_eq!(found.used, Some(("proxy.contoso.com".into(), 8080)));
    assert_eq!(found.vars[0], ("HTTPS_PROXY".into(), "http://alice:***@proxy.contoso.com:8080".into()));
    assert!(!found.vars.iter().any(|(_, v)| v.contains("s3cret")));
    let bypassed = container_proxy(&env(&[("HTTPS_PROXY", "proxy:3128"), ("no_proxy", "*.docker.io")]), "registry-1.docker.io", true, true);
    assert!(bypassed.bypassed && bypassed.used.is_none());
    let all = container_proxy(&env(&[("ALL_PROXY", "socks5://gw:1080")]), "example.com", true, false);
    assert_eq!(all.used, Some(("gw".into(), 1080)));
    assert!(container_proxy(&env(&[("HTTP_PROXY", "proxy:3128")]), "example.com", true, true).used.is_none(), "HTTPS uses HTTPS_PROXY");
    assert!(
        no_proxy_covers("localhost, .contoso.com", "registry.contoso.com") && no_proxy_covers("*", "x") && !no_proxy_covers("contoso.com.evil", "contoso.com")
    );
    assert_eq!(mask("user@proxy:8080"), "***@proxy:8080");
}

#[test]
fn mtu_reads_answers_shortfalls_and_silence() {
    let all = parse_mtu(&parse_probe(MTU_ALL));
    assert!(all.answers_ping && all.clean());
    assert_eq!((all.path_mtu(), all.short()), (Some(1500), None));
    let vpn = parse_mtu(&parse_probe(MTU_VPN));
    assert_eq!(vpn.path_mtu(), Some(1400));
    assert_eq!(vpn.short(), Some((1400, 1500)));
    let silent = parse_mtu(&parse_probe(MTU_NO_PING));
    assert!(!silent.answers_ping);
    assert_eq!(silent.error.as_deref(), Some("It doesn't answer ping."));
    let lossy = Mtu { answers_ping: true, answered: vec![548, 1472], lost: vec![1372], iface_mtu: Some(1500), ..Mtu::default() };
    assert!(!lossy.clean() && lossy.short().is_none(), "a lost ping below one that answered is chance, not a limit");

    let tls = chain("Amazon Root CA 1", Anchor::Public);
    let no_ping = mtu_outcome("api", "registry-1.docker.io", &silent, Some(&tls));
    assert_eq!(no_ping.status, StepStatus::Pass, "the handshake brought back more than a packet: {no_ping:?}");
    assert_eq!(mtu_outcome("api", "registry-1.docker.io", &silent, None).status, StepStatus::Skipped);
    assert_eq!(mtu_outcome("api", "example.com", &vpn, None).status, StepStatus::Fail);
    assert_eq!(mtu_outcome("api", "example.com", &vpn, Some(&tls)).status, StepStatus::Warn);
}

#[test]
fn routes_overlap_networks_and_the_vm_but_not_the_engines_own_links() {
    let r = |prefix: &str, interface: &str, vpn: Option<&str>| Route {
        block: parse_lenient(prefix).unwrap(),
        gateway: None,
        interface: interface.into(),
        source: None,
        vpn: vpn.map(String::from),
    };
    let routes = vec![
        r("172.16.0.0/12", "Ethernet 4", Some("Cisco AnyConnect")),
        // Windows lists addresses inside a network as routes of their own.
        r("172.16.255.255/32", "Ethernet 4", Some("Cisco AnyConnect")),
        r("192.168.1.0/24", "Wi-Fi", None),
        r("0.0.0.0/0", "Wi-Fi", None),
        r("172.22.80.0/20", "vEthernet (WSL (Hyper-V firewall))", None),
    ];
    let networks = vec![
        ("shop_backend".to_string(), vec!["172.21.0.0/16".to_string()], true),
        ("bridge".to_string(), vec!["172.17.0.0/16".to_string()], false),
        ("other".to_string(), vec!["10.5.0.0/16".to_string()], true),
    ];
    let found = overlaps(&networks, Some(("where Docker Engine runs".into(), "172.22.80.5/20".into())), &routes);
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(
        (found[0].owner.as_str(), found[0].subnet.as_str(), found[0].network, found[0].route.as_str()),
        ("shop_backend", "172.21.0.0/16", true, "172.16.0.0/12")
    );
    assert_eq!((found[1].owner.as_str(), found[1].network), ("bridge", false));
    assert!(found.iter().all(|o| o.vpn.as_deref() == Some("Cisco AnyConnect") && o.interface == "Ethernet 4"));
    assert_eq!((found[2].owner.as_str(), found[2].subnet.as_str()), ("where Docker Engine runs", "172.22.80.0/20"));
}

#[test]
fn hops_take_their_worst_step() {
    let mut steps = plan_steps(&plan());
    assert_eq!(hop_status(&steps, Hop::Container), StepStatus::Pending);
    steps[0].status = StepStatus::Pass;
    assert_eq!(hop_status(&steps, Hop::Container), StepStatus::Running, "some done, some not yet");
    for s in steps.iter_mut().filter(|s| s.hop == Hop::Container) {
        s.status = StepStatus::Pass;
    }
    steps.iter_mut().find(|s| s.id == id::CONTAINER_TLS).unwrap().status = StepStatus::Warn;
    assert_eq!(hop_status(&steps, Hop::Container), StepStatus::Warn);
    steps.iter_mut().find(|s| s.id == id::CONTAINER_MTU).unwrap().status = StepStatus::Fail;
    assert_eq!(hop_status(&steps, Hop::Container), StepStatus::Fail);
    let labels: Vec<String> = hops(&plan(), &steps).into_iter().map(|h| h.label).collect();
    assert_eq!(labels, ["api", "Docker Engine", "This PC", "No proxy", "registry-1.docker.io"]);
    let linux = Plan { windows: false, here: "this computer", ..plan() };
    let ids: Vec<&str> = plan_steps(&linux).iter().map(|s| s.id).collect();
    assert!(!ids.contains(&id::WSL) && !ids.contains(&id::PORTS), "{ids:?}");
    let plain = Plan { target: target(Some("example.com:80")).unwrap(), ..plan() };
    assert!(!plan_steps(&plain).iter().any(|s| s.id == id::CONTAINER_TLS || s.id == id::HOST_TLS), "http has no TLS to check");
}

#[test]
fn a_healthy_path_passes() {
    let v = verdict(&plan(), &healthy());
    assert_eq!(v.status, StepStatus::Pass, "{v:?}");
    assert_eq!(v.summary, "api reaches registry-1.docker.io. Its certificate comes from Amazon Root CA 1.");
    assert!(v.fixes.is_empty() && v.hop.is_none());
}

#[test]
fn interception_offers_to_trust_the_authority() {
    let f = Facts { container_tls: Some(chain("Contoso TLS Inspection Root", Anchor::Private)), ..healthy() };
    let v = verdict(&plan(), &f);
    assert_eq!((v.status, v.hop), (StepStatus::Fail, Some(Hop::Container)), "{v:?}");
    assert_eq!(v.summary, "Something between api and registry-1.docker.io signs HTTPS as Contoso TLS Inspection Root, while this PC sees Amazon Root CA 1.");
    let trust = &v.fixes[0];
    assert_eq!((trust.kind, trust.title.as_str()), (FixKind::TrustCertificate, "Trust Contoso TLS Inspection Root in engines and containers"));
    assert_eq!(trust.certificate.as_ref().map(|c| c.subject.as_str()), Some("Contoso TLS Inspection Root"));
    assert!(trust.detail.contains("applies it to Docker Engine,"), "{}", trust.detail);

    // An engine Quayside can't give certificates to is named, with where they go instead.
    let unsupported = EngineNetwork { state: ApplyState::Unsupported, ..EngineNetwork::stopped(EngineKind::Wslc, "x") };
    let v = verdict(&plan(), &Facts { engine_proxy: Some(unsupported), ..f.clone() });
    assert!(v.fixes[0].detail.ends_with("Quayside can't add certificates to Docker Engine itself."), "{}", v.fixes[0].detail);
    let desktop =
        EngineNetwork { state: ApplyState::ReadOnly, elsewhere: Some("Windows' certificate store".into()), ..EngineNetwork::stopped(EngineKind::Docker, "x") };
    let v = verdict(&plan(), &Facts { engine_proxy: Some(desktop), ..f.clone() });
    assert!(v.fixes[0].detail.ends_with("Add it to Docker Engine in Windows' certificate store."), "{}", v.fixes[0].detail);

    // Once Quayside trusts it and new containers get it, only the old container is left.
    let fingerprint = cert("Contoso TLS Inspection Root").fingerprint;
    let settled = Facts { added: vec![fingerprint], containers_trust: true, ..f.clone() };
    let v = verdict(&plan(), &settled);
    assert_eq!(v.status, StepStatus::Warn);
    assert_eq!((v.fixes[0].kind, v.fixes[0].title.as_str()), (FixKind::Manual, "Recreate api"));

    // Inspection on this PC's side too, which nothing here trusts yet.
    let mut here = chain("Contoso TLS Inspection Root", Anchor::Private);
    here.trusted_here = Some(Err("UnknownIssuer".into()));
    let both = Facts { host_tls: Some(here), ..f };
    let v = verdict(&plan(), &both);
    assert!(v.summary.starts_with("Your network signs HTTPS for registry-1.docker.io as Contoso TLS Inspection Root"), "{}", v.summary);
    assert_eq!(v.fixes.iter().filter(|x| x.kind == FixKind::TrustCertificate).count(), 1, "one certificate, one fix");
}

#[test]
fn names_only_this_pc_resolves_need_dns_servers() {
    let f = Facts {
        vm: Some(parse_vm(&parse_probe(VM_SILENT))),
        container_dns: Some(Answer { error: Some("The DNS server didn't answer.".into()), ..Answer::default() }),
        ..healthy()
    };
    let v = verdict(&plan(), &f);
    assert_eq!((v.status, v.hop), (StepStatus::Fail, Some(Hop::Engine)), "{v:?}");
    assert!(v.summary.starts_with("This PC resolves registry-1.docker.io, but where Docker Engine runs it doesn't"), "{}", v.summary);
    // WSL's DNS tunnel is already on, so the engine gets this PC's DNS servers itself.
    let dns = &v.fixes[0];
    assert_eq!((dns.kind, dns.title.as_str()), (FixKind::SetDns, "Give Docker Engine DNS servers that answer"));
    assert!(dns.snippet.as_deref().unwrap().contains("\"dns\": [\"192.168.1.1\"]"), "{:?}", dns.snippet);
    // Docker Engine in a WSL distro without the tunnel: turning it on is the fix.
    let mut no_tunnel = parse_vm(&parse_probe(VM_SILENT));
    no_tunnel.nameservers = vec!["172.22.80.1".into()];
    let v = verdict(&Plan { wsl_vm: true, ..plan() }, &Facts { vm: Some(no_tunnel.clone()), ..f.clone() });
    let dns = &v.fixes[0];
    assert_eq!((dns.kind, dns.title.as_str()), (FixKind::SetDns, "Turn on WSL's DNS tunneling"));
    assert!(dns.snippet.as_deref().unwrap().contains("dnsTunneling=true"));
    // WSL Containers' session VM doesn't read .wslconfig, and it has no daemon.json: --dns it is.
    let v = verdict(&Plan { kind: EngineKind::Wslc, engine: "WSL Containers".into(), wsl_vm: true, ..plan() }, &Facts { vm: Some(no_tunnel), ..f });
    let dns = &v.fixes[0];
    assert_eq!((dns.title.as_str(), dns.snippet.as_deref()), ("Give containers DNS servers that answer", Some("wslc run --dns 192.168.1.1 <image>")));

    // A VPN's DNS answers this PC with a private address, the container with a public one.
    let split = Facts { host_dns: Some(answer(&["10.20.30.40"])), ..healthy() };
    let v = verdict(&plan(), &split);
    assert_eq!(v.status, StepStatus::Warn);
    assert!(v.summary.contains("they ask different DNS servers"), "{}", v.summary);
    assert!(v.fixes[0].snippet.as_deref().unwrap().contains("\"192.168.1.1\""), "{:?}", v.fixes[0]);
}

#[test]
fn a_proxy_only_network_needs_the_proxy_in_containers() {
    let p = Plan { proxy: Some(reqwest::Url::parse("http://proxy.contoso.com:8080").unwrap()), ..plan() };
    let f = Facts {
        container_tcp: Some(Connection::TimedOut),
        container_tls: None,
        proxy_here: Some(Connection::Open),
        proxy_there: Some(Connection::Open),
        ..healthy()
    };
    let v = verdict(&p, &f);
    // The container lacks the proxy variables; the proxy itself answers both sides.
    assert_eq!((v.status, v.hop), (StepStatus::Fail, Some(Hop::Container)), "{v:?}");
    assert_eq!(v.summary, "api connects to registry-1.docker.io directly and got no answer, but this network needs the proxy at proxy.contoso.com:8080.");
    assert_eq!(v.fixes[0].kind, FixKind::PassProxy);
    assert!(v.fixes[1].snippet.as_deref().unwrap().contains("HTTPS_PROXY=http://proxy.contoso.com:8080"));

    let row = EngineNetwork { state: ApplyState::NotApplied, name: "Docker Engine in Ubuntu".into(), ..EngineNetwork::stopped(EngineKind::Docker, "x") };
    let v = verdict(&p, &Facts { engine_proxy: Some(row), proxy_here: Some(Connection::Open), ..healthy() });
    assert_eq!(v.status, StepStatus::Warn);
    assert_eq!((v.fixes[0].kind, v.fixes[0].title.as_str()), (FixKind::ApplyProxy, "Apply the proxy to Docker Engine in Ubuntu"));

    let loopback = Plan { proxy: Some(reqwest::Url::parse("http://127.0.0.1:3128").unwrap()), ..plan() };
    let own = ContainerProxy { used: Some(("127.0.0.1".into(), 3128)), from_container: true, ..ContainerProxy::default() };
    let v =
        verdict(&loopback, &Facts { container_proxy: Some(own), container_tcp: Some(Connection::Refused), proxy_here: Some(Connection::Open), ..healthy() });
    assert!(v.summary.starts_with("api can't reach its proxy at 127.0.0.1:3128."), "{}", v.summary);
    assert!(v.fixes[0].detail.contains("host.docker.internal"));
}

#[test]
fn routes_mtu_ports_and_the_probe_each_say_what_to_do() {
    let overlap = Overlap {
        owner: "shop_backend".into(),
        subnet: "172.21.0.0/16".into(),
        network: true,
        route: "172.16.0.0/12".into(),
        interface: "Ethernet 4".into(),
        vpn: Some("Cisco AnyConnect".into()),
    };
    let v = verdict(&plan(), &Facts { overlaps: vec![overlap.clone()], free_subnet: Some("172.20.0.0/16".into()), ..healthy() });
    assert_eq!(v.status, StepStatus::Warn);
    assert_eq!(v.summary, "Cisco AnyConnect sends 172.16.0.0/12 through Ethernet 4, which overlaps shop_backend (172.21.0.0/16).");
    let subnet = &v.fixes[0];
    assert_eq!(
        (subnet.kind, subnet.network.as_deref(), subnet.subnet.as_deref(), subnet.avoid.as_slice(), subnet.href.as_deref()),
        (FixKind::ChangeSubnet, Some("shop_backend"), Some("172.20.0.0/16"), ["172.16.0.0/12".to_string()].as_slice(), Some("/networks?create=1"))
    );
    assert!(subnet.detail.ends_with("Suggest a Free Subnet picks 172.20.0.0/16, clear of 172.16.0.0/12."), "{}", subnet.detail);

    // The default bridge: a network of your own, or bip in daemon.json.
    let bridge = Overlap { owner: "bridge".into(), subnet: "172.17.0.0/16".into(), network: false, ..overlap.clone() };
    let v = verdict(&plan(), &Facts { overlaps: vec![bridge], free_subnet: Some("172.20.0.0/16".into()), ..healthy() });
    assert_eq!(v.fixes.iter().map(|f| f.kind).collect::<Vec<_>>(), [FixKind::ChangeSubnet, FixKind::Manual]);
    assert!(v.fixes[1].snippet.as_deref().unwrap().contains("\"bip\": \"172.20.0.1/16\""));

    // WSL's own subnet moves when WSL starts again with the VPN up.
    let vm = Overlap { owner: "where Docker Engine runs".into(), subnet: "172.22.80.0/20".into(), network: false, ..overlap };
    let v = verdict(&Plan { wsl_vm: true, ..plan() }, &Facts { overlaps: vec![vm.clone()], ..healthy() });
    assert_eq!((v.fixes[0].title.as_str(), v.fixes[0].snippet.as_deref()), ("Restart WSL after the VPN connects", Some("wsl --shutdown")));
    let v = verdict(&plan(), &Facts { overlaps: vec![vm], ..healthy() });
    assert_eq!(v.fixes[0].title, "Move Docker Desktop's subnet");

    // Several subnets under one VPN route: the summary counts the rest, and each kind gets its fix.
    let routes = vec![Route {
        block: parse_lenient("172.16.0.0/12").unwrap(),
        gateway: None,
        interface: "Ethernet 4".into(),
        source: None,
        vpn: Some("Cisco AnyConnect".into()),
    }];
    let networks =
        vec![("bridge".to_string(), vec!["172.17.0.0/16".to_string()], false), ("shop_backend".to_string(), vec!["172.21.0.0/16".to_string()], true)];
    let found = overlaps(&networks, Some(("where Docker Engine runs".into(), "172.22.80.5/20".into())), &routes);
    let v = verdict(&Plan { wsl_vm: true, ..plan() }, &Facts { overlaps: found, free_subnet: Some("10.100.0.0/16".into()), ..healthy() });
    assert_eq!(v.summary, "Cisco AnyConnect sends 172.16.0.0/12 through Ethernet 4, which overlaps shop_backend (172.21.0.0/16) and 2 more subnets.");
    let titles: Vec<&str> = v.fixes.iter().map(|f| f.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Move shop_backend to a free subnet",
            "Run containers on a network of your own",
            "Move Docker Engine's bridge network",
            "Restart WSL after the VPN connects"
        ]
    );

    let stalled = Tls { failure: Some(Failure::Stalled), ..Tls::default() };
    let v = verdict(&plan(), &Facts { mtu: Some(parse_mtu(&parse_probe(MTU_VPN))), container_tls: Some(stalled), ..healthy() });
    assert_eq!(v.status, StepStatus::Fail);
    assert_eq!(v.fixes[0].title, "Lower the MTU to 1400");
    assert!(v.fixes[0].snippet.as_deref().unwrap().contains("com.docker.network.driver.mtu=1400"));

    let v = verdict(
        &plan(),
        &Facts { reserved: vec![ReservedPort { container: "web".into(), port: 50051, start: 50000, end: 50099, running: false }], ..healthy() },
    );
    assert_eq!((v.status, v.fixes[0].kind, v.fixes[0].href.as_deref()), (StepStatus::Fail, FixKind::FreePort, Some("/ports")));

    let v = verdict(
        &plan(),
        &Facts { helper: Some(Err("pull access denied".into())), container_dns: None, container_tcp: None, container_tls: None, mtu: None, ..healthy() },
    );
    assert_eq!(v.status, StepStatus::Warn);
    assert!(v.summary.starts_with("Quayside couldn't start its probe container"), "{}", v.summary);
}

#[test]
fn a_target_nothing_reaches_fails_at_the_target() {
    let v = verdict(
        &plan(),
        &Facts { host_tcp: Some(Connection::TimedOut), container_tcp: Some(Connection::TimedOut), container_tls: None, host_tls: None, ..healthy() },
    );
    assert_eq!((v.status, v.hop), (StepStatus::Fail, Some(Hop::Target)));
    assert_eq!(v.summary, "registry-1.docker.io didn't answer on port 443 from this PC or api.");
}

#[test]
fn step_outcomes_read_plainly() {
    let p = plan();
    let tls = chain("Contoso TLS Inspection Root", Anchor::Private);
    let there = tls_outcome("api", "registry-1.docker.io", &tls, false);
    assert_eq!(there.status, StepStatus::Warn);
    assert_eq!(there.summary, "TLS 1.3, signed by Contoso TLS Inspection Root, which isn't a public authority");
    let mut here = tls.clone();
    here.trusted_here = Some(Err("x".into()));
    assert_eq!(tls_outcome("this PC", "registry-1.docker.io", &here, true).status, StepStatus::Fail);
    assert_eq!(tls_outcome("api", "example.com", &Tls { failure: Some(Failure::Stalled), ..Tls::default() }, false).status, StepStatus::Fail);

    let silent = Answer { error: Some("The DNS server didn't answer.".into()), ..Answer::default() };
    assert_eq!(dns_outcome(EngineKind::Docker, "api", "example.com", &silent, true).status, StepStatus::Warn, "a proxy looks names up itself");
    assert_eq!(host_dns_outcome("this PC", "example.com", &silent, true).status, StepStatus::Pass);
    assert_eq!(connect_outcome("this PC", "example.com:443", &Connection::TimedOut, None, true).status, StepStatus::Warn);
    assert_eq!(connect_outcome("this PC", "example.com:443", &Connection::TimedOut, None, false).status, StepStatus::Fail);

    let firewall = FirewallRead::Read(Firewall {
        enabled: Some(true),
        inbound: "Block".into(),
        outbound: "Block".into(),
        loopback: Some(true),
        rules: 4,
        blocked_out: Vec::new(),
    });
    let wsl = wsl_outcome(&WslConfig::default(), Some(&parse_vm(&parse_probe(VM_WSLC))), Some(&firewall));
    assert_eq!(wsl.status, StepStatus::Fail);
    assert_eq!(wsl.summary, "Mirrored networking, DNS tunneling left at WSL's default, Hyper-V firewall: inbound block, outbound block");
    let unread = wsl_outcome(&WslConfig::default(), None, None);
    assert_eq!(unread.status, StepStatus::Pass);
    assert!(unread.explanation.unwrap().contains("Get-NetFirewallHyperVVMSetting"), "says how to check by hand");

    let routes = routes_outcome(&[], Err("no ip".into()));
    assert_eq!(routes.status, StepStatus::Skipped);
    assert_eq!(proxy_vars_outcome(&p, &ContainerProxy { from_container: true, ..ContainerProxy::default() }).summary, "api has no proxy variables");
}
