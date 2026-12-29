//! The commands that give every feature its `quayside` command (docs/specs/w5-cli-sweep.md), each
//! against a stand-in for the app on a real pipe: what it asks Quayside for, what it prints, when
//! it asks first, and the exit code.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use serde_json::{Value, json};

use super::{Fake, nobody, run};
use crate::{
    cli::{Ctx, Failure, protocol, run_with, server::serve_one},
    mcp::pipe,
};

fn calls(app: &Fake, method: &str) -> usize {
    app.methods().iter().filter(|m| *m == method).count()
}

fn shop() -> Value {
    json!({
        "name": "shop", "provider": "compose", "file": "C:\\src\\shop\\compose.yaml", "dir": "C:\\src\\shop", "missing": false,
        "status": { "phase": "partial", "longRunning": 3, "longRunningUp": 2, "inits": 0, "initsDone": 0, "detail": null },
        "workloads": [
            { "name": "web", "replicas": 1, "containers": [{ "name": "web", "role": "main", "containerName": "shop-web-1" }] },
            { "name": "db", "replicas": 1, "containers": [{ "name": "db", "role": "main", "containerName": "shop-db-1" }] },
            { "name": "cache", "replicas": 1, "containers": [{ "name": "cache", "role": "main", "containerName": null }] },
        ],
        "endpoints": [{ "workload": "web", "hostIp": "0.0.0.0", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" }],
        "networks": [], "volumes": [], "edges": [], "running": 2, "openedMs": null, "watch": {},
    })
}

fn apps_app(tag: &str, problems: bool) -> Fake {
    Fake::start(tag, move |method, params, notes| match method {
        "apps.list" => Ok(json!([shop(), { "name": "wiki", "file": null, "status": { "phase": "stopped" }, "workloads": [], "endpoints": [] }])),
        "apps.plan" => {
            let findings = if problems && params["action"] == "up" {
                json!([{ "id": "port", "kind": "port", "severity": "problem", "containers": ["web"], "title": "Port 8080 is taken", "detail": "node.exe (PID 4120) listens on it.", "fix": "Stop it, or publish web on another port.", "snippet": null }])
            } else {
                json!([])
            };
            Ok(json!({ "app": shop(), "findings": findings }))
        }
        "apps.run" => {
            notes.send(json!({ "line": "web | started" }));
            notes.send(json!({ "line": "db | started" }));
            Ok(json!({ "app": params["name"], "action": params["action"], "removeVolumes": params["removeVolumes"] }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn apps_list_each_app_with_its_state_ports_and_compose_file() {
    let app = apps_app("sweep-apps", false);
    let (code, out, _) = run(&app, "apps", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("NAME") && lines[0].contains("STATE") && lines[0].ends_with("COMPOSE FILE"), "{out}");
    assert!(lines[1].starts_with("shop") && lines[1].contains("2 of 3 running") && lines[1].contains("localhost:8080->80/tcp"), "{out}");
    assert!(lines[2].starts_with("wiki") && lines[2].contains("stopped"), "{out}");
    let (_, out, _) = run(&app, "apps list --json", "");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()[0]["name"], "shop");
}

#[test]
fn apps_up_checks_first_and_asks_when_the_check_finds_a_problem() {
    let app = apps_app("sweep-apps-up", true);
    let (code, _, err) = run(&app, "apps up shop", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("Port 8080 is taken\n  node.exe (PID 4120) listens on it.\n  Stop it, or publish web on another port."), "{err}");
    assert!(err.contains("shop has 1 problem to fix first. Start it anyway? [y/N] Error: shop wasn't started."), "{err}");
    assert_eq!(calls(&app, "apps.run"), 0, "nothing starts until yes");
    assert_eq!(app.params("apps.plan"), json!({ "action": "up", "name": "shop", "file": null }));
    let (code, out, err) = run(&app, "apps up shop", "y\n");
    assert_eq!((code, out.as_str()), (0, "Started shop.\n"), "{err}");
    assert!(err.ends_with("Start it anyway? [y/N] web | started\ndb | started\n"), "{err}");
    let ran = app.calls.lock().unwrap().iter().rev().find(|(m, _)| m == "apps.run").map(|(_, p)| p.clone()).unwrap();
    assert_eq!(ran, json!({ "action": "up", "name": "shop", "file": "C:\\src\\shop\\compose.yaml", "removeVolumes": false }));
    let (code, _, err) = run(&app, "apps up shop", "");
    assert_eq!(code, 2, "a script needs --yes to start past a problem: {err}");
    let (code, out, _) = run(&app, "apps up shop --yes --json", "");
    assert_eq!((code, serde_json::from_str::<Value>(&out).unwrap()["action"].as_str()), (0, Some("up")));
}

#[test]
fn apps_up_reads_a_folder_as_its_compose_file() {
    let dir = std::env::temp_dir().join(format!("quayside-cli-sweep-apps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("compose.yaml"), "services:\n  web:\n    image: nginx\n").unwrap();
    let app = apps_app("sweep-apps-folder", false);
    let (code, _, err) = run(&app, &format!("apps up {}", dir.display()), "");
    assert_eq!(code, 0, "{err}");
    let file = app.params("apps.plan")["file"].as_str().unwrap().to_string();
    assert!(std::path::Path::new(&file).is_absolute() && file.ends_with("compose.yaml"), "the app gets the compose file whole: {file}");
    let (code, _, err) = run(&app, "apps up ./quayside-no-such-folder", "");
    assert_eq!(code, 5, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apps_down_says_what_goes_asks_and_a_script_needs_yes() {
    let app = apps_app("sweep-apps-down", false);
    let (code, _, err) = run(&app, "apps down shop --volumes", "n\n");
    assert_eq!(code, 7);
    assert!(err.starts_with("Removing shop deletes its containers (shop-web-1, shop-db-1), networks and volumes, including any data"), "{err}");
    assert!(err.contains("Remove shop and its data? [y/N] Error: Nothing was removed."), "{err}");
    let (code, _, err) = run(&app, "apps down shop", "");
    assert_eq!(code, 2);
    assert!(err.contains("Add --yes to go ahead without one."), "{err}");
    assert_eq!(calls(&app, "apps.run"), 0);
    let (code, out, _) = run(&app, "apps down shop --volumes --yes", "");
    assert_eq!((code, out.as_str()), (0, "Removed shop and its volumes.\n"));
    assert_eq!(app.params("apps.run")["removeVolumes"], true);
    for (verb, done) in [("start", "Started"), ("stop", "Stopped"), ("restart", "Restarted")] {
        let (code, out, _) = run(&app, &format!("apps {verb} shop"), "");
        assert_eq!((code, out), (0, format!("{done} shop.\n")), "{verb} runs without asking");
    }
}

fn container_app(tag: &str) -> Fake {
    Fake::start(tag, |method, params, notes| match method {
        "container.rename" => Ok(json!({ "id": "4f2a9c01d3e5", "was": "shop-web-1", "name": params["name"], "app": "shop" })),
        "container.duplicatePlan" => Ok(json!({
            "id": "9e8d7c6b5a49", "source": "db", "image": "postgres:17", "name": "db-2", "running": true, "app": null,
            "ports": [{ "containerPort": 5432, "protocol": "tcp", "hostIp": null, "hostPort": 5432, "suggested": 5433 }],
            "mounts": [{ "kind": "volume", "source": "pgdata", "target": "/var/lib/postgresql/data", "readOnly": false, "newName": "pgdata-2" }],
            "networks": ["bridge"], "kept": [], "leftOut": [],
        })),
        "container.duplicate" => {
            notes.send(json!({ "line": "Copying pgdata into pgdata-2" }));
            Ok(json!({ "container": "db", "copy": params["request"]["name"], "id": "77aa" }))
        }
        "container.commit" => {
            notes.send(json!({ "line": "sha256:5f1e" }));
            Ok(json!({ "container": "web", "image": params["spec"]["reference"], "id": "sha256:5f1e2d3c4b5a69788796a5b4c3d2e1f0" }))
        }
        "container.export" => {
            notes.send(json!({ "progress": { "bytes": 1_048_576, "total": 4_194_304 } }));
            Ok(json!({ "container": "web", "path": params["path"], "bytes": 4_200_000 }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn a_container_is_renamed_and_its_app_noted() {
    let app = container_app("sweep-rename");
    let (code, out, err) = run(&app, "container rename web shop-web-old", "");
    assert_eq!((code, out.as_str()), (0, "Renamed shop-web-1 to shop-web-old.\n"));
    assert_eq!(err, "shop finds it by name, so starting shop again makes another shop-web-1.\n");
    assert_eq!(app.params("container.rename"), json!({ "container": "web", "name": "shop-web-old" }));
    let (code, _, err) = run(&app, "container rename web -- -bad", "");
    assert_eq!(code, 2, "{err}");
    assert_eq!(calls(&app, "container.rename"), 1, "a name the engines refuse is refused first");
}

#[test]
fn a_duplicate_says_what_the_copy_gets_and_asks() {
    let app = container_app("sweep-duplicate");
    let (code, _, err) = run(&app, "container duplicate db", "n\n");
    assert_eq!(code, 7);
    assert!(
        err.starts_with("Duplicating db as db-2, from postgres:17. It starts once it's made.\nPorts: 5433 -> 5432/tcp\nVolume pgdata at /var/lib/postgresql/data, shared with db\n"),
        "{err}"
    );
    assert_eq!(calls(&app, "container.duplicate"), 0);
    let (code, out, err) = run(&app, "container duplicate db --name db-test --volumes copy --no-start --yes", "");
    assert_eq!((code, out.as_str()), (0, "Duplicated db as db-test.\n"), "{err}");
    assert!(err.contains("Volume pgdata-2, a copy of pgdata, at /var/lib/postgresql/data") && err.ends_with("Copying pgdata into pgdata-2\n"), "{err}");
    let sent = app.params("container.duplicate");
    assert_eq!(sent["container"], "9e8d7c6b5a49", "the copy is made of the container the plan read");
    assert_eq!(sent["request"]["volumes"][0], json!({ "target": "/var/lib/postgresql/data", "mode": "copy", "name": "pgdata-2" }));
    assert_eq!((sent["request"]["start"].as_bool(), sent["request"]["ports"][0]["hostPort"].as_u64()), (Some(false), Some(5433)));
}

#[test]
fn a_commit_names_the_image_it_made() {
    let app = container_app("sweep-commit");
    let (code, out, err) = run(&app, "container commit web web:debug -m curl-added --no-pause", "");
    assert_eq!((code, out.as_str()), (0, "Committed web to web:debug (5f1e2d3c4b5a).\n"), "{err}");
    assert_eq!(app.params("container.commit")["spec"], json!({ "reference": "web:debug", "message": "curl-added", "author": null, "pause": false }));
    let (code, _, err) = run(&app, "container commit web Web:Debug", "");
    assert_eq!(code, 2);
    assert!(err.contains("Image names are lowercase"), "{err}");
    assert_eq!(calls(&app, "container.commit"), 1);
}

#[test]
fn an_export_asks_before_it_replaces_a_file() {
    let dir = std::env::temp_dir().join(format!("quayside-cli-sweep-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("web.tar");
    let app = container_app("sweep-export");
    let (code, out, err) = run(&app, &format!("container export web {}", file.display()), "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, format!("Exported web to {} (4.0 MB).\n", file.display()));
    assert_eq!(app.params("container.export")["path"], file.display().to_string());
    std::fs::write(&file, b"old").unwrap();
    let (code, _, err) = run(&app, &format!("container export web {}", file.display()), "n\n");
    assert_eq!(code, 7);
    assert!(err.contains("is there already. Exporting replaces it.") && err.contains("Error: Nothing was exported."), "{err}");
    assert_eq!(calls(&app, "container.export"), 1);
    let (code, _, _) = run(&app, &format!("container export web {} --yes", file.display()), "");
    assert_eq!(code, 0);
    let (code, _, err) = run(&app, &format!("container export web {}", dir.join("web.zip").display()), "");
    assert_eq!(code, 2, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn debug_options(recommended: &str) -> Value {
    json!({
        "id": "f00dfeed1234", "name": "rates", "running": true, "recommended": recommended, "copyBytes": 1_214_736, "copyDir": "/.quayside-debug",
        "ways": [{ "strategy": "toolbox", "support": "available", "engines": [] }, { "strategy": "copy", "support": "available", "engines": [] }],
    })
}

/// A program that exits with code 3, wherever the tests run.
fn exits_3() -> (&'static str, Vec<&'static str>) {
    if cfg!(windows) { ("cmd.exe", vec!["/c", "exit", "3"]) } else { ("sh", vec!["-c", "exit 3"]) }
}

#[test]
fn a_debug_shell_needs_a_terminal_and_asks_before_copying_into_the_container() {
    let app = Fake::start("sweep-debug", |method, _, _| match method {
        "debug.options" => Ok(debug_options("copy")),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, _, err) = run(&app, "debug rates", "");
    assert_eq!(code, 2);
    assert!(err.contains("A debug shell needs a terminal to type in."), "{err}");
    assert!(app.methods().is_empty(), "nothing was asked without a terminal");
    let (code, _, err) = run(&app, "debug rates", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.starts_with("Quayside copies BusyBox 1.37.0 (1.2 MB) into rates at /.quayside-debug"), "{err}");
    assert!(err.contains("Copy BusyBox into rates? [y/N] Error: Nothing was copied."), "{err}");
    let (code, _, err) = run(&app, "debug rates --way copy --netshoot", "y\n");
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_debug_shell_runs_here_and_hanging_up_after_it_lets_quayside_clean_up() {
    let address = pipe::test_address("sweep-debug-shell");
    let cleaned = Arc::new(AtomicBool::new(false));
    let seen = cleaned.clone();
    let (ready, listening) = std::sync::mpsc::channel();
    let at = address.clone();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        runtime.block_on(async move {
            let mut listener = pipe::Listener::bind_named(&at).await.unwrap();
            ready.send(()).unwrap();
            loop {
                let Ok(Some(stream)) = listener.accept().await else { continue };
                let seen = seen.clone();
                tokio::spawn(async move {
                    serve_one(stream, "9.9.9", move |method, params, notes, cancel| {
                        let method = method.to_string();
                        Some(async move {
                            if method == "debug.options" {
                                return Ok(debug_options("toolbox"));
                            }
                            assert_eq!(params["strategy"], "toolbox");
                            notes.send(json!({ "status": "Pulling BusyBox 1.37…" }));
                            let (program, args) = exits_3();
                            notes.send(json!({ "shell": { "program": program, "args": args } }));
                            // The shell runs in the terminal; Quayside cleans up once it hangs up.
                            cancel.cancelled().await;
                            seen.store(true, Ordering::SeqCst);
                            Ok(json!({}))
                        })
                    })
                    .await;
                });
            }
        });
    });
    listening.recv().unwrap();
    let args: Vec<String> = ["debug", "rates"].map(String::from).to_vec();
    let (mut ctx, _, stderr) = Ctx::test(&address, "\n");
    assert_eq!(run_with(&args, &mut ctx), 3, "quayside exits with the shell's code");
    let err = stderr.text();
    assert!(err.contains("BusyBox 1.37 toolbox beside rates") && err.contains("Pulling BusyBox 1.37…"), "{err}");
    let waited = std::time::Instant::now();
    while !cleaned.load(Ordering::SeqCst) && waited.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(cleaned.load(Ordering::SeqCst), "the app heard the hang-up and cleaned up");
}

fn gpus_app(tag: &str, present: bool) -> Fake {
    Fake::start(tag, move |method, params, notes| match method {
        "gpus.show" if params["engine"] == "podman" => Ok(json!({
            "host": { "gpus": [], "notes": [] },
            "engine": {
                "engine": "podman", "name": "Podman", "state": "notRunning", "summary": "podman-machine-default is stopped.", "apis": [], "notes": [], "checklist": [],
                "check": { "kind": "none", "reason": "podman-machine-default is stopped. Start it to see what it can do with this computer's GPUs." },
            },
        })),
        "gpus.show" => Ok(json!({
            "host": { "gpus": [
                { "id": "GPU-1", "vendor": "nvidia", "name": "NVIDIA GeForce RTX 4090", "memoryBytes": 25_757_220_864u64, "driver": "581.57", "integrated": false },
                { "id": "intel:0", "vendor": "intel", "name": "Intel UHD Graphics 770", "memoryBytes": null, "sharedBytes": 8_589_934_592u64, "integrated": true },
              ], "cuda": "13.0", "wslCuda": true, "notes": [] },
            "engine": {
                "engine": "wslc", "name": "WSL Containers", "state": "ready", "summary": "Containers can use CUDA and DirectX 12.", "apis": ["cuda", "directx"],
                "all": true, "choices": [], "chooseNote": "WSL Containers gives a container every GPU or none.", "notes": [],
                "checklist": [{ "id": "driver", "title": "NVIDIA's driver for WSL", "done": true, "detail": "", "command": null }],
                "check": { "kind": "cuda", "image": "docker.io/nvidia/cuda@sha256:b382", "shown": "nvidia/cuda:12.8.2-base-ubuntu24.04", "bytes": 34_792_394, "present": present },
            },
        })),
        "gpus.check" => {
            let steps = |run: &str| json!([{ "id": "host", "title": "This computer's GPUs", "status": "pass", "summary": "NVIDIA GeForce RTX 4090" }, { "id": "run", "title": "nvidia-smi in a container", "status": run, "summary": "" }]);
            notes.send(json!({ "report": { "steps": steps("running") } }));
            Ok(
                json!({ "engine": "wslc", "name": "WSL Containers", "steps": steps("pass"), "verdict": { "status": "pass", "summary": "Containers on WSL Containers can use the RTX 4090." }, "allowPull": params["allowPull"] }),
            )
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn gpus_show_each_gpu_then_what_the_engine_gives_containers() {
    let app = gpus_app("sweep-gpus", true);
    let (code, out, _) = run(&app, "gpus", "");
    assert_eq!(code, 0);
    for part in [
        "NVIDIA GeForce RTX 4090  NVIDIA",
        "8.0 GB shared",
        "NVIDIA's driver supports CUDA 13.0, and WSL has its CUDA libraries.",
        "WSL Containers: Containers can use CUDA and DirectX 12.",
        "Containers can use CUDA and DirectX 12 through WSL.",
        "The Run dialog gives a container all of them.",
    ] {
        assert!(out.contains(part), "{part} in {out}");
    }
    assert!(!out.contains("NVIDIA's driver for WSL"), "done steps aren't repeated: {out}");
    assert_eq!(app.params("gpus.show"), json!({ "engine": null }));
    let (code, _, _) = run(&app, "gpus --engine docker", "");
    assert_eq!(code, 0);
    assert_eq!(run(&app, "gpus --engine dokcer", "").0, 2);
}

#[test]
fn a_gpu_check_asks_before_pulling_the_cuda_image() {
    let app = gpus_app("sweep-gpus-check", false);
    let (code, _, err) = run(&app, "gpus check", "n\n");
    assert_eq!(code, 7);
    assert!(err.contains("nvidia/cuda:12.8.2-base-ubuntu24.04 (35 MB)") && err.contains("Pull nvidia/cuda:12.8.2-base-ubuntu24.04 and check? [y/N]"), "{err}");
    assert_eq!(calls(&app, "gpus.check"), 0);
    let (code, out, err) = run(&app, "gpus check --yes", "");
    assert_eq!(code, 0, "{err}");
    assert!(
        out.starts_with(
            "This computer's GPUs       NVIDIA GeForce RTX 4090\nnvidia-smi in a container\n\nContainers on WSL Containers can use the RTX 4090.\n"
        ),
        "{out}"
    );
    assert_eq!(app.params("gpus.check"), json!({ "engine": "wslc", "allowPull": true }));
    let ready = gpus_app("sweep-gpus-present", true);
    assert_eq!(run(&ready, "gpus check", "").0, 0, "a check that pulls nothing doesn't ask");
    let (code, _, err) = run(&ready, "gpus check --engine podman", "");
    assert_eq!(code, 4, "a stopped engine isn't one that can't use GPUs: {err}");
    assert!(err.contains("podman-machine-default is stopped."), "{err}");
}

fn networks_app(tag: &str) -> Fake {
    Fake::start(tag, |method, params, _| match method {
        "networks.list" => Ok(json!([
            { "id": "1", "name": "bridge", "driver": "bridge", "internal": false, "ipv6": false, "builtin": true, "subnets": ["172.17.0.0/16"] },
            { "id": "2", "name": "shop_default", "driver": "bridge", "internal": true, "ipv6": true, "builtin": false, "subnets": ["172.20.0.0/24", "fd00:1::/64"] },
        ])),
        "networks.create" => {
            let spec = &params["spec"];
            Ok(json!({ "id": "abc", "name": spec["name"], "driver": spec["driver"], "subnet": "172.21.0.0/24", "ipv6Subnet": null, "engine": "docker",
                       "chose": "172.21.0.0/24 is free: it's clear of 2 networks and 14 routes, Cisco Secure Client's among them." }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn networks_list_their_subnets_and_create_takes_the_dialogs_options() {
    let app = networks_app("sweep-networks");
    let (code, out, _) = run(&app, "networks", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[1].starts_with("shop_default") && lines[1].contains("172.20.0.0/24, fd00:1::/64") && lines[1].contains("internal, IPv6"), "{out}");
    assert!(lines[2].starts_with("bridge") && lines[2].ends_with("the engine's own"), "{out}");
    let (code, out, err) = run(&app, "networks create backend --subnet free --internal -l team=web", "");
    assert_eq!((code, out.as_str()), (0, "Made the bridge network backend on 172.21.0.0/24.\n"), "{err}");
    assert!(err.contains("Cisco Secure Client's among them"), "{err}");
    let spec = &app.params("networks.create")["spec"];
    assert_eq!((spec["subnet"].as_str(), spec["internal"].as_bool()), (Some("free"), Some(true)));
    assert_eq!(spec["labels"], json!([{ "key": "team", "value": "web" }]));
    let (code, _, err) = run(&app, "networks create backend -l nokey", "");
    assert_eq!((code, err.as_str()), (2, "Error: A label is key=value, not nokey.\n"));
    assert_eq!(calls(&app, "networks.create"), 1);
}

fn remote_report(next: Option<&str>, key: bool) -> Value {
    let status = if key { "fail" } else { "pass" };
    json!({
        "target": "dev@build-box.lan", "kind": "docker", "startedMs": 0, "version": "28.5.1", "latencyMs": 4, "socket": null,
        "steps": [
            { "id": "client", "title": "SSH client", "status": "pass", "summary": "OpenSSH_9.5" },
            { "id": "connect", "title": "SSH connects", "status": status, "summary": if key { "build-box.lan offered a key Quayside doesn't know" } else { "Signed in as dev" } },
        ],
        "verdict": { "status": status, "summary": if key { "Check build-box.lan's host key, then trust it." } else { "build-box answers." }, "fix": null, "snippet": null, "next": next },
        "hostKey": if key { json!({ "keyType": "ED25519", "fingerprint": "SHA256:abc123", "host": "build-box.lan" }) } else { Value::Null },
    })
}

fn remote_app(tag: &str) -> Fake {
    let tests = Arc::new(AtomicUsize::new(0));
    Fake::start(tag, move |method, params, notes| match method {
        "remote.list" => Ok(json!({ "active": "0a1b2c3d", "engines": [
            { "id": "0a1b2c3d", "name": "build-box", "kind": "docker", "label": "dev@build-box.lan", "checkedMs": 1, "info": { "state": { "kind": "ready", "version": "28.5.1" } }, "latency": { "ms": 4 } },
            { "id": "9e8d7c6b", "name": "nas", "kind": "podman", "label": "admin@nas:2222", "checkedMs": 1, "info": { "state": { "kind": "unreachable", "version": null, "reason": "ssh: connect to host nas port 2222: Connection refused" } }, "latency": null },
        ] })),
        "remote.draft" if params["engine"] == "build-box" && params["view"] == true => {
            Ok(json!({ "id": "0a1b2c3d", "name": "build-box", "kind": "docker", "host": "build-box.lan", "terminal": "quayside-build-box" }))
        }
        "remote.draft" if params["engine"] == "build-box" => {
            Ok(json!({ "name": "build-box", "kind": "docker", "host": "build-box.lan", "user": "dev", "port": null, "identity": { "kind": "agent" } }))
        }
        "remote.draft" => Ok(Value::Null),
        "remote.test" => {
            let n = tests.fetch_add(1, Ordering::SeqCst);
            let fresh = params["draft"]["name"] == "lab";
            let report = if fresh && n == 0 { remote_report(Some("trust"), true) } else { remote_report(Some("add"), false) };
            notes.send(json!({ "report": report }));
            Ok(report)
        }
        "remote.trust" => Ok(json!({ "keyType": "ED25519", "fingerprint": params["fingerprint"] })),
        "remote.add" => Ok(json!({ "engines": [{ "id": "11112222", "name": "lab", "kind": "docker", "label": "dev@lab.lan", "terminal": "quayside-lab" }] })),
        "remote.remove" => Ok(json!({ "engines": [] })),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn remote_engines_list_with_their_state() {
    let app = remote_app("sweep-remote");
    let (code, out, err) = run(&app, "remote", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[1].starts_with("build-box") && lines[1].contains("in use") && lines[1].contains("28.5.1") && lines[1].ends_with("4 ms"), "{out}");
    assert!(lines[2].starts_with("nas") && lines[2].contains("Podman") && lines[2].contains("doesn't answer"), "{out}");
    assert_eq!(err, "nas: ssh: connect to host nas port 2222: Connection refused\n");
    let (code, out, _) = run(&app, "remote test build-box", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("SSH client    OpenSSH_9.5\nSSH connects  Signed in as dev\n\nbuild-box answers.\n"), "{out}");
    assert_eq!(app.params("remote.test")["draft"]["user"], "dev", "a saved engine is tested as it's saved");
}

#[test]
fn adding_a_remote_engine_trusts_a_new_host_key_only_once_you_say() {
    let app = remote_app("sweep-remote-add");
    let (code, _, err) = run(&app, "remote add lab dev@lab.lan", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("build-box.lan offered the ED25519 host key SHA256:abc123.\nTrust build-box.lan's host key? [y/N]"), "{err}");
    assert_eq!((calls(&app, "remote.trust"), calls(&app, "remote.add")), (0, 0));

    let app = remote_app("sweep-remote-add-yes");
    let (code, out, err) = run(&app, "remote add lab dev@lab.lan --use", "y\n");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().last(), Some("Added lab (dev@lab.lan), and Quayside now uses it."), "{out}");
    assert!(err.contains("docker --context quayside-lab ps"), "{err}");
    assert_eq!(app.params("remote.trust")["fingerprint"], "SHA256:abc123");
    assert_eq!(calls(&app, "remote.test"), 2, "it tests again once the key is trusted");
    let add = app.params("remote.add");
    assert_eq!((add["draft"]["host"].as_str(), add["draft"]["user"].as_str(), add["use"].as_bool()), (Some("lab.lan"), Some("dev"), Some(true)));

    let app = remote_app("sweep-remote-add-key");
    let (code, _, err) = run(&app, "remote add lab dev@lab.lan --host-key SHA256:other", "");
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("not the one --host-key gives"), "{err}");
    let (code, _, _) = run(&remote_app("sweep-remote-add-key2"), "remote add lab dev@lab.lan --host-key SHA256:abc123", "");
    assert_eq!(code, 0, "the key --host-key names is trusted without asking");
}

#[test]
fn removing_a_remote_engine_says_what_goes_and_asks() {
    let app = remote_app("sweep-remote-remove");
    let (code, _, err) = run(&app, "remote remove build-box", "n\n");
    assert_eq!(code, 7);
    assert!(
        err.starts_with("Quayside forgets build-box and the quayside-build-box Docker context it made for your terminal. Nothing on build-box.lan changes"),
        "{err}"
    );
    let (code, out, _) = run(&app, "remote remove build-box --yes", "");
    assert_eq!((code, out.as_str()), (0, "Removed build-box.\n"));
    assert_eq!(app.params("remote.remove"), json!({ "id": "0a1b2c3d" }));
    let (code, _, err) = run(&app, "remote remove gone --yes", "");
    assert_eq!(code, 5, "{err}");
}

#[test]
fn a_log_query_is_read_first_and_keeps_only_the_entries_it_matches() {
    let app = Fake::start("sweep-logs-query", |method, params, notes| {
        assert_eq!(method, "logs.query", "a query has its own method, so an older Quayside can't ignore it");
        assert_eq!(params["query"], "level:error");
        notes.send(json!({ "lines": [
            { "stream": "stdout", "text": "ERROR payment failed", "level": "error" },
            { "stream": "stdout", "text": "  at Pay.charge()", "cont": true },
        ] }));
        Ok(json!({ "container": "api", "lines": 2, "entries": 1 }))
    });
    let (code, out, err) = run(&app, "logs api -q level:error", "");
    assert_eq!((code, out.as_str()), (0, "ERROR payment failed\n  at Pay.charge()\n"), "{err}");
    let (code, _, err) = run(&app, "logs api --query level:(error", "");
    assert_eq!(code, 2, "{err}");
    assert!(err.starts_with("Error: The query doesn't read:"), "{err}");
    assert!(err.contains("  level:(error\n") && err.contains('^'), "the place it goes wrong is marked: {err}");
    assert_eq!(app.methods().len(), 1, "a query that doesn't read never reaches Quayside");
}

fn report(steps: Value, verdict: Value) -> Value {
    json!({ "steps": steps, "verdict": verdict })
}

#[test]
fn the_doctor_asks_before_pulling_its_helper_and_prints_the_path_and_verdict() {
    let app = Fake::start("sweep-doctor", |method, params, notes| match method {
        "doctor.context" if params["from"] == "apl" => Err(Failure::not_found("There's no container named apl.").with_hint("Did you mean api?")),
        "doctor.context" => Ok(json!({
            "helperImage": "busybox:1.37", "helperInstalled": false, "defaultTarget": "registry-1.docker.io",
            "from": if params["from"].is_null() { Value::Null } else { json!({ "id": "a1b2c3d4e5f6", "name": params["from"] }) },
        })),
        "doctor.run" => {
            let steps = json!([
                { "id": "dns", "title": "Look up registry-1.docker.io", "status": "pass", "summary": "3 addresses", "elapsedMs": 12 },
                { "id": "tls", "title": "TLS handshake", "status": "fail", "summary": "The certificate isn't trusted", "explanation": "Your network inspects HTTPS." },
            ]);
            notes.send(json!({ "report": { "steps": steps } }));
            let mut out = report(
                steps,
                json!({ "status": "fail", "summary": "Containers can't reach Docker Hub: the network's certificate isn't trusted.",
                    "fixes": [{ "title": "Trust the network's certificate", "detail": "Add it in Settings > Network.", "snippet": null }] }),
            );
            out["hops"] = json!([{ "hop": "container", "label": "container", "status": "pass" }, { "hop": "proxy", "label": "proxy", "status": "fail" }]);
            out["allowPull"] = params["allowPull"].clone();
            Ok(out)
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, _, err) = run(&app, "doctor", "n\n");
    assert_eq!(code, 7);
    assert!(err.contains("Pull busybox:1.37 and run the doctor? [y/N] Error: Nothing was pulled or checked."), "{err}");
    let (code, out, _) = run(&app, "doctor --yes", "");
    assert_eq!(code, 1, "a failed verdict fails the command");
    assert_eq!(
        out,
        "Look up registry-1.docker.io  3 addresses (12 ms)\nTLS handshake                 The certificate isn't trusted\n    Your network inspects HTTPS.\n\ncontainer -> proxy\n\n\
         Containers can't reach Docker Hub: the network's certificate isn't trusted.\nTrust the network's certificate: Add it in Settings > Network.\n"
    );
    assert_eq!(app.params("doctor.run"), json!({ "source": null, "target": "registry-1.docker.io", "allowPull": true }));
    let (_, out, _) = run(&app, "doctor ghcr.io --from api --yes --json", "");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["verdict"]["status"], "fail");
    assert_eq!(app.calls.lock().unwrap().last().unwrap().1["source"], "a1b2c3d4e5f6", "the container it means, by its ID");
    let runs = calls(&app, "doctor.run");
    let (code, _, err) = run(&app, "doctor --from apl", "");
    assert_eq!(code, 5, "a container that isn't there is found missing before the question: {err}");
    assert!(err.contains("Did you mean api?") && !err.contains("[y/N]"), "{err}");
    assert_eq!(calls(&app, "doctor.run"), runs);
}

#[test]
fn a_trace_prints_each_step_then_its_verdict() {
    let app = Fake::start("sweep-trace", |method, params, notes| match method {
        "trace.helper" if params["from"] == "wbe" => Err(Failure::not_found("There's no container named wbe.").with_hint("Did you mean web?")),
        "trace.helper" => {
            Ok(json!({ "image": "busybox:1.37", "installed": params["from"] != "api", "from": { "id": "5f2c9a7e01b3", "name": params["from"] } }))
        }
        "trace.run" => {
            let steps = json!([
                { "id": "resolve", "title": "Look up db", "status": "pass", "summary": "db is 172.20.0.3" },
                { "id": "connect", "title": "Connect to db", "status": "pass", "summary": "Connected" },
                { "id": "http", "title": "Send an HTTP request", "status": "skipped", "summary": "Not HTTP" },
            ]);
            notes.send(json!({ "report": { "steps": steps } }));
            let mut out = report(steps, json!({ "status": "pass", "summary": "web reaches db on 5432.", "fix": null }));
            out["request"] = params.clone();
            Ok(out)
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, err) = run(&app, "trace web db:5432", "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Look up db            db is 172.20.0.3\nConnect to db         Connected\nSend an HTTP request  Not HTTP\n\nweb reaches db on 5432.\n");
    assert_eq!(app.params("trace.run"), json!({ "source": "5f2c9a7e01b3", "target": "db:5432", "port": null, "allowPull": false }));
    let (code, _, err) = run(&app, "trace web db --port 0", "");
    assert_eq!((code, err.as_str()), (2, "Error: --port takes a port from 1 to 65535.\n"));
    let (code, _, err) = run(&app, "trace wbe db:5432", "");
    assert_eq!(code, 5, "{err}");
    assert!(err.contains("Did you mean web?"), "{err}");
    let (code, _, err) = run(&app, "trace api db:5432", "");
    assert_eq!(code, 2, "a pull needs a yes, and a script has no terminal to give one: {err}");
    assert_eq!(calls(&app, "trace.run"), 1);
}

fn mirrors_app(tag: &str) -> Fake {
    Fake::start(tag, |method, params, notes| match method {
        "mirrors.list" if params["saved"] == true => Ok(json!({ "registries": [
            { "upstream": "docker.io", "mirrors": [{ "url": "https://mirror.gcr.io" }, { "url": "http://10.0.0.5:5000" }] },
        ], "policy": null })),
        "mirrors.list" => Ok(json!({
            "registries": [{ "upstream": "docker.io", "label": "Docker Hub", "locked": true, "mirrors": [
                { "url": "https://mirror.gcr.io", "usage": { "served": 12, "passed": 1 } },
                { "url": "http://10.0.0.5:5000", "usage": { "served": 0, "passed": 0 } },
            ] }],
            "policy": { "locked": true, "source": "HKLM\\Software\\Policies\\Quayside" },
            "health": [
                { "url": "https://mirror.gcr.io", "upstream": "docker.io", "health": "ok", "summary": "Answers in 42 ms" },
                { "url": "http://10.0.0.5:5000", "upstream": "docker.io", "health": "down", "summary": "Couldn't connect to 10.0.0.5:5000." },
            ],
            "engine": { "engine": "docker", "name": "Docker Engine in Ubuntu-24.04", "state": "notApplied", "summary": "It pulls Docker Hub's images from the registry itself." },
        })),
        "mirrors.test" => {
            let ok = params["url"] == "https://mirror.gcr.io";
            let steps = json!([{ "id": "connect", "title": "Connect", "status": if ok { "pass" } else { "fail" }, "summary": if ok { "TLS 1.3" } else { "Connection refused" } }]);
            notes.send(json!({ "report": { "steps": steps } }));
            Ok(json!({ "url": params["url"], "upstream": params["upstream"], "steps": steps,
                       "verdict": { "status": if ok { "pass" } else { "fail" }, "summary": if ok { "It serves Docker Hub's images." } else { "Nothing answers there." }, "fix": null } }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn mirrors_list_their_health_and_a_test_runs_on_each_saved_one() {
    let app = mirrors_app("sweep-mirrors");
    let (code, out, _) = run(&app, "mirrors", "");
    assert_eq!(code, 0);
    for part in [
        "https://mirror.gcr.io",
        "Answers in 42 ms",
        "12 served, 1 passed on",
        "Couldn't connect to 10.0.0.5:5000.",
        "Your organization's policy (HKLM\\Software\\Policies\\Quayside) sets these mirrors",
        "Docker Engine in Ubuntu-24.04: It pulls Docker Hub's images from the registry itself.",
    ] {
        assert!(out.contains(part), "{part} in {out}");
    }
    let (code, out, _) = run(&app, "mirrors test", "");
    assert_eq!(code, 1, "one of them failed");
    assert!(
        out.starts_with("https://mirror.gcr.io for docker.io\nConnect  TLS 1.3\n\nIt serves Docker Hub's images.\n\nhttp://10.0.0.5:5000 for docker.io\n"),
        "{out}"
    );
    assert_eq!(calls(&app, "mirrors.test"), 2);
    let (code, _, _) = run(&app, "mirrors test https://mirror.gcr.io --registry docker.io", "");
    assert_eq!((code, calls(&app, "mirrors.test")), (0, 3));
}

#[test]
fn the_proxy_says_what_goes_through_it_and_a_test_shows_each_connection() {
    let app = Fake::start("sweep-proxy", |method, _, notes| match method {
        "proxy.show" => Ok(json!({
            "status": {
                "settings": { "mode": "manual", "httpProxy": "http://proxy.contoso.com:8080", "httpsProxy": "", "bypass": "*.contoso.com,10.0.0.0/8", "username": "" },
                "routes": [{ "id": "hub", "label": "Docker Hub", "host": "registry-1.docker.io", "proxy": "proxy.contoso.com:8080" }, { "id": "ghcr", "label": "GitHub", "host": "ghcr.io", "proxy": null }],
                "certificates": [{}, {}], "signedIn": false, "notes": [],
            },
            "engine": { "name": "Docker Engine in Ubuntu-24.04", "state": "applied", "summary": "It pulls through proxy.contoso.com:8080." },
            "containers": { "proxy": true, "certificates": false },
        })),
        "proxy.test" => {
            let steps = json!([{ "id": "hub", "title": "Docker Hub", "status": "pass", "summary": "Through proxy.contoso.com:8080" }]);
            notes.send(json!({ "report": { "steps": steps } }));
            Ok(
                json!({ "draft": false, "mode": "manual", "steps": steps, "verdict": { "status": "pass", "summary": "Every address answers through the proxy." } }),
            )
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, _) = run(&app, "proxy", "");
    assert_eq!(code, 0);
    for part in [
        "Quayside uses the proxy http://proxy.contoso.com:8080.",
        "These connect directly: *.contoso.com,10.0.0.0/8",
        "registry-1.docker.io  proxy.contoso.com:8080",
        "ghcr.io               directly",
        "2 certificates added.",
        "Docker Engine in Ubuntu-24.04: It pulls through proxy.contoso.com:8080.",
        "New containers get the proxy and don't get the added certificates.",
    ] {
        assert!(out.contains(part), "{part} in {out}");
    }
    let (code, out, _) = run(&app, "proxy test", "");
    assert_eq!((code, out.as_str()), (0, "Docker Hub  Through proxy.contoso.com:8080\n\nEvery address answers through the proxy.\n"));
}

#[test]
fn bake_lists_targets_and_builds_them_step_by_step() {
    let app = Fake::start("sweep-bake", |method, params, notes| match method {
        "bake.read" => Ok(json!({
            "targets": [{ "name": "api", "context": "./api", "tags": ["shop/api:dev"], "platforms": [] }, { "name": "web", "context": "./web", "tags": ["shop/web:dev"], "platforms": ["linux/amd64", "linux/arm64"] }],
            "groups": [{ "name": "default", "targets": ["api", "web"] }], "defaultTargets": ["api", "web"], "notes": [],
        })),
        "bake.run" => {
            let step = |i: u32, status: &str| json!({ "index": i, "total": 2, "instruction": if i == 1 { "FROM node:24" } else { "RUN npm ci" }, "status": status, "output": ["npm error E403"] });
            let target = |name: &str, last: &str, status: &str| {
                json!({ "name": name, "build": format!("{name}-1"), "status": status,
                        "progress": { "steps": [step(1, "cached"), step(2, last)], "error": if last == "failed" { "The command \"npm ci\" failed with exit code 1." } else { "" } } })
            };
            notes.send(json!({ "report": { "targets": [target("api", "running", "running")] } }));
            Ok(
                json!({ "run": "r1", "finished": true, "error": null, "targets": [target("api", "done", "succeeded"), target("web", "failed", "failed")], "request": params.clone() }),
            )
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, _) = run(&app, "bake --list", "");
    assert_eq!(code, 0);
    assert!(
        out.contains("web     ./web    shop/web:dev  linux/amd64, linux/arm64")
            && out.contains("Group default: api, web")
            && out.contains("quayside bake on its own builds api, web."),
        "{out}"
    );
    let (code, out, _) = run(&app, "bake api web --no-cache", "");
    assert_eq!(code, 1, "a failed target fails the run");
    assert!(
        out.starts_with(
            "api  [1/2] FROM node:24  cached\napi  [2/2] RUN npm ci  done\nweb  [1/2] FROM node:24  cached\nweb  [2/2] RUN npm ci  failed\n    npm error E403\n"
        ),
        "{out}"
    );
    assert!(out.contains("web     failed     web-1  The command \"npm ci\" failed with exit code 1."), "{out}");
    let sent = app.params("bake.run");
    assert_eq!((sent["targets"].clone(), sent["options"]["noCache"].as_bool()), (json!(["api", "web"]), Some(true)));
    assert!(std::path::Path::new(sent["source"]["folder"].as_str().unwrap()).is_absolute());
}

fn builders_app(tag: &str, safe: bool) -> Fake {
    Fake::start(tag, move |method, params, notes| match method {
        "builders.list" => Ok(json!([
            { "name": "default", "driver": "docker", "current": true, "status": "running", "buildkit": "v0.28.1", "platforms": ["linux/amd64"], "nodes": 1, "error": null },
            { "name": "multiarch", "driver": "docker-container", "current": false, "status": "inactive", "buildkit": null, "platforms": [], "nodes": 1, "error": null },
        ])),
        "builders.plan" => {
            Ok(json!([{ "command": "docker buildx create --name multiarch --driver docker-container", "does": "Makes multiarch. Nothing starts yet." }]))
        }
        "builders.create" => {
            let steps = json!([{ "id": "create", "title": "Create the builder", "status": "pass", "summary": "Made multiarch" }, { "id": "boot", "title": "Start BuildKit", "status": "pass", "summary": "BuildKit v0.29.0" }]);
            notes.send(json!({ "report": { "steps": steps } }));
            Ok(
                json!({ "name": params["spec"]["name"], "steps": steps, "verdict": { "status": "pass", "summary": "multiarch builds for linux/amd64 and linux/arm64." }, "created": true }),
            )
        }
        "builders.use" => Ok(json!({ "builder": params["name"], "current": true })),
        "builders.remove" => Ok(json!({ "builder": params["name"], "removed": true })),
        "builders.history" if !safe => Ok(json!({
            "ability": { "list": false, "reason": "The engine's own builder runs BuildKit v0.28.1, which can stop the engine when its history is read (moby/moby#52257)." },
            "records": [], "more": false,
        })),
        "builders.history" => Ok(json!({ "ability": { "list": true }, "more": false, "records": [
            { "reference": "multiarch/n/abc", "id": "abc", "name": "shop", "status": "completed", "createdMs": 1_800_000_000_000u64, "completedMs": 1_800_000_004_200u64, "totalSteps": 14, "completedSteps": 14, "cachedSteps": 9 },
        ] })),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn builders_list_create_use_remove_and_their_history() {
    let app = builders_app("sweep-builders", true);
    let (code, out, _) = run(&app, "builders", "");
    assert_eq!(code, 0);
    assert!(out.lines().nth(1).unwrap().starts_with("default (in use)") && out.contains("multiarch"), "{out}");
    let (code, _, err) = run(&app, "builders create multiarch --platform linux/amd64 --platform linux/arm64", "n\n");
    assert_eq!(code, 7);
    assert!(
        err.starts_with(
            "Making multiarch runs:\n  docker buildx create --name multiarch --driver docker-container\n    Makes multiarch. Nothing starts yet.\n"
        ),
        "{err}"
    );
    assert_eq!(calls(&app, "builders.create"), 0);
    let (code, out, _) = run(&app, "builders create multiarch --platform linux/amd64 --platform linux/arm64 --yes", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("Create the builder  Made multiarch\nStart BuildKit      BuildKit v0.29.0\n\nmultiarch builds for"), "{out}");
    assert_eq!(app.params("builders.create")["spec"]["platforms"], json!(["linux/amd64", "linux/arm64"]));
    let (code, out, _) = run(&app, "builders use multiarch", "");
    assert_eq!((code, out.as_str()), (0, "docker build and Quayside's builds use multiarch now.\n"));
    let (code, _, err) = run(&app, "builders remove multarch -y", "");
    assert_eq!(code, 5, "{err}");
    assert!(err.contains("There's no builder named multarch.") && err.contains("Did you mean multiarch?"), "{err}");
    assert_eq!(calls(&app, "builders.remove"), 0);
    let (code, _, err) = run(&app, "builders remove multiarch", "");
    assert_eq!(code, 2, "{err}");
    let (code, out, _) = run(&app, "builders remove multiarch -y", "");
    assert_eq!((code, out.as_str()), (0, "Removed multiarch.\n"));
    let (code, out, _) = run(&app, "builders history multiarch", "");
    assert_eq!(code, 0);
    assert!(out.lines().nth(1).unwrap().starts_with("shop") && out.contains("4.2 s") && out.contains("14 of 14, 9 cached"), "{out}");
    let unsafe_history = builders_app("sweep-builders-unsafe", false);
    let (code, _, err) = run(&unsafe_history, "builders history", "");
    assert_eq!(code, 6, "a BuildKit before 0.29 isn't read");
    assert!(err.contains("moby/moby#52257"), "{err}");
}

fn dev() -> Value {
    json!({
        "name": "api", "status": { "phase": "up" }, "workloads": [], "endpoints": [],
        "devcontainer": { "key": "c:/src/api|c:/src/api/.devcontainer/devcontainer.json", "folder": "C:\\src\\api", "configFile": "C:\\src\\api\\.devcontainer\\devcontainer.json", "variant": null, "workspaceFolder": "/workspaces/api" },
    })
}

#[test]
fn dev_containers_list_rebuild_after_asking_and_open_in_vs_code() {
    let app = Fake::start("sweep-devcontainers", |method, params, notes| match method {
        "devcontainers.list" => Ok(json!([dev()])),
        "devcontainers.find" => {
            Ok(json!({ "dev": dev(), "plan": [{ "id": "remove", "title": "Remove the old container" }, { "id": "image", "title": "Build the image" }] }))
        }
        "devcontainers.rebuild" => {
            notes.send(json!({ "event": { "kind": "steps", "steps": [{ "id": "remove", "title": "Remove the old container" }, { "id": "image", "title": "Build the image" }] } }));
            notes.send(json!({ "event": { "kind": "step", "id": "remove", "status": "done", "summary": null, "elapsedMs": 300 } }));
            notes.send(json!({ "event": { "kind": "log", "lines": ["#5 [2/4] RUN apt-get update"] } }));
            notes.send(json!({ "event": { "kind": "step", "id": "image", "status": "done", "summary": "Built", "elapsedMs": 41_000 } }));
            Ok(json!({ "key": params["key"], "rebuilt": true }))
        }
        "devcontainers.open" => Ok(json!({
            "uri": "vscode-remote://dev-container+abc/workspaces/api", "program": "code", "args": [],
            "command": "code --folder-uri vscode-remote://dev-container+abc/workspaces/api",
        })),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, _) = run(&app, "devcontainers", "");
    assert_eq!(code, 0);
    assert!(out.lines().nth(1).unwrap().starts_with("api") && out.contains("running") && out.contains("C:\\src\\api"), "{out}");
    let (code, _, err) = run(&app, "devcontainers rebuild api", "n\n");
    assert_eq!(code, 7);
    assert!(
        err.contains("to build a new container from C:\\src\\api\\.devcontainer\\devcontainer.json and start it in place of the old one.\n  Remove the old container\n  Build the image\n"),
        "{err}"
    );
    assert_eq!(app.params("devcontainers.find"), json!({ "folder": null, "name": "api" }));
    let (code, out, err) = run(&app, "devcontainers rebuild api --no-cache --yes", "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Remove the old container  300 ms\nBuild the image           Built (41.0 s)\nRebuilt api.\n");
    assert!(err.contains("  #5 [2/4] RUN apt-get update"), "{err}");
    assert_eq!(app.params("devcontainers.rebuild")["noCache"], true);
    let (code, out, err) = run(&app, "devcontainers open api", "");
    assert_eq!((code, out.as_str()), (0, "Opened api in VS Code.\n"));
    assert!(err.contains("code --folder-uri"), "{err}");
}

#[test]
fn every_new_command_has_help_and_a_typo_gets_the_command_meant() {
    let away = nobody("sweep-help");
    for path in [
        "apps",
        "apps up",
        "apps down",
        "container",
        "container duplicate",
        "debug",
        "gpus",
        "gpus check",
        "networks create",
        "remote",
        "remote add",
        "doctor",
        "trace",
        "mirrors",
        "mirrors test",
        "proxy",
        "proxy test",
        "bake",
        "builders",
        "builders create",
        "builders history",
        "devcontainers",
        "devcontainers rebuild",
    ] {
        let (code, out, _) = run(&away, &format!("help {path}"), "");
        assert_eq!(code, 0, "{path}");
        assert!(out.starts_with(&format!("quayside {path}: ")) && out.contains("Usage: quayside ") && out.contains("Examples:"), "{path}: {out}");
    }
    for (line, meant) in [
        ("apps strat", "Did you mean quayside apps start?"),
        ("container renme web x", "Did you mean quayside container rename?"),
        ("remote ad lab dev@lab", "Did you mean quayside remote add?"),
        ("builders histroy", "Did you mean quayside builders history?"),
        ("devcontainers rebiuld", "Did you mean quayside devcontainers rebuild?"),
        ("debug web --way cpoy", "Did you mean copy?"),
        ("networks create x --driver brige", "Did you mean bridge?"),
    ] {
        let (code, _, err) = run(&away, line, "");
        assert_eq!(code, protocol::exit::USAGE, "{line}: {err}");
        assert!(err.contains(meant), "{line}: {err}");
    }
    let (code, _, err) = run(&away, "trace web", "");
    assert_eq!(code, 2);
    assert!(err.contains("quayside trace needs <to>."), "{err}");
    assert!(away.methods().is_empty(), "none of that reached Quayside");
}

#[test]
fn tab_completes_the_new_commands_names_from_the_running_app() {
    let app = Fake::start("sweep-complete", |method, _, _| match method {
        "apps.names" => Ok(json!([["shop", "running"], ["wiki", "stopped"]])),
        "remote.names" => Ok(json!([["build-box", "dev@build-box.lan"]])),
        "builders.names" => Ok(json!([["multiarch", "docker-container"]])),
        "devcontainers.names" => Ok(json!([["api", "C:\\src\\api"]])),
        _ => Ok(json!([])),
    });
    let complete = |line: &str| {
        let mut args: Vec<String> = vec!["__complete".into(), "fish".into(), "--".into()];
        args.extend(line.split(' ').map(String::from));
        let (mut ctx, stdout, _) = Ctx::test(&app.address, "");
        assert_eq!(run_with(&args, &mut ctx), 0);
        stdout.text()
    };
    assert_eq!(complete("apps up s"), "shop\trunning\n");
    assert_eq!(complete("remote remove b"), "build-box\tdev@build-box.lan\n");
    assert_eq!(complete("builders use m"), "multiarch\tdocker-container\n");
    assert_eq!(complete("devcontainers rebuild a"), "api\tC:\\src\\api\n");
    assert_eq!(complete("debug web --way c"), "copy\n");
    assert!(complete("apps ").contains("down\tRemove an app's containers and networks"), "{}", complete("apps "));
}
