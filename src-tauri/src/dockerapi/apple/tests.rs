//! Apple's `container` behind Docker's API, against output recorded from `container` 1.8.0.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
};

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};

use super::{NoDaemon, convert, create, created_id, items, stream};
use crate::{
    dockerapi::{
        Cli, Handler, Target,
        proxy::{self, Conn},
    },
    engine::{error::EngineResult, model::EngineKind},
};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../../tests/fixtures/apple-container/1.8.0/", $name))
    };
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn first(text: &str) -> Value {
    parse(text)[0].clone()
}

/// The recorded container, running and attached to its network.
fn running() -> Value {
    let mut c = first(fixture!("inspect.json"));
    c["status"] = json!({
        "state": "running",
        "startedDate": "2026-12-21T17:00:00Z",
        "networks": [{"network": "quayside-capture", "hostname": "quayside-capture", "ipv4Address": "192.168.65.2/24", "ipv4Gateway": "192.168.65.1", "macAddress": "02:42:ac:11:00:02"}],
    });
    c
}

#[test]
fn only_containers_given_the_docker_socket_reach_the_docker_api() {
    let mut c = running();
    assert!(!convert::may_use_docker_api(&c, "192.168.65.2"), "an ordinary container on the network is turned away");
    c["configuration"]["labels"][convert::LABEL_DOCKER_API] = json!("1");
    assert!(convert::may_use_docker_api(&c, "192.168.65.2"));
    assert!(!convert::may_use_docker_api(&c, "192.168.65.3"), "only from its own address");
    assert!(convert::container_summary(&c, 0)["Labels"].get(convert::LABEL_DOCKER_API).is_none(), "the marker stays out of what clients see");
    c["status"]["state"] = json!("stopped");
    assert!(!convert::may_use_docker_api(&c, "192.168.65.2"));
}

#[test]
fn a_container_that_never_ran_inspects_as_created() {
    let c = first(fixture!("inspect.json"));
    let inspect = convert::container_inspect(&c);
    assert_eq!(inspect["Id"], "quayside-capture");
    assert_eq!(inspect["Name"], "/quayside-capture");
    assert_eq!(inspect["State"]["Status"], "created");
    assert_eq!(inspect["Config"]["Image"], "nginx:1.29-alpine");
    assert_eq!(inspect["Path"], "/docker-entrypoint.sh");
    assert_eq!(inspect["Args"], json!(["nginx", "-g", "daemon off;"]));
    assert_eq!(inspect["Config"]["Labels"], json!({"dev.quayside.test": "1"}));
    assert_eq!(inspect["Config"]["StopSignal"], "SIGQUIT");
    assert_eq!(inspect["HostConfig"]["PortBindings"]["80/tcp"], json!([{"HostIp": "127.0.0.1", "HostPort": "18080"}]));
    assert_eq!(inspect["HostConfig"]["Memory"], 536870912);
    assert_eq!(inspect["HostConfig"]["Binds"], json!(["quayside-capture:/data", "/Users/runner/quayside-capture-bind:/bind"]));
    let mounts = inspect["Mounts"].as_array().unwrap();
    assert_eq!((mounts[0]["Type"].as_str(), mounts[0]["Name"].as_str()), (Some("volume"), Some("quayside-capture")));
    assert_eq!((mounts[1]["Type"].as_str(), mounts[1]["Source"].as_str()), (Some("bind"), Some("/Users/runner/quayside-capture-bind")));
    assert!(inspect["NetworkSettings"]["Networks"].get("quayside-capture").is_some());

    let summary = convert::container_summary(&c, 0);
    assert_eq!(summary["Names"], json!(["/quayside-capture"]));
    assert_eq!((summary["State"].as_str(), summary["Status"].as_str()), (Some("created"), Some("Created")));
    assert_eq!(summary["Ports"], json!([{"IP": "127.0.0.1", "PrivatePort": 80, "PublicPort": 18080, "Type": "tcp"}]));
}

#[test]
fn a_running_container_shows_its_address_and_uptime() {
    let c = running();
    let started = convert::epoch(Some("2026-12-21T17:00:00Z"));
    let summary = convert::container_summary(&c, started + 300);
    assert_eq!((summary["State"].as_str(), summary["Status"].as_str()), (Some("running"), Some("Up 5 minutes")));
    let inspect = convert::container_inspect(&c);
    assert_eq!(inspect["State"]["Running"], true);
    assert_eq!(inspect["NetworkSettings"]["IPAddress"], "192.168.65.2");
    assert_eq!(inspect["NetworkSettings"]["IPPrefixLen"], 24);
    assert_eq!(inspect["NetworkSettings"]["Networks"]["quayside-capture"]["Gateway"], "192.168.65.1");
    assert_eq!(convert::gateway(&c).as_deref(), Some("192.168.65.1"));
}

#[test]
fn images_read_as_dockers_for_this_macs_platform() {
    let images = parse(fixture!("image-inspect.json"));
    let images = images.as_array().unwrap();
    let summaries = convert::image_summaries(images, "arm64");
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0]["Id"], "sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab");
    assert_eq!(summaries[0]["RepoTags"], json!(["alpine:3.21"]));
    assert_eq!(summaries[0]["Size"], 3976077);
    let inspect = convert::image_inspect(&images[0], &[], "arm64");
    assert_eq!((inspect["Architecture"].as_str(), inspect["Os"].as_str()), (Some("arm64"), Some("linux")));
    assert_eq!(inspect["RepoTags"], json!(["alpine:3.21"]));
    assert!(!inspect["RootFS"]["Layers"].as_array().unwrap().is_empty());
    assert!(!convert::image_history(&images[0], "arm64").is_empty());
}

#[test]
fn references_are_spelled_out_as_apple_names_images() {
    for (short, full) in [
        ("alpine", "docker.io/library/alpine:latest"),
        ("alpine:3.21", "docker.io/library/alpine:3.21"),
        ("docker.io/alpine", "docker.io/library/alpine:latest"),
        ("me/app", "docker.io/me/app:latest"),
        ("ghcr.io/me/app:1", "ghcr.io/me/app:1"),
        ("localhost:5000/app", "localhost:5000/app:latest"),
        ("alpine@sha256:abc", "docker.io/library/alpine@sha256:abc"),
    ] {
        assert_eq!(convert::full_reference(short), full, "{short}");
    }
}

#[test]
fn networks_and_volumes_read_as_dockers() {
    let list = parse(fixture!("network-list.json"));
    let default = convert::network_inspect(&list[0], &[]);
    assert_eq!((default["Name"].as_str(), default["Id"].as_str()), (Some("bridge"), Some("default")));
    assert!(default["Labels"].as_object().unwrap().is_empty(), "Apple's own role label stays hidden");
    let network = convert::network_inspect(&first(fixture!("network-inspect.json")), &[running()]);
    assert_eq!(network["IPAM"]["Config"][0]["Subnet"], "192.168.65.0/24");
    assert_eq!(network["Containers"]["quayside-capture"]["IPv4Address"], "192.168.65.2/24");
    let volume = convert::volume_inspect(&first(fixture!("volume-inspect.json")));
    assert_eq!(volume["Name"], "quayside-capture");
    assert!(volume["Mountpoint"].as_str().unwrap().ends_with("volume.img"));
}

fn flag_pairs(flags: &[String]) -> Vec<(String, String)> {
    flags.windows(2).filter(|w| w[0].starts_with("--")).map(|w| (w[0].clone(), w[1].clone())).collect()
}

#[test]
fn creates_become_container_create_options() {
    let body = json!({
        "Image": "nginx:1.29-alpine",
        "Env": ["A=1"],
        "Labels": {"x": "y"},
        "HostConfig": {
            "PortBindings": {"80/tcp": [{"HostPort": "8080"}], "443/tcp": [{"HostIp": "127.0.0.1", "HostPort": ""}]},
            "Binds": ["/Users/me/site:/usr/share/nginx/html:ro", "data:/data"],
            "RestartPolicy": {"Name": "always"},
            "Memory": 268435456,
            "NanoCpus": 1500000000,
        },
        "NetworkingConfig": {"EndpointsConfig": {"shop": {"Aliases": ["web"]}}},
    });
    let plan = create::plan(&body, Some("shop-web-1"), None, &create::Dns::default()).unwrap();
    let pairs = flag_pairs(&plan.flags);
    for (flag, value) in [
        ("--name", "shop-web-1"),
        ("--env", "A=1"),
        ("--label", "x=y"),
        ("--publish", "8080:80/tcp"),
        ("--volume", "/Users/me/site:/usr/share/nginx/html:ro"),
        ("--volume", "data:/data"),
        ("--network", "shop,alias=web.shop,alias=shop-web-1.shop"),
        ("--memory", "256M"),
        ("--cpus", "2"),
    ] {
        assert!(pairs.contains(&(flag.into(), value.into())), "{flag} {value} in {:?}", plan.flags);
    }
    assert_eq!(plan.random_ports, vec![(Some("127.0.0.1".into()), 443, "tcp".into())]);
    assert_eq!(plan.volumes, vec!["data"]);
    assert_eq!(plan.networks, vec!["shop"]);
    assert_eq!(plan.tail, vec!["nginx:1.29-alpine"]);
    assert!(plan.warnings.iter().any(|w| w.contains("restart")));
    assert!(plan.warnings.iter().any(|w| w.contains("DNS domain")), "without a domain, names don't resolve yet");
}

#[test]
fn aliases_belong_to_their_network_and_apples_dns_domain() {
    let body = json!({
        "Image": "redis:8",
        "HostConfig": {"NetworkMode": "shop_default", "DnsSearch": ["corp.example"]},
        "NetworkingConfig": {"EndpointsConfig": {"shop_default": {"Aliases": ["cache", "redis.example.test"]}}},
    });
    let taken = vec!["cache.shop-default.test".to_string()];
    let plan = create::plan(&body, Some("shop-cache-2"), None, &create::Dns { domain: Some("test"), taken: &taken }).unwrap();
    let pairs = flag_pairs(&plan.flags);
    assert!(pairs.contains(&("--network".into(), "shop_default,alias=redis.example.test,alias=shop-cache-2.shop-default.test".into())), "{:?}", plan.flags);
    let search: Vec<&String> = pairs.iter().filter(|(f, _)| f == "--dns-search").map(|(_, v)| v).collect();
    assert_eq!(search, ["corp.example", "shop-default.test", "test"], "the network comes first, so `cache` finds this network's");
    assert!(plan.warnings.iter().any(|w| w.contains("already has cache")), "{:?}", plan.warnings);
    assert!(!plan.warnings.iter().any(|w| w.contains("DNS domain")));
}

#[test]
fn ryuk_gets_the_docker_api_instead_of_privileges_and_the_socket() {
    let body = json!({
        "Image": "testcontainers/ryuk:0.11.0",
        "HostConfig": {"Privileged": true, "Binds": ["/var/run/docker.sock:/var/run/docker.sock:rw"], "PortBindings": {"8080/tcp": [{"HostPort": ""}]}},
    });
    let plan = create::plan(&body, None, None, &create::Dns::default()).unwrap();
    assert!(plan.docker_socket);
    assert!(!plan.flags.iter().any(|f| f.contains("docker.sock")), "{:?}", plan.flags);
    assert!(plan.warnings.iter().any(|w| w.contains("privileged")));
    assert_eq!(plan.random_ports, vec![(None, 8080, "tcp".into())]);
    // With DOCKER_HOST at Quayside's socket, Testcontainers binds that path instead.
    let quayside = json!({"Image": "testcontainers/ryuk:0.11.0", "HostConfig": {"Binds": ["/var/folders/x/T/quayside-501/docker.sock:/var/run/docker.sock"]}});
    let plan = create::plan(&quayside, None, None, &create::Dns::default()).unwrap();
    assert!(plan.docker_socket && !plan.flags.iter().any(|f| f.contains("docker.sock")), "{:?}", plan.flags);
}

#[test]
fn what_apple_cant_do_is_refused_with_the_reason() {
    for (body, why) in [
        (json!({"Image": "alpine", "HostConfig": {"Privileged": true}}), "privileged"),
        (json!({"Image": "alpine", "HostConfig": {"NetworkMode": "host"}}), "host network"),
        (json!({"Image": "alpine", "HostConfig": {"PidMode": "host"}}), "PidMode"),
        (json!({"Image": "alpine", "HostConfig": {"Devices": [{"PathOnHost": "/dev/fuse"}]}}), "devices"),
        (json!({"Image": "alpine"}), "isn't a name"),
    ] {
        let name = if why == "isn't a name" { Some("-bad") } else { None };
        let error = create::plan(&body, name, None, &create::Dns::default()).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn entrypoints_become_one_executable_and_its_arguments() {
    let plan = create::plan(&json!({"Image": "alpine", "Entrypoint": ["/bin/sh", "-c"], "Cmd": ["echo hi"]}), None, None, &create::Dns::default()).unwrap();
    assert!(flag_pairs(&plan.flags).contains(&("--entrypoint".into(), "/bin/sh".into())));
    assert_eq!(plan.tail, vec!["alpine", "-c", "echo hi"]);
    let reset = create::plan(&json!({"Image": "alpine", "Entrypoint": [""], "Cmd": ["ls", "-l"]}), None, None, &create::Dns::default()).unwrap();
    assert!(flag_pairs(&reset.flags).contains(&("--entrypoint".into(), "ls".into())));
    assert_eq!(reset.tail, vec!["alpine", "-l"]);
    // What was asked for comes back in inspect, rather than Apple's folded form.
    let label = reset.flags.iter().find(|f| f.starts_with(convert::LABEL_DOCKER)).unwrap();
    let mut c = first(fixture!("inspect.json"));
    c["configuration"]["labels"][convert::LABEL_DOCKER] = json!(label.split_once('=').unwrap().1);
    let inspect = convert::container_inspect(&c);
    assert_eq!((inspect["Config"]["Entrypoint"].clone(), inspect["Config"]["Cmd"].clone()), (json!([""]), json!(["ls", "-l"])));
    assert!(inspect["Config"]["Labels"].get(convert::LABEL_DOCKER).is_none());
}

#[test]
fn hosts_entries_point_host_gateway_at_this_mac() {
    let lines = create::hosts_lines(&["db:10.0.0.5".into(), "me:host-gateway".into()], Some("192.168.64.1"));
    assert_eq!(lines, ["192.168.64.1\thost.docker.internal", "10.0.0.5\tdb", "192.168.64.1\tme"]);
}

#[test]
fn streams_are_framed_and_headers_encoded_as_dockers() {
    assert_eq!(stream::frame(2, b"hi").as_ref(), [2, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']);
    for text in ["", "a", "ab", "abc", "{\"name\":\"hosts\"}"] {
        assert_eq!(stream::base64_decode(&stream::base64_encode(text.as_bytes())).unwrap(), text.as_bytes());
    }
    assert_eq!(stream::base64_encode(b"ab"), "YWI=");
    let auth = r#"{"username":"ana","password":"s3cret","serveraddress":"ghcr.io"}"#;
    let url_safe = stream::base64_encode(auth.as_bytes()).replace('+', "-").replace('/', "_").trim_end_matches('=').to_string();
    let mut headers = http::HeaderMap::new();
    headers.insert("X-Registry-Auth", url_safe.parse().unwrap());
    assert_eq!(stream::registry_auth(&headers), Some(("ana".into(), "s3cret".into(), "ghcr.io".into())));
    assert_eq!(super::registry_server("https://index.docker.io/v1/"), "docker.io");
}

#[test]
fn path_stats_carry_gos_file_modes() {
    let file = stream::path_stat("/etc/hosts", "174|81a4|1700000000|'/etc/hosts'");
    assert_eq!(file, json!({"name": "hosts", "size": 174, "mode": 0o644, "mtime": "2023-11-14T22:13:20Z", "linkTarget": ""}));
    let dir = stream::path_stat("/etc/", "4096|41ed|1700000000|'/etc'");
    assert_eq!((dir["name"].as_str(), dir["mode"].as_u64()), (Some("etc"), Some(0o755 | 1 << 31)));
    let link = stream::path_stat("/bin/sh", "7|a1ff|1700000000|'/bin/sh' -> '/bin/busybox'");
    assert_eq!((link["linkTarget"].as_str(), link["mode"].as_u64()), (Some("/bin/busybox"), Some(0o777 | 1 << 27)));
}

#[test]
fn only_apples_container_networks_reach_the_docker_api_for_containers() {
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    assert!(stream::in_subnet(ip("192.168.64.7"), "192.168.64.0/24"));
    assert!(stream::in_subnet(ip("::ffff:192.168.64.7"), "192.168.64.0/24"));
    assert!(!stream::in_subnet(ip("192.168.1.7"), "192.168.64.0/24"));
    assert!(!stream::in_subnet(ip("192.168.64.7"), "garbage"));
}

#[test]
fn listings_become_container_events() {
    let created = first(fixture!("inspect.json"));
    let up = running();
    let map = |c: Option<&Value>| c.map(|c| HashMap::from([("quayside-capture".to_string(), c.clone())])).unwrap_or_default();
    let actions = |before: Option<&Value>, now: Option<&Value>| stream::container_events(&map(before), &map(now)).iter().map(|e| e["Action"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(actions(None, Some(&created)), ["create"]);
    assert_eq!(actions(Some(&created), Some(&up)), ["start"]);
    assert_eq!(actions(Some(&up), Some(&up)), Vec::<String>::new());
    assert_eq!(actions(Some(&up), None), ["die", "destroy"]);
    let event = &stream::container_events(&map(None), &map(Some(&created)))[0];
    assert_eq!(event["Actor"]["Attributes"]["dev.quayside.test"], "1");
    let label = |l: &str| HashMap::from([("label".to_string(), vec![l.to_string()])]);
    assert!(stream::event_matches(event, &label("dev.quayside.test=1")));
    assert!(!stream::event_matches(event, &label("dev.quayside.test=2")));
}

#[test]
fn exec_and_build_options_become_apples() {
    let config = json!({"Cmd": ["sh", "-c", "echo $A"], "Env": ["A=1"], "User": "1000", "WorkingDir": "/app", "AttachStdin": true});
    assert_eq!(stream::exec_args("web", &config, true, false), ["exec", "--interactive", "--tty", "--env", "A=1", "--user", "1000", "--workdir", "/app", "web", "sh", "-c", "echo $A"]);
    let q = proxy::query(Some("buildargs=%7B%22V%22%3A%221%22%7D&target=final&nocache=1"));
    let args = stream::build_args(&q, &["shop/web:1".into()], std::path::Path::new("/ctx/Dockerfile"), std::path::Path::new("/ctx")).unwrap();
    let pairs = flag_pairs(&args);
    for pair in [("--tag", "shop/web:1"), ("--build-arg", "V=1"), ("--target", "final"), ("--file", "/ctx/Dockerfile")] {
        assert!(pairs.contains(&(pair.0.into(), pair.1.into())), "{pair:?} in {args:?}");
    }
    assert!(args.contains(&"--no-cache".to_string()));
    assert_eq!(args.last().map(String::as_str), Some("/ctx"));
    assert!(stream::build_args(&q, &["-bad".into()], std::path::Path::new("/d"), std::path::Path::new("/c")).is_err());
}

#[test]
fn top_reads_ps_columns() {
    let top = super::top_json("PID   USER     TIME  COMMAND\n    1 root      0:00 nginx: master process nginx -g daemon off;\n");
    assert_eq!(top["Titles"], json!(["PID", "USER", "TIME", "COMMAND"]));
    assert_eq!(top["Processes"][0], json!(["1", "root", "0:00", "nginx: master process nginx -g daemon off;"]));
}

// ───────────── Through the endpoint ─────────────

/// Answers like Apple's CLI with the recorded output, and remembers what it was asked.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<Vec<String>>>,
    input: Mutex<Vec<String>>,
    running: bool,
    /// Lists answer with text that isn't JSON, as a changed CLI might.
    garbled: bool,
}

#[async_trait::async_trait]
impl Cli for Fake {
    async fn run(&self, args: Vec<String>) -> EngineResult<String> {
        self.calls.lock().unwrap().push(args.clone());
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(match words.as_slice() {
            ["list", ..] if self.garbled => "ID  IMAGE  STATE\nweb nginx running\n".into(),
            ["list", ..] if self.running => Value::Array(vec![running()]).to_string(),
            ["list", ..] => fixture!("list-all.json").into(),
            ["image", "list", ..] => fixture!("image-inspect.json").into(),
            ["network", "list", ..] => fixture!("network-list.json").into(),
            ["volume", "list", ..] => fixture!("volume-list.json").into(),
            ["system", "status", ..] => fixture!("system-status.json").into(),
            ["create", ..] => "web\n".into(),
            _ => String::new(),
        })
    }

    async fn run_input(&self, args: Vec<String>, input: Bytes) -> EngineResult<String> {
        self.calls.lock().unwrap().push(args);
        self.input.lock().unwrap().push(String::from_utf8_lossy(&input).into_owned());
        Ok("Login Succeeded".into())
    }
}

impl Fake {
    fn called(&self, first: &[&str]) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().iter().filter(|c| c.iter().map(String::as_str).take(first.len()).eq(first.iter().copied())).cloned().collect()
    }
}

fn target(cli: Arc<Fake>) -> Arc<Target> {
    Arc::new(Target { kind: EngineKind::Apple, generation: 1, handler: Handler::Apple, cli, connect: Arc::new(NoDaemon), session: Default::default(), route: "test".into() })
}

async fn send(target: &Arc<Target>, method: Method, path: &str, body: Option<Value>) -> (StatusCode, http::HeaderMap, Bytes) {
    let (ours, theirs) = tokio::io::duplex(1 << 16);
    tokio::spawn(proxy::serve(theirs, Conn::new(Ok(target.clone()))));
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(ours)).await.unwrap();
    tokio::spawn(connection);
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "docker")
        .body(Full::new(body.map(|b| Bytes::from(b.to_string())).unwrap_or_default()))
        .unwrap();
    let response: Response<Incoming> = sender.send_request(request).await.unwrap();
    let (parts, body) = response.into_parts();
    (parts.status, parts.headers, body.collect().await.unwrap().to_bytes())
}

fn json_of(bytes: &Bytes) -> Value {
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn pings_and_versions_answer_as_docker_with_apples_version() {
    let t = target(Arc::default());
    let (status, headers, body) = send(&t, Method::GET, "/_ping", None).await;
    assert_eq!((status, headers["Api-Version"].to_str().unwrap(), body.as_ref()), (StatusCode::OK, "1.44", b"OK".as_ref()));
    let (_, _, body) = send(&t, Method::GET, "/v1.44/version", None).await;
    let version = json_of(&body);
    assert_eq!((version["Version"].as_str(), version["ApiVersion"].as_str()), (Some("1.8.0"), Some("1.44")));
    let (_, _, body) = send(&t, Method::GET, "/v1.44/info", None).await;
    assert_eq!(json_of(&body)["ServerVersion"], "1.8.0");
}

#[tokio::test]
async fn output_quayside_cant_read_is_an_error_not_an_empty_list() {
    let t = target(Arc::new(Fake { garbled: true, ..Default::default() }));
    let (status, _, body) = send(&t, Method::GET, "/v1.44/containers/json?all=1", None).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(json_of(&body)["message"].as_str().unwrap().contains("web nginx running"), "the output is quoted");
    assert_eq!(items("").unwrap(), Vec::<Value>::new(), "nothing printed is an empty list");
    assert_eq!(items(" [] \n").unwrap(), Vec::<Value>::new());
    assert!(items("\"just a string\"").is_err());
}

#[test]
fn a_created_container_has_a_one_word_id() {
    assert_eq!(created_id("web\n").as_deref(), Some("web"));
    assert_eq!(created_id("Pulling nginx\n\n3f2a9c\n").as_deref(), Some("3f2a9c"));
    assert_eq!(created_id(""), None);
    assert_eq!(created_id("Container created successfully\n"), None, "a sentence isn't an ID");
}

#[tokio::test]
async fn containers_are_found_by_id_or_unique_prefix() {
    let t = target(Arc::default());
    let (_, _, body) = send(&t, Method::GET, "/v1.44/containers/json?all=1", None).await;
    assert_eq!(json_of(&body)[0]["Names"], json!(["/quayside-capture"]));
    let (_, _, body) = send(&t, Method::GET, "/v1.44/containers/json", None).await;
    assert_eq!(json_of(&body), json!([]), "a stopped container is listed only with all");
    assert_eq!(send(&t, Method::GET, "/v1.44/containers/quayside/json", None).await.0, StatusCode::OK);
    assert_eq!(send(&t, Method::GET, "/v1.44/containers/nope/json", None).await.0, StatusCode::NOT_FOUND);
    let filtered = "/v1.44/containers/json?all=1&filters=%7B%22label%22%3A%5B%22dev.quayside.test%3D2%22%5D%7D";
    assert_eq!(json_of(&send(&t, Method::GET, filtered, None).await.2), json!([]));
}

#[tokio::test]
async fn creates_publish_free_ports_and_name_images_in_full() {
    let cli = Arc::new(Fake::default());
    let t = target(cli.clone());
    let body = json!({"Image": "alpine:3.21", "HostConfig": {"PortBindings": {"80/tcp": [{"HostPort": ""}]}}});
    let (status, _, response) = send(&t, Method::POST, "/v1.44/containers/create?name=web", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{}", String::from_utf8_lossy(&response));
    assert_eq!(json_of(&response)["Id"], "web");
    let create = cli.called(&["create"]).pop().unwrap();
    let publish = create.windows(2).find(|w| w[0] == "--publish").map(|w| w[1].clone()).unwrap();
    let port: u16 = publish.strip_suffix(":80/tcp").unwrap().parse().unwrap();
    assert!(port > 0);
    assert_eq!(create.iter().rev().find(|a| a.contains("alpine")).map(String::as_str), Some("docker.io/library/alpine:3.21"));

    let (status, _, response) = send(&t, Method::POST, "/v1.44/containers/create", Some(json!({"Image": "redis:8"}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json_of(&response)["message"], "No such image: redis:8");
}

#[tokio::test]
async fn running_containers_are_removed_only_when_forced() {
    let cli = Arc::new(Fake { running: true, ..Default::default() });
    let t = target(cli.clone());
    assert_eq!(send(&t, Method::DELETE, "/v1.44/containers/quayside-capture", None).await.0, StatusCode::CONFLICT);
    assert!(cli.called(&["delete"]).is_empty());
    assert_eq!(send(&t, Method::DELETE, "/v1.44/containers/quayside-capture?force=1", None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(cli.called(&["delete"]), [vec!["delete".to_string(), "--force".into(), "quayside-capture".into()]]);
}

#[tokio::test]
async fn networks_show_apples_default_as_bridge_and_keep_it() {
    let t = target(Arc::default());
    let (_, _, body) = send(&t, Method::GET, "/v1.44/networks", None).await;
    let names: Vec<String> = json_of(&body).as_array().unwrap().iter().map(|n| n["Name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["bridge", "quayside-capture"]);
    assert_eq!(send(&t, Method::GET, "/v1.44/networks/bridge", None).await.0, StatusCode::OK);
    assert_eq!(send(&t, Method::DELETE, "/v1.44/networks/bridge", None).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn networks_get_every_subnet_asked_for_and_say_what_apple_ignores() {
    let cli = Arc::new(Fake::default());
    let t = target(cli.clone());
    let ipam = json!({"Config": [
        {"Subnet": "10.42.0.0/24", "Gateway": "10.42.0.1", "IPRange": "10.42.0.128/25"},
        {"Subnet": "fd3c:9a1e:7f04::/64", "Gateway": "fd3c:9a1e:7f04::1"},
    ]});
    let (status, _, body) = send(&t, Method::POST, "/v1.44/networks/create", Some(json!({"Name": "dual", "EnableIPv6": true, "IPAM": ipam}))).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(json_of(&body)["Warning"], "Apple containers choose a network's gateway and IP range themselves, so the ones given were ignored.");
    let words: Vec<String> = ["network", "create", "--subnet", "10.42.0.0/24", "--subnet-v6", "fd3c:9a1e:7f04::/64", "dual"].map(String::from).into();
    assert_eq!(cli.called(&["network", "create"]), [words]);

    let (_, _, body) = send(&t, Method::POST, "/v1.44/networks/create", Some(json!({"Name": "plain", "IPAM": {"Config": [{"Subnet": "10.43.0.0/24"}]}}))).await;
    assert_eq!(json_of(&body)["Warning"], "");
}

#[tokio::test]
async fn volume_prunes_keep_named_volumes_unless_all_are_asked_for() {
    let cli = Arc::new(Fake::default());
    let t = target(cli.clone());
    let (_, _, body) = send(&t, Method::POST, "/v1.44/volumes/prune", None).await;
    assert_eq!(json_of(&body)["VolumesDeleted"], json!([]));
    assert!(cli.called(&["volume", "prune"]).is_empty());
    send(&t, Method::POST, "/v1.44/volumes/prune?filters=%7B%22all%22%3A%5B%22true%22%5D%7D", None).await;
    assert_eq!(cli.called(&["volume", "prune"]).len(), 1);
}

fn with_filters(path: &str, filters: Value) -> String {
    let encoded: String = filters.to_string().bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("{path}?filters={encoded}")
}

/// Testcontainers' Ryuk prunes by its session's label when the session ends. Apple's prune
/// commands take no filters, so running them would delete everything unused.
#[tokio::test]
async fn filtered_prunes_delete_only_what_matches() {
    let cli = Arc::new(Fake::default());
    let t = target(cli.clone());
    let session = json!(["org.testcontainers.sessionId=abc"]);
    for (path, filters) in [
        ("/v1.44/containers/prune", json!({"label": session})),
        ("/v1.44/networks/prune", json!({"label": session})),
        ("/v1.44/volumes/prune", json!({"label": session, "all": ["true"]})),
        ("/v1.44/images/prune", json!({"label": session, "dangling": ["false"]})),
    ] {
        let (status, _, body) = send(&t, Method::POST, &with_filters(path, filters), None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {}", String::from_utf8_lossy(&body));
    }
    let calls = cli.calls.lock().unwrap().clone();
    assert!(!calls.iter().any(|c| c.iter().any(|a| a == "prune") || c.iter().any(|a| a == "delete")), "nothing matched, so nothing went: {calls:?}");

    let (_, _, body) = send(&t, Method::POST, &with_filters("/v1.44/containers/prune", json!({"label": ["dev.quayside.test=1"]})), None).await;
    assert_eq!(json_of(&body)["ContainersDeleted"], json!(["quayside-capture"]));
    assert_eq!(cli.called(&["delete"]), [vec!["delete".to_string(), "quayside-capture".into()]]);
    let (_, _, body) = send(&t, Method::POST, &with_filters("/v1.44/containers/prune", json!({"label!": ["dev.quayside.test"]})), None).await;
    assert_eq!(json_of(&body)["ContainersDeleted"], json!([]));

    assert_eq!(send(&t, Method::POST, &with_filters("/v1.44/networks/prune", json!({"colour": ["red"]})), None).await.0, StatusCode::BAD_REQUEST);
}

#[test]
fn until_reads_times_and_durations() {
    let q = |f: Value| proxy::query(Some(&with_filters("", f)[1..]));
    let now = 1_000_000;
    let f = super::PruneFilter::parse(&q(json!({"until": ["10m"]})), &[], now).unwrap().unwrap();
    assert!(f.matches(&json!({}), now - 601) && !f.matches(&json!({}), now - 599));
    let f = super::PruneFilter::parse(&q(json!({"until": ["2026-01-01T00:00:00Z"]})), &[], now).unwrap().unwrap();
    assert!(f.matches(&json!({}), 1_767_225_599) && !f.matches(&json!({}), 1_767_225_600));
    assert!(super::PruneFilter::parse(&q(json!({"dangling": ["true"]})), &["dangling"], now).unwrap().is_none());
}

#[tokio::test]
async fn logins_pass_the_password_on_stdin() {
    let cli = Arc::new(Fake::default());
    let t = target(cli.clone());
    let (status, _, _) = send(&t, Method::POST, "/v1.44/auth", Some(json!({"username": "ana", "password": "s3cret", "serveraddress": "https://index.docker.io/v1/"}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cli.called(&["registry", "login"]), [vec!["registry", "login", "--username", "ana", "--password-stdin", "docker.io"].into_iter().map(String::from).collect::<Vec<_>>()]);
    assert_eq!(cli.input.lock().unwrap().as_slice(), ["s3cret"]);
}
