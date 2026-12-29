use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{
    git::testing::{fake_repo, temp},
    *,
};
use crate::engine::{compose::MountKind, model::EngineKind};

/// A shop with the parts a stack renames: a fixed container name and a sidecar that names it, a
/// network and a volume with names of their own, an external network, a port on 127.0.0.1, one with
/// no host port, and a value made from another service's port.
const SHOP: &str = r#"name: shop
services:
  web:
    image: nginx:1.29-alpine
    ports: ["3000:80", "9000"]
    depends_on: [api]
  api:
    image: shop/api
    container_name: shop-api
    ports: ["127.0.0.1:8080:8080"]
    environment:
      PUBLIC_URL: http://localhost:${QUAYSIDE_PORT_WEB:-3000}
    volumes: ["data:/data", "cache:/cache"]
    networks: [default, back]
  sidecar:
    image: envoyproxy/envoy:v1.33-latest
    network_mode: container:shop-api
  tool:
    image: busybox:1.37
    networks: [outside]
networks:
  back: { name: shop-back }
  outside: { external: true }
volumes:
  data: {}
  cache: { name: shop-cache }
"#;

struct Repo {
    root: PathBuf,
    data: PathBuf,
}

impl Repo {
    /// The shop on main, with worktrees feature-cart (on feature/cart) and fix-login (on fix/login).
    fn new(tag: &str, compose_text: &str) -> Repo {
        let root = temp(tag);
        let repo = fake_repo(&root, &[("feature-cart", "ref: refs/heads/feature/cart"), ("fix-login", "ref: refs/heads/fix/login")]);
        fs::write(repo.join("compose.yaml"), compose_text).unwrap();
        for tree in ["feature-cart", "fix-login"] {
            fs::write(root.join("wt").join(tree).join("compose.yaml"), compose_text).unwrap();
        }
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        Repo { root, data }
    }

    fn file(&self, tree: &str) -> PathBuf {
        if tree == "main" { self.root.join("shop").join("compose.yaml") } else { self.root.join("wt").join(tree).join("compose.yaml") }
    }

    fn place(&self, on: bool) -> Place {
        Place { data_dir: self.data.clone(), on, domains: false }
    }

    fn load(&self, tree: &str, on: bool) -> Project {
        compose::load_at(&self.file(tree), Some(&self.place(on))).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A variable `service`'s container gets.
fn env(p: &Project, service: &str, key: &str) -> Option<String> {
    let spec = crate::apps::run_spec(p, p.service(service)?).ok()?;
    spec.env.into_iter().find(|e| e.key == key).map(|e| e.value)
}

fn host_ports(p: &Project) -> Vec<u16> {
    p.stack.as_ref().map(|s| s.ports.iter().map(|m| m.host).collect()).unwrap_or_default()
}

#[test]
fn a_compose_file_in_a_worktree_runs_as_a_stack_of_its_own() {
    let repo = Repo::new("stack", SHOP);
    let p = repo.load("feature-cart", true);
    let stack = p.stack.clone().expect("a stack");
    assert_eq!(p.name, "shop-feature-cart");
    assert_eq!((stack.base.as_str(), stack.branch.as_str(), stack.repo_name.as_str()), ("shop", "feature/cart", "shop"));
    assert_eq!(Path::new(&stack.worktree), repo.root.join("wt").join("feature-cart"));

    // Its own networks and volumes, named ones included; an external network stays shared.
    let names = |list: Vec<(&str, &str)>| list.into_iter().map(|(k, n)| format!("{k}={n}")).collect::<Vec<_>>();
    assert_eq!(
        names(p.networks.iter().map(|n| (n.key.as_str(), n.name.as_str())).collect()),
        ["back=shop-feature-cart_back", "outside=outside", "default=shop-feature-cart_default"]
    );
    assert_eq!(names(p.volumes.iter().map(|v| (v.key.as_str(), v.name.as_str())).collect()), ["cache=shop-feature-cart_cache", "data=shop-feature-cart_data"]);
    let api = p.service("api").unwrap();
    assert!(api.mounts.iter().all(|m| m.kind == MountKind::Volume));
    assert_eq!(crate::apps::run_spec(&p, api).unwrap().volumes[0].source, "shop-feature-cart_data");

    // A fixed container name gets the branch, and the sidecar that shares its network follows it.
    assert_eq!(api.container_name.as_deref(), Some("shop-api-feature-cart"));
    assert_eq!(p.service("sidecar").unwrap().extras.network_mode.as_deref(), Some("container:shop-api-feature-cart"));
    assert_eq!(p.container_name(p.service("web").unwrap()), "shop-feature-cart-web-1");

    // Fixed host ports move to the stack's block on 127.0.0.1, keeping their last two digits; an
    // address the file gives stays, and a port with no host port is left to the engine.
    let web = p.service("web").unwrap();
    let block = ports::block_of(web.ports[0].host.unwrap()).expect("in the stacks' range");
    assert_eq!(web.ports[0].host, Some(ports::block_start(block)));
    assert_eq!(web.ports[0].host_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!((web.ports[1].host, web.ports[1].host_ip.as_deref()), (None, None));
    assert_eq!(api.ports[0].host, Some(ports::block_start(block) + 80));
    assert_eq!(api.ports[0].host_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(stack.ports.iter().map(|m| (m.service.as_str(), m.requested)).collect::<Vec<_>>(), [("web", 3000), ("api", 8080)]);

    // Every service hears where the others listen, and the file can use the same names.
    let web_port = web.ports[0].host.unwrap().to_string();
    for service in ["web", "api", "sidecar", "tool"] {
        assert_eq!(env(&p, service, "QUAYSIDE_PORT_WEB").as_deref(), Some(web_port.as_str()), "{service}");
        assert_eq!(env(&p, service, "QUAYSIDE_PORT_API_8080"), Some((ports::block_start(block) + 80).to_string()), "{service}");
    }
    assert_eq!(env(&p, "api", "PUBLIC_URL"), Some(format!("http://localhost:{web_port}")));
    // A port that moves changes what every service hears, so each one's config hash changes and
    // Apply Changes recreates it, not only the service whose port moved.
    let mut moved = p.clone();
    moved.stack.as_mut().unwrap().ports[1].host += 1;
    assert_ne!(p.config_hash(web), moved.config_hash(moved.service("web").unwrap()));
    let label = web.labels.iter().find(|(k, _)| k == apply::LABEL_WORKTREE).map(|(_, v)| v.as_str());
    assert_eq!(label.map(Path::new), Some(repo.root.join("wt").join("feature-cart").as_path()));
    assert!(!web.labels.iter().any(|(k, _)| k == apply::LABEL_DOMAIN), "names under .localhost wait for local domains");

    // The main checkout, and anything read before Quayside starts, are the file as written.
    let main = repo.load("main", true);
    assert_eq!((main.name.as_str(), main.stack.is_none()), ("shop", true));
    assert_eq!(main.service("web").unwrap().ports[0].host, Some(3000));
    assert_eq!(env(&main, "api", "PUBLIC_URL").as_deref(), Some("http://localhost:3000"));
    assert!(compose::load_at(&repo.file("feature-cart"), None).unwrap().stack.is_none());
}

#[test]
fn worktrees_never_share_a_name_or_a_port_and_keep_theirs() {
    let repo = Repo::new("pair", SHOP);
    let cart = repo.load("feature-cart", true);
    crate::apps::remember(&repo.data, EngineKind::Wslc, &cart);
    let login = repo.load("fix-login", true);
    crate::apps::remember(&repo.data, EngineKind::Docker, &login);
    assert_eq!(login.name, "shop-fix-login");
    let (a, b) = (host_ports(&cart), host_ports(&login));
    assert!(a.iter().all(|p| !b.contains(p)), "{a:?} and {b:?}");

    // Read again, on any engine, each keeps what it was given.
    assert_eq!(host_ports(&repo.load("feature-cart", true)), a);
    assert_eq!(host_ports(&repo.load("fix-login", true)), b);
    let records = recorded(&repo.data);
    assert_eq!(records.len(), 2);
    let cart_record = &records.iter().find(|r| r.name == "shop-feature-cart").unwrap().record;
    assert_eq!(cart_record.ports.iter().map(|p| p.host).collect::<Vec<_>>(), a);
    assert_eq!(cart_record.networks, ["shop-feature-cart_back", "shop-feature-cart_default"]);
    assert_eq!(cart_record.volumes, ["shop-feature-cart_cache", "shop-feature-cart_data"]);
}

#[test]
fn turning_the_flag_off_makes_no_new_stacks_and_keeps_the_ones_there_are() {
    let repo = Repo::new("off", SHOP);
    assert!(repo.load("feature-cart", false).stack.is_none(), "off, a worktree's file is read as written");
    let cart = repo.load("feature-cart", true);
    crate::apps::remember(&repo.data, EngineKind::Wslc, &cart);
    let again = repo.load("feature-cart", false);
    assert_eq!((again.name.as_str(), host_ports(&again)), (cart.name.as_str(), host_ports(&cart)), "a stack it already made keeps its name and ports");
    assert!(repo.load("fix-login", false).stack.is_none());
}

#[test]
fn a_stack_keeps_the_name_it_was_made_with_when_its_branch_changes() {
    let repo = Repo::new("rename", SHOP);
    let cart = repo.load("feature-cart", true);
    crate::apps::remember(&repo.data, EngineKind::Wslc, &cart);
    fs::write(repo.root.join("shop").join(".git").join("worktrees").join("feature-cart").join("HEAD"), "ref: refs/heads/feature/basket\n").unwrap();
    let moved = repo.load("feature-cart", true);
    assert_eq!(moved.name, "shop-feature-cart");
    assert_eq!(moved.service("api").unwrap().container_name.as_deref(), Some("shop-api-feature-cart"));
    assert_eq!(moved.stack.as_ref().unwrap().branch, "feature/basket", "and shows the branch it's on now");
    assert_eq!(host_ports(&moved), host_ports(&cart));
}

#[test]
fn a_file_without_a_name_takes_the_repositorys() {
    let repo = Repo::new("unnamed", "services:\n  web:\n    image: nginx:1.29-alpine\n    ports: [\"8080:80\"]\n");
    // Compose names it after its folder, which differs in every worktree.
    assert_eq!(compose::load_at(&repo.file("feature-cart"), None).unwrap().name, "feature-cart");
    let p = repo.load("feature-cart", true);
    assert_eq!((p.name.as_str(), p.stack.as_ref().unwrap().base.as_str()), ("shop-feature-cart", "shop"));
}

#[test]
fn detached_worktrees_and_odd_branches_make_plain_names() {
    assert_eq!(slug("feature/Cart_v2"), "feature-cart-v2");
    assert_eq!(slug("--x--"), "x");
    assert_eq!(slug("ünïcode/ブランチ"), "n-code");
    assert_eq!(slug("///"), "worktree");
    assert_eq!(slug(&"a".repeat(60)).len(), 40);
    let root = temp("detached");
    fake_repo(&root, &[("pr-12", "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b")]);
    fs::write(root.join("wt").join("pr-12").join("compose.yaml"), SHOP).unwrap();
    let place = Place { data_dir: root.join("data"), on: true, domains: false };
    let p = compose::load_at(&root.join("wt").join("pr-12").join("compose.yaml"), Some(&place)).unwrap();
    assert_eq!((p.name.as_str(), p.stack.as_ref().unwrap().branch.as_str()), ("shop-pr-12", "pr-12"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn local_domains_names_each_service() {
    let repo = Repo::new("domains", SHOP);
    let place = Place { domains: true, ..repo.place(true) };
    let p = compose::load_at(&repo.file("feature-cart"), Some(&place)).unwrap();
    let domains: Vec<(&str, &str)> = p.stack.as_ref().unwrap().domains.iter().map(|d| (d.service.as_str(), d.name.as_str())).collect();
    assert_eq!(domains, [("web", "web.feature-cart.shop.localhost"), ("api", "api.feature-cart.shop.localhost")]);
    let label = p.service("web").unwrap().labels.iter().find(|(k, _)| k == apply::LABEL_DOMAIN).map(|(_, v)| v.as_str());
    assert_eq!(label, Some("web.feature-cart.shop.localhost"));
    assert!(!p.service("tool").unwrap().labels.iter().any(|(k, _)| k == apply::LABEL_DOMAIN), "a service with no published port has no name");
}

#[test]
fn the_override_tells_docker_compose_the_same_thing() {
    let repo = Repo::new("override", SHOP);
    let p = repo.load("feature-cart", true);
    let block = ports::block_start(ports::block_of(host_ports(&p)[0]).unwrap());
    let (web, api) = (block, block + 80);
    let worktree = repo.root.join("wt").join("feature-cart").to_string_lossy().into_owned();
    let w = worktree.replace('\\', "\\\\");
    let vars = format!(
        "    environment:\n      QUAYSIDE_PORT_API: \"{api}\"\n      QUAYSIDE_PORT_API_8080: \"{api}\"\n      QUAYSIDE_PORT_WEB: \"{web}\"\n      QUAYSIDE_PORT_WEB_80: \"{web}\"\n    labels:\n      dev.quayside.worktree: \"{w}\"\n"
    );
    let expected = format!(
        "# Quayside's stack for the worktree feature/cart of shop ({worktree}).\n\
         # Merge it after the app's own compose files. !override needs Docker Compose 2.24 or later.\n\
         name: \"shop-feature-cart\"\n\
         services:\n  web:\n    ports: !override\n      - \"127.0.0.1:{web}:80\"\n      - \"9000\"\n{vars}\
         \x20 api:\n    container_name: \"shop-api-feature-cart\"\n    ports: !override\n      - \"127.0.0.1:{api}:8080\"\n{vars}\
         \x20 sidecar:\n    network_mode: \"container:shop-api-feature-cart\"\n{vars}\
         \x20 tool:\n{vars}\
         networks:\n  back:\n    name: \"shop-feature-cart_back\"\n  default:\n    name: \"shop-feature-cart_default\"\n\
         volumes:\n  cache:\n    name: \"shop-feature-cart_cache\"\n  data:\n    name: \"shop-feature-cart_data\"\n"
    );
    let text = apply::override_yaml(&p).unwrap();
    assert_eq!(text, expected);
    // It's YAML: read back with the tag taken off, it names the stack as the in-memory one does.
    let doc: oneyaml::Value = oneyaml::from_str_with(&text.replace(" !override", ""), &oneyaml::Compat::serde_yaml()).unwrap();
    let oneyaml::Value::Mapping(map) = doc else { panic!("a mapping") };
    assert_eq!(map.get(&oneyaml::Value::String("name".into())).and_then(|v| v.as_str()), Some("shop-feature-cart"));
    assert!(apply::override_yaml(&repo.load("main", true)).is_none(), "the main checkout isn't a stack");

    let command = apply::compose_command(&p, r"C:\Users\Ana Lee\.quayside\stacks\shop-feature-cart.yaml");
    assert_eq!(command, format!(r#"docker compose -p shop-feature-cart -f {} -f "C:\Users\Ana Lee\.quayside\stacks\shop-feature-cart.yaml" up -d"#, p.file));
}

#[test]
fn a_variable_the_file_sets_keeps_its_value() {
    let repo = Repo::new("own-var", &SHOP.replace("    image: busybox:1.37\n", "    image: busybox:1.37\n    environment: { QUAYSIDE_PORT_WEB: \"8000\" }\n"));
    let p = repo.load("feature-cart", true);
    assert_eq!(env(&p, "tool", "QUAYSIDE_PORT_WEB").as_deref(), Some("8000"));
    assert_eq!(env(&p, "web", "QUAYSIDE_PORT_WEB"), Some(host_ports(&p)[0].to_string()));
    let text = apply::override_yaml(&p).unwrap();
    let tool = &text[text.find("  tool:").unwrap()..text.find("networks:").unwrap()];
    assert!(tool.contains("QUAYSIDE_PORT_API:") && !tool.contains("QUAYSIDE_PORT_WEB:"), "docker compose keeps the file's value too: {tool}");
}

#[test]
fn port_variables_name_every_port() {
    let map = |service: &str, container: u16, protocol: &str, nth: u16, host: u16| ports::PortMap {
        service: service.into(),
        container,
        protocol: protocol.into(),
        nth,
        requested: container,
        host,
    };
    let vars = apply::port_vars(&[
        map("web-ui", 443, "tcp", 0, 41_043),
        map("web-ui", 80, "tcp", 0, 41_080),
        map("web-ui", 80, "tcp", 1, 41_081),
        map("dns", 53, "udp", 0, 41_053),
    ]);
    let keys: Vec<String> = vars.iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert_eq!(
        keys,
        [
            "QUAYSIDE_PORT_DNS=41053",
            "QUAYSIDE_PORT_DNS_53_UDP=41053",
            "QUAYSIDE_PORT_WEB_UI=41043",
            "QUAYSIDE_PORT_WEB_UI_443=41043",
            "QUAYSIDE_PORT_WEB_UI_80=41080"
        ],
        "the first port a service lists is its own; a second publish of the same port gets no name of its own"
    );
}

#[test]
fn a_stack_whose_worktree_is_gone_is_shown_from_its_record() {
    // Paths as this platform writes them, under a folder that isn't there.
    let src = std::env::temp_dir().join(format!("quayside-stacks-gone-{}", std::process::id()));
    let (repo, worktree) = (src.join("shop").to_string_lossy().into_owned(), src.join("shop-wt").join("gone").to_string_lossy().into_owned());
    let record = StackRecord {
        repo: repo.clone(),
        worktree: worktree.clone(),
        branch: "feature/gone".into(),
        base: "shop".into(),
        ports: Vec::new(),
        networks: vec!["shop-feature-gone_default".into()],
        volumes: vec!["shop-feature-gone_data".into()],
    };
    let stack = Stack::recorded(&record);
    assert!(stack.missing);
    assert_eq!((stack.repo_name.as_str(), stack.branch.as_str()), ("shop", "feature/gone"));
    let checkout = CheckoutView::of_stack(&stack);
    assert_eq!((checkout.repo_name.as_str(), checkout.worktree.as_deref()), ("shop", Some(worktree.as_str())));
    assert_eq!(checkout.repo_key, path_key(&repo));
    if cfg!(windows) {
        let windows = CheckoutView::of_stack(&Stack::recorded(&StackRecord { repo: r"C:\src\shop".into(), ..record }));
        assert_eq!(windows.repo_key, "c:/src/shop");
        assert!(same_path(r"C:\SRC\Shop\compose.yaml", "c:/src/shop/compose.yaml"));
    }
}

/// apps.json as Quayside 0.12.0 writes it, with a stack beside a plain app, still reads.
#[test]
fn reads_the_stacks_0_12_0_kept() {
    let dir = crate::persist::fixtures::state_dir(&[("v0.12.0/apps.json", "apps.json")]);
    let stacks = recorded(&dir);
    crate::persist::fixtures::assert_none_quarantined(&dir);
    assert_eq!(stacks.len(), 1);
    let s = &stacks[0];
    assert_eq!((s.engine, s.name.as_str(), s.record.branch.as_str()), (EngineKind::Wslc, "shop-feature-cart", "feature/cart"));
    assert_eq!(s.record.ports.iter().map(|p| (p.service.as_str(), p.requested, p.host)).collect::<Vec<_>>(), [("web", 8080, 43_080), ("api", 3000, 43_000)]);
    assert_eq!(s.record.volumes, ["shop-feature-cart_pgdata", "shop-feature-cart_redis-data"]);
    let _ = fs::remove_dir_all(&dir);
}
