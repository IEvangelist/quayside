//! Two git worktrees of `samples/shop` side by side on one engine: each runs as its own stack, with
//! its own name, ports, network and volume, and serves its own worktree's files; a port another
//! program holds moves before its stack starts, and only that one. The repository and worktrees are
//! made with git in a temp folder, and the stacks, their volumes and the worktrees are removed
//! afterwards, even when the test fails.
//!
//! ```text
//! cargo test --lib -- --ignored stacks::live --test-threads=1
//! ```

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use tokio_util::sync::CancellationToken;

use super::{Place, settle_at};
use crate::{
    engine::{Backend, compose, compose::Project},
    live::{ensure_image, http_get, on_every_engine, temp_dir},
};

on_every_engine!(two_worktrees_of_the_shop_run_side_by_side);

const BUSYBOX: &str = "busybox:1.37";

/// Runs git in `dir` with an identity of its own, so the user's settings and prompts stay out of it.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "user.name=Quayside live test", "-c", "user.email=live@quayside.invalid", "-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr)))
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy(&entry.path(), &target) } else { std::fs::copy(entry.path(), target).map(drop).unwrap() }
    }
}

/// The repository with the shop committed on main and a worktree on each of `branches`. The shop is
/// named `app`, as the shop's own name is one a real app may have.
fn repository(root: &Path, app: &str, branches: &[&str]) -> Result<Vec<PathBuf>, String> {
    let repo = root.join("shop");
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("shop"), &repo);
    let file = repo.join("compose.yaml");
    let text: String = std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(|line| if line.starts_with("name:") { format!("name: {app}\n") } else { format!("{line}\n") })
        .collect();
    std::fs::write(&file, text).unwrap();
    git(&repo, &["init", "-q"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "The shop"])?;
    let mut trees = Vec::new();
    for branch in branches {
        let tree = root.join(format!("wt-{branch}"));
        git(&repo, &["worktree", "add", "-q", "-b", branch, &tree.to_string_lossy()])?;
        // Each worktree's page says which one it is.
        std::fs::write(tree.join("web").join("index.html"), format!("<h1>{branch}</h1><p>__API_URL__</p><p>__WEB_PORT__</p>\n")).unwrap();
        trees.push(tree);
    }
    Ok(trees)
}

fn port_of(p: &Project, service: &str) -> u16 {
    p.stack.as_ref().and_then(|s| s.ports.iter().find(|m| m.service == service)).map(|m| m.host).unwrap_or_else(|| panic!("{service} has a port in {}", p.name))
}

async fn two_worktrees_of_the_shop_run_side_by_side(b: Backend) {
    let root = temp_dir(&format!("stacks-{:?}", b.kind).to_lowercase());
    let trees = match repository(&root, &crate::live::name(), &["feature-a", "feature-b"]) {
        Ok(trees) => trees,
        Err(e) if std::env::var_os("QUAYSIDE_LIVE_STRICT").is_none() => {
            eprintln!("skipped: {e}");
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let data = root.join("data");
    let place = Place { data_dir: data.clone(), on: true, domains: false };
    let load = |tree: &Path| compose::load_at(&tree.join("compose.yaml"), Some(&place)).unwrap();
    // Opened one after the other, as the Apps page opens them: each is kept as it's opened.
    let a = load(&trees[0]);
    crate::apps::remember(&data, b.kind, &a);
    let second = load(&trees[1]);
    crate::apps::remember(&data, b.kind, &second);

    let test = {
        let (b, a, second, place, data) = (b.clone(), a.clone(), second.clone(), place.clone(), data.clone());
        tokio::spawn(crate::live::current().scope(async move { side_by_side(&b, &place, &data, a, second).await }))
    };
    let outcome = test.await;

    // Whatever happened: the stacks, their volumes and the worktrees go.
    let token = CancellationToken::new();
    let mut quiet = |_: String| {};
    for p in [&a, &second] {
        let _ = crate::apps::down(&b, &p.name, Some(p), true, &token, &mut quiet).await;
    }
    for tree in &trees {
        let _ = git(&root.join("shop"), &["worktree", "remove", "--force", &tree.to_string_lossy()]);
    }
    let _ = std::fs::remove_dir_all(&root);
    if let Err(e) = outcome {
        std::panic::resume_unwind(e.into_panic());
    }
}

async fn side_by_side(b: &Backend, place: &Place, data: &Path, a: Project, second: Project) {
    ensure_image(b, BUSYBOX).await;
    let token = CancellationToken::new();
    let mut log = |line: String| eprintln!("  {line}");
    let app = crate::live::name();
    assert_eq!((a.name.clone(), second.name.clone()), (format!("{app}-feature-a"), format!("{app}-feature-b")));
    let (a_ports, b_ports): (Vec<u16>, Vec<u16>) =
        (a.stack.as_ref().unwrap().ports.iter().map(|p| p.host).collect(), second.stack.as_ref().unwrap().ports.iter().map(|p| p.host).collect());
    assert!(a_ports.iter().all(|p| !b_ports.contains(p)), "two worktrees never share a port: {a_ports:?} {b_ports:?}");

    for p in [&a, &second] {
        let _ = crate::apps::down(b, &p.name, Some(p), true, &token, &mut log).await;
    }
    let a = settle_at(place, b, &a, &mut log).await.unwrap().unwrap_or(a);
    crate::apps::up(b, &a, false, &token, &mut log).await.unwrap();

    // Another program holds the second stack's web port, so web moves before it starts; api stays.
    let (web_before, api_before) = (port_of(&second, "web"), port_of(&second, "api"));
    let squatter = std::net::TcpListener::bind(("127.0.0.1", web_before)).expect("the port the second stack was given is free");
    let moved = settle_at(place, b, &second, &mut log).await.unwrap().expect("web's port moves");
    drop(squatter);
    let web_after = port_of(&moved, "web");
    assert_ne!(web_after, web_before);
    assert_eq!(port_of(&moved, "api"), api_before, "only the taken port moves");
    let kept = super::recorded(data).into_iter().find(|r| r.name == moved.name).unwrap();
    assert!(kept.record.ports.iter().any(|p| p.service == "web" && p.host == web_after), "the move is kept in apps.json");
    crate::apps::up(b, &moved, false, &token, &mut log).await.unwrap();

    // Each answers on its own port with its own worktree's page, which names its own API's port, from
    // the file as Quayside read it, and its own port, from the container's QUAYSIDE_PORT_WEB.
    for (p, branch) in [(&a, "feature-a"), (&moved, "feature-b")] {
        let (status, body) = http_get(&format!("http://127.0.0.1:{}/", port_of(p, "web")), Duration::from_secs(60)).await;
        assert_eq!(status, 200, "{}: {body}", p.name);
        assert!(body.contains(&format!("<h1>{branch}</h1>")), "{} serves its worktree's page: {body}", p.name);
        assert!(body.contains(&format!("http://localhost:{}", port_of(p, "api"))), "{} names its own API: {body}", p.name);
        assert!(body.contains(&format!("<p>{}</p>", port_of(p, "web"))), "{}'s container hears its own port: {body}", p.name);
        let (status, health) = http_get(&format!("http://127.0.0.1:{}/health", port_of(p, "api")), Duration::from_secs(60)).await;
        assert_eq!((status, health.trim()), (200, "{\"ok\":true}"), "{}", p.name);
    }
    let volumes: Vec<String> = b.volumes().await.unwrap().into_iter().map(|v| v.name).collect();
    for name in [format!("{app}-feature-a_data"), format!("{app}-feature-b_data")] {
        assert!(volumes.contains(&name), "{name} in {volumes:?}");
    }
}
