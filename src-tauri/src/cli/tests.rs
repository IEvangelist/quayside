//! The command line against a stand-in for the app: the real client and the real connection code
//! (`server::serve_one`) over a real per-user pipe or socket, with canned answers in place of the
//! app's methods. Nothing here reaches an engine.

mod sweep;

use std::{
    collections::HashSet,
    ffi::OsString,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::{Command, Ctx, Failure, Notes, commands, protocol, requested, run_with, server::serve_one, top};
use crate::mcp::pipe;

type Answer = dyn Fn(&str, &Value, &Notes) -> Result<Value, Failure> + Send + Sync;

/// A stand-in for the app, listening on its own channel.
struct Fake {
    address: String,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Fake {
    fn start(tag: &str, answer: impl Fn(&str, &Value, &Notes) -> Result<Value, Failure> + Send + Sync + 'static) -> Fake {
        let address = pipe::test_address(tag);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let answer: Arc<Answer> = Arc::new(answer);
        let (ready, listening) = std::sync::mpsc::channel();
        let (at, log) = (address.clone(), calls.clone());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            runtime.block_on(async move {
                let mut listener = pipe::Listener::bind_named(&at).await.unwrap();
                ready.send(()).unwrap();
                loop {
                    let Ok(Some(stream)) = listener.accept().await else { continue };
                    let (log, answer) = (log.clone(), answer.clone());
                    tokio::spawn(async move {
                        serve_one(stream, "9.9.9", move |method, params, notes, _| {
                            log.lock().unwrap().push((method.to_string(), params.clone()));
                            if method == "nobody.has.this" {
                                return None;
                            }
                            let result = answer(method, &params, &notes);
                            Some(async move { result })
                        })
                        .await;
                    });
                }
            });
        });
        listening.recv().unwrap();
        Fake { address, calls }
    }

    fn methods(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().map(|(m, _)| m.clone()).collect()
    }

    fn params(&self, method: &str) -> Value {
        self.calls.lock().unwrap().iter().find(|(m, _)| m == method).map(|(_, p)| p.clone()).unwrap_or_default()
    }
}

/// Runs `line` as typed after `quayside`, answering questions with `answers`.
fn run(fake: &Fake, line: &str, answers: &'static str) -> (i32, String, String) {
    let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let (mut ctx, stdout, stderr) = Ctx::test(&fake.address, answers);
    let code = run_with(&args, &mut ctx);
    (code, stdout.text(), stderr.text())
}

/// A channel nobody listens on: Quayside isn't running.
fn nobody(tag: &str) -> Fake {
    Fake { address: pipe::test_address(tag), calls: Arc::default() }
}

fn status_answer(method: &str) -> Result<Value, Failure> {
    match method {
        "status" => Ok(json!({
            "running": true,
            "version": "9.9.9",
            "pid": 4120,
            "engine": { "kind": "docker", "name": "Docker Engine", "answering": true, "containers": { "running": 2, "total": 3 } },
            "mcp": { "enabled": true, "listening": true, "agents": 1 },
            "dockerApi": { "enabled": false },
        })),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    }
}

#[test]
fn only_commands_and_words_shaped_like_them_run_the_command_line() {
    let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
    for yes in [
        &["quayside", "status"][..],
        &["quayside", "ps", "--all"],
        &["quayside", "--version"],
        &["quayside", "-h"],
        &["quayside", "stauts"],
        &["q", "__complete"],
    ] {
        assert!(requested(args(yes)), "{yes:?}");
    }
    for no in [
        &["quayside"][..],
        &["quayside", "--minimized"],
        &["quayside", "quayside://open/containers"],
        &["quayside", r"C:\Users\dev\compose.yaml"],
        &["quayside", "mcp"],
        &["quayside", "wsl-bridge"],
        &["quayside", "-psn_0_12345"],
    ] {
        assert!(!requested(args(no)), "{no:?} starts the app");
    }
}

#[test]
fn every_command_is_named_once_and_its_methods_are_its_own() {
    let mut names = HashSet::new();
    let mut methods = HashSet::new();
    fn walk(command: &'static Command, path: &str, methods: &mut HashSet<&'static str>) {
        assert!(!command.summary.is_empty() && !command.summary.ends_with('.'), "{path}: a summary is one line without a full stop");
        assert!(command.run.is_some() || !command.subcommands.is_empty(), "{path} does nothing");
        if let Some(default) = command.default {
            assert!(command.subcommands.iter().any(|s| s.name == default), "{path}'s default {default} isn't one of its commands");
        }
        for method in command.methods {
            assert!(methods.insert(method.name), "{} is served twice", method.name);
        }
        let _ = super::args::help(command, path);
        for sub in command.subcommands {
            walk(sub, &format!("{path} {}", sub.name), methods);
        }
    }
    for command in commands::ALL {
        assert!(names.insert(command.name), "two files name the command {}", command.name);
        assert_ne!(command.name, "help", "help is the command line's own");
        walk(command, command.name, &mut methods);
    }
    for spec in ["status", "engines", "engine", "open", "ps", "logs", "diagnose", "reset", "sandbox", "update", "features", "completions"] {
        assert!(names.contains(spec), "the spec's {spec} is missing");
    }
    assert_eq!(super::server::methods().len(), methods.len());
}

#[test]
fn help_and_version_need_no_app() {
    let away = nobody("help");
    let (code, out, _) = run(&away, "--help", "");
    assert_eq!(code, 0);
    assert!(out.contains("Usage: quayside <command> [options]") && out.contains("  status ") && !out.contains("__complete"), "{out}");
    assert!(top().iter().filter(|c| !c.hidden).all(|c| out.contains(&format!("  {} ", c.name))), "{out}");
    let (code, out, _) = run(&away, "help logs", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("quayside logs: "), "{out}");
    let (code, out, _) = run(&away, "sandbox exec --help", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("quayside sandbox exec: ") && out.contains("[--] <command>..."), "{out}");
    let (code, out, _) = run(&away, "--version", "");
    assert_eq!((code, out), (0, format!("quayside {}\n", env!("CARGO_PKG_VERSION"))));
    let (_, out, _) = run(&away, "--version --json", "");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["version"], env!("CARGO_PKG_VERSION"));
    assert!(away.methods().is_empty(), "nothing asked the app");
}

#[test]
fn mistakes_name_what_was_meant_and_exit_2() {
    let away = nobody("mistakes");
    let (code, _, err) = run(&away, "stauts", "");
    assert_eq!(code, 2);
    assert_eq!(err, "Error: quayside has no command stauts.\nDid you mean quayside status?\n");
    let (code, _, err) = run(&away, "sandbox strat box", "");
    assert_eq!(code, 2);
    assert!(err.contains("quayside sandbox has no command strat.") && err.contains("Did you mean quayside sandbox start?"), "{err}");
    let (code, _, err) = run(&away, "ps --al", "");
    assert_eq!(code, 2);
    assert!(err.contains("Did you mean --all?"), "{err}");
    let (code, _, err) = run(&away, "engine use dokcer", "");
    assert_eq!(code, 2);
    assert!(err.contains("Did you mean docker?"), "{err}");
    let (code, _, err) = run(&away, "logs --json", "");
    assert_eq!(code, 2);
    assert_eq!(serde_json::from_str::<Value>(&err).unwrap()["error"]["code"], "usage", "errors are JSON when JSON was asked for");
}

#[test]
fn status_says_when_quayside_isnt_running_and_never_starts_it() {
    let away = nobody("status-away");
    let (code, out, err) = run(&away, "status", "");
    assert_eq!((code, out.as_str()), (3, "Quayside isn't running.\n"));
    assert_eq!(err, "Start it, or run quayside open.\n");
    let (code, out, _) = run(&away, "status --json", "");
    assert_eq!((code, serde_json::from_str::<Value>(&out).unwrap()), (3, json!({ "running": false })));
}

#[test]
fn status_reads_the_running_app() {
    let app = Fake::start("status", |method, _, _| status_answer(method));
    let (code, out, _) = run(&app, "status", "");
    assert_eq!(code, 0);
    assert_eq!(out, "Quayside 9.9.9 is running.\nDocker Engine answers: 2 of 3 containers running.\nMCP server on, 1 agent connected · Docker API off\n");
    let (code, out, _) = run(&app, "status --json", "");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["engine"]["containers"]["running"], 2);
}

#[test]
fn engines_give_a_remote_engine_in_use_its_own_row() {
    let app = Fake::start("engines-remote", |method, _, _| match method {
        "engines.list" => Ok(json!([
            { "id": "docker", "kind": "docker", "displayName": "Docker Engine", "state": { "kind": "ready", "version": "28.5.1" }, "active": false },
            { "id": "docker", "kind": "docker", "displayName": "build-box", "state": { "kind": "ready", "version": "27.3.1" }, "active": true,
              "remote": { "name": "build-box", "host": "build-box.lan", "label": "dev@build-box" } },
        ])),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, err) = run(&app, "engines", "");
    assert_eq!(code, 0, "{err}");
    let here = out.lines().find(|l| l.contains("Docker Engine")).unwrap();
    assert!(!here.contains("In use"), "this computer's Docker Engine isn't the one in use:\n{out}");
    let remote = out.lines().find(|l| l.contains("build-box")).unwrap();
    assert!(remote.contains("27.3.1") && remote.contains("In use, on dev@build-box"), "{out}");
    assert!(!err.contains("isn't using an engine"), "{err}");
}

#[test]
fn a_running_app_without_an_engine_exits_4() {
    let app = Fake::start("status-no-engine", |_, _, _| Ok(json!({ "running": true, "version": "9.9.9", "engine": null, "mcp": {}, "dockerApi": {} })));
    let (code, out, _) = run(&app, "status", "");
    assert_eq!(code, 4);
    assert!(out.contains("No engine is selected. Run quayside engines to see them."), "{out}");
}

#[test]
fn commands_that_need_quayside_fail_with_no_launch_and_say_what_to_do() {
    let away = nobody("no-launch");
    let (code, _, err) = run(&away, "ps --no-launch", "");
    assert_eq!(code, 3);
    assert_eq!(err, "Error: Quayside isn't running.\nStart Quayside, or leave out --no-launch to have the command line start it.\n");
}

#[test]
fn ps_shows_running_containers_and_all_with_all() {
    let app = Fake::start("ps", |_, _, _| {
        Ok(json!([
            { "id": "4f2a9c01d3e5aa", "name": "web", "image": "nginx:1.27", "state": "running", "health": "healthy", "status": "Up 2 hours",
              "ports": [{ "hostIp": "0.0.0.0", "hostPort": 8080, "containerPort": 80, "protocol": "tcp" }] },
            { "id": "9e8d7c6b5a49bb", "name": "db", "image": "postgres:17", "state": "exited", "status": "Exited (0) 3 hours ago", "ports": [] },
        ]))
    });
    let (code, out, _) = run(&app, "ps", "");
    assert_eq!(code, 0);
    assert_eq!(out, "NAME  IMAGE       STATE    STATUS      PORTS\nweb   nginx:1.27  healthy  Up 2 hours  localhost:8080->80/tcp\n");
    let (_, out, _) = run(&app, "ps -a", "");
    assert_eq!(out.lines().count(), 3, "{out}");
    let (_, out, _) = run(&app, "ps -aq", "");
    assert_eq!(out, "4f2a9c01d3e5\n9e8d7c6b5a49\n");
    let (_, out, _) = run(&app, "ps --json", "");
    let list: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], "web");
}

#[test]
fn logs_stream_in_order_with_stderr_on_stderr() {
    let app = Fake::start("logs", |_, params, notes| {
        assert_eq!(params["container"], "web");
        for batch in 0..3 {
            let lines: Vec<Value> =
                (0..2).map(|i| json!({ "stream": "stdout", "timestamp": "2026-12-27T10:00:00Z", "text": format!("line {}", batch * 2 + i) })).collect();
            assert!(notes.send(json!({ "lines": lines })));
        }
        notes.send(json!({ "lines": [{ "stream": "stderr", "text": "warning: low disk", "level": "warn" }] }));
        Ok(json!({ "container": "web", "lines": 7 }))
    });
    let (code, out, err) = run(&app, "logs web -f -n 50", "");
    assert_eq!(code, 0);
    assert_eq!(out, "line 0\nline 1\nline 2\nline 3\nline 4\nline 5\n");
    assert_eq!(err, "warning: low disk\n");
    assert_eq!(app.params("logs"), json!({ "container": "web", "follow": true, "tail": 50 }));
    let (_, out, _) = run(&app, "logs web -t", "");
    assert!(out.starts_with("2026-12-27T10:00:00Z line 0\n"), "{out}");
    let (_, out, _) = run(&app, "logs web --json", "");
    let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!((last["stream"].as_str(), last["level"].as_str()), (Some("stderr"), Some("warn")), "every line, as JSON lines");
}

#[test]
fn timeline_lists_changes_newest_first_and_says_how_to_turn_it_on() {
    let app = Fake::start("timeline", |_, params, _| {
        if params["name"] == "off" {
            return Err(Failure::new("featureOff", "Change timeline is off. The user can turn it on in Quayside under Settings > Labs.")
                .with_hint("Run quayside features on change-timeline to turn it on."));
        }
        let now = 1_800_000_000_000_i64;
        Ok(json!({
            "engine": "docker", "app": "shop", "more": true, "now": now,
            "entries": [
                { "at": now - 4 * 60_000, "kind": "apply", "by": { "kind": "agent", "name": "Claude Code" }, "title": "Applied changes to shop" },
                { "at": now - 3 * 3_600_000, "kind": "die", "by": { "kind": "engine" }, "title": "web stopped with exit code 137", "outcome": "failed" },
            ],
        }))
    });
    let (code, out, _) = run(&app, "timeline shop -n 2", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].starts_with("WHEN") && lines[0].contains("WHAT") && lines[0].ends_with("BY"), "{out}");
    assert!(lines[1].starts_with("4 min ago") && lines[1].contains("Applied changes to shop") && lines[1].ends_with("Claude Code"), "{out}");
    assert!(lines[2].starts_with("3 h ago") && lines[2].contains("web stopped with exit code 137") && lines[2].ends_with("the engine"), "{out}");
    assert_eq!(app.params("timeline.list"), json!({ "name": "shop", "app": false, "limit": 2 }));
    let (_, out, _) = run(&app, "timeline shop --json", "");
    let answer: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((answer["app"].as_str(), answer["entries"].as_array().map(Vec::len)), (Some("shop"), Some(2)));
    let (code, _, err) = run(&app, "timeline off", "");
    assert_eq!(code, 6, "a Labs feature that's off: {err}");
    assert!(err.contains("Run quayside features on change-timeline"), "{err}");
}

#[test]
fn models_lists_each_model_and_warns_about_a_server_open_to_the_network() {
    let app = Fake::start("models", |_, _, _| {
        Ok(json!({
            "servers": [
                { "provider": "ollama", "name": "Ollama", "state": { "kind": "running" }, "address": "http://127.0.0.1:11434", "api": "http://127.0.0.1:11434/v1", "manages": true, "ms": 3,
                  "models": [
                      { "id": "llama3.2:1b", "kind": "chat", "sizeBytes": 1_321_098_329u64, "contextLength": 131_072, "fit": { "lamp": "fits", "measured": false }, "loaded": { "bytes": 2_010_000_000u64 } },
                      { "id": "qwen3:30b", "kind": "chat", "sizeBytes": 18_556_701_056u64, "contextLength": 262_144, "fit": { "lamp": "partly", "onGpu": 0.62, "measured": false } },
                  ],
                  "exposure": { "listens": ["0.0.0.0:11434"], "fix": "Set OLLAMA_HOST to 127.0.0.1 for the Ollama server, then quit Ollama and start it again." } },
                { "provider": "lmStudio", "name": "LM Studio", "state": { "kind": "notFound" }, "address": "http://127.0.0.1:1234", "api": "http://127.0.0.1:1234/v1", "models": [], "manages": false, "ms": 0 },
            ],
            "checkedMs": 1_800_000_000_000u64, "tookMs": 412,
        }))
    });
    let (code, out, err) = run(&app, "models", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("SERVER") && lines[0].contains("MODEL") && lines[0].contains("GPU"), "{out}");
    assert!(
        lines[1].starts_with("Ollama")
            && lines[1].contains("llama3.2:1b")
            && lines[1].contains("1.2 GB")
            && lines[1].contains("fits")
            && lines[1].contains("loaded"),
        "{out}"
    );
    assert!(lines[2].contains("qwen3:30b") && lines[2].contains("62% on the GPU"), "{out}");
    assert!(!out.contains("LM Studio"), "only what answers, unless --all: {out}");
    assert!(err.contains("Ollama listens on 0.0.0.0:11434 and takes requests without a key. Set OLLAMA_HOST"), "{err}");
    let (_, out, _) = run(&app, "models --all", "");
    assert!(out.contains("LM Studio") && out.contains("not found at 127.0.0.1:1234"), "{out}");
    let (_, out, _) = run(&app, "models --json", "");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["servers"][0]["models"][1]["id"], "qwen3:30b");

    let empty = Fake::start("models-empty", |_, _, _| {
        let ollama = json!({ "provider": "ollama", "name": "Ollama", "state": { "kind": "notFound" }, "address": "http://127.0.0.1:11434", "models": [] });
        Ok(json!({ "servers": [ollama], "checkedMs": 0, "tookMs": 600 }))
    });
    let (code, out, _) = run(&empty, "models", "");
    assert_eq!((code, out.as_str()), (0, "No model servers answer on this computer. Quayside looked for Ollama at 127.0.0.1:11434.\n"));

    let off = Fake::start("models-off", |_, _, _| {
        Err(Failure::new("featureOff", "Local models is off. The user can turn it on in Quayside under Settings > Labs.")
            .with_hint("Run quayside features on local-models to turn it on."))
    });
    let (code, _, err) = run(&off, "models", "");
    assert_eq!(code, 6, "a Labs feature that's off: {err}");
    assert!(err.contains("quayside features on local-models"), "{err}");
}

#[test]
fn tests_lists_sessions_and_releases_a_kept_one() {
    let app = Fake::start("tests", |method, params, _| {
        let now = 1_800_000_000_000_i64;
        match method {
            "tests.list" => Ok(json!({
                "record": true, "keep": true, "keeping": true, "labs": true, "here": true, "held": 1, "now": now, "stablePorts": [],
                "sessions": [
                    { "id": "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c", "lang": "java", "version": "1.21.3", "folder": "C:\\Users\\dev\\src\\orders", "started": now - 125_000, "lastSeen": now, "outcome": "running", "containers": 2, "left": 2, "held": 1, "ryukHeld": true },
                    { "id": "4b1f0e2d-7c3a-4d5e-9f10-2a3b4c5d6e7f", "lang": "python", "version": "4.8.2", "folder": "/home/dev/src/catalog-api", "started": now - 26 * 3_600_000, "lastSeen": now - 25 * 3_600_000, "ended": now - 25 * 3_600_000, "outcome": "leftBehind", "containers": 1, "left": 1 },
                ],
            })),
            "tests.release" if params["session"] == "off" => {
                Err(Failure::new("featureOff", "Keep test containers and stable ports is off. The user can turn it on in Quayside under Settings > Labs.")
                    .with_hint("Run quayside features on testcontainers-control to turn it on."))
            }
            "tests.release" if params["session"] == "nothing" => Err(Failure::not_found("There's no test session named nothing.")),
            "tests.release" => Ok(json!({ "released": 1, "session": { "id": "93eeda7e-d9e6-4e4e-b870-110ba1f97e0c", "title": "orders" }, "held": 0 })),
            other => Err(Failure::failed(format!("unexpected {other}"))),
        }
    });
    let (code, out, _) = run(&app, "tests", "");
    assert_eq!(code, 0);
    let lines: Vec<Vec<&str>> = out.lines().map(|l| l.split("  ").map(str::trim).filter(|c| !c.is_empty()).collect()).collect();
    assert_eq!(lines[0], ["SESSION", "LIBRARY", "OUTCOME", "CONTAINERS", "DURATION", "STARTED"], "{out}");
    assert_eq!(lines[1], ["orders", "Java 1.21.3", "kept", "2", "2 min 5 s", "2 min ago"], "kept comes before running: {out}");
    assert_eq!(lines[2], ["catalog-api", "Python 4.8.2", "left behind", "1 of 1 left", "1 h", "26 h ago"], "{out}");
    let (_, out, _) = run(&app, "tests --json", "");
    let sessions: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(sessions.as_array().map(Vec::len), Some(2), "a list prints one JSON array: {out}");

    let (code, out, _) = run(&app, "tests release orders", "");
    assert_eq!((code, out.trim()), (0, "Released orders: 1 held removal went on to the engine, and Ryuk cleans up the rest."));
    assert_eq!(app.params("tests.release"), json!({ "session": "orders" }));
    let (code, _, err) = run(&app, "tests release", "");
    assert_eq!(code, 2, "a session or --all: {err}");
    assert_eq!(run(&app, "tests release nothing", "").0, 5);
    let (code, _, err) = run(&app, "tests release off", "");
    assert_eq!(code, 6, "Keep Containers is a Labs feature: {err}");
    assert!(err.contains("Run quayside features on testcontainers-control"), "{err}");
}

#[test]
fn devices_list_where_each_device_is_and_attaching_asks_first() {
    let app = Fake::start("devices", |method, params, _| match method {
        "devices.list" => Ok(json!({
            "platform": "windows",
            "usbipd": { "installed": true, "version": "5.3.0", "outdated": false, "minimum": "4.0.0" },
            "devices": [
                { "name": "USB-SERIAL CH340 (COM3)", "bus_id": "2-1", "ids": "1a86:7523", "state": "attached to WSL", "used_by": ["esphome"],
                  "paths": [{ "path": "/dev/ttyUSB0" }, { "path": "/dev/bus/usb/001/002" }] },
                { "name": "Arduino Uno (COM4)", "bus_id": "2-3", "ids": "2341:0043", "state": "shared", "used_by": [], "paths": [] },
            ],
        })),
        "devices.attach" => {
            Ok(json!({ "busId": params["busId"], "name": "Arduino Uno (COM4)", "attached": true, "said": "Arduino Uno (COM4) is attached to WSL." }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    });
    let (code, out, _) = run(&app, "devices", "");
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("BUS") && lines[0].contains("STATE") && lines[0].ends_with("PATHS"), "{out}");
    assert!(lines[1].starts_with("2-1") && lines[1].contains("In use by esphome") && lines[1].ends_with("/dev/ttyUSB0, /dev/bus/usb/001/002"), "{out}");
    assert!(lines[2].starts_with("2-3") && lines[2].contains("Shared") && lines[2].ends_with('-'), "{out}");

    let (code, _, err) = run(&app, "devices attach 2-3", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("Attach the USB device at 2-3? [y/N]"), "{err}");
    assert_eq!(app.params("devices.attach"), Value::Null, "nothing was attached");
    let (code, out, _) = run(&app, "devices attach 2-3", "y\n");
    assert_eq!(code, 0);
    assert!(out.contains("Arduino Uno (COM4) is attached to WSL."), "{out}");
    assert_eq!(app.params("devices.attach"), json!({ "busId": "2-3" }));
    let (code, _, err) = run(&app, "devices detach 2-3;calc --yes", "");
    assert_eq!(code, 2, "a bus id is checked before anything runs: {err}");

    let off = Fake::start("devices-off", |_, _, _| {
        Err(Failure::new("featureOff", "USB devices is off. The user can turn it on in Quayside under Settings > Labs.")
            .with_hint("Run quayside features on usb-devices to turn it on."))
    });
    let (code, _, err) = run(&off, "devices", "");
    assert_eq!(code, 6, "a Labs feature that's off: {err}");
    assert!(err.contains("Run quayside features on usb-devices"), "{err}");
}

#[test]
fn ports_list_what_answers_and_check_one_port() {
    let app = Fake::start("ports", |_, params, _| {
        Ok(match params["port"].as_u64() {
            None => json!({ "engine": "docker", "endpoints": [{
                "address": "localhost:8080", "phase": "live", "protocol": "tcp", "check": "127.0.0.1:8080", "engine": "docker",
                "answer": { "kind": "http", "status": 200, "title": "Welcome to nginx!" },
                "target": { "kind": "container", "name": "web", "port": 80 },
                "heldBy": [{ "process": "com.docker.backend.exe", "pid": 4100, "role": "engine", "address": "0.0.0.0" }],
            }] }),
            Some(port) => json!({ "port": port, "endpoints": [], "heldBy": [], "reserved": null, "free": true }),
        })
    });
    let (code, out, _) = run(&app, "ports", "");
    assert_eq!(code, 0);
    for part in ["localhost:8080", "HTTP 200 · Welcome to nginx!", "web:80", "com.docker.backend.exe (PID 4100)", "Docker Engine"] {
        assert!(out.contains(part), "{part} in {out}");
    }
    assert_eq!(app.params("ports"), json!({ "port": null }));
    let (code, out, _) = run(&app, "ports 5432", "");
    assert_eq!((code, out.as_str()), (0, "Port 5432 is free: nothing publishes it or listens on it.\n"));
    let (code, _, err) = run(&app, "ports 70000", "");
    assert_eq!((code, err.as_str()), (2, "Error: 70000 isn't a port. Give one from 1 to 65535.\n"));
}

#[test]
fn image_updates_list_each_tag_and_one_image_shows_its_digests_and_containers() {
    let app = Fake::start("images", |_, params, notes| {
        notes.send(json!({ "total": 2 }));
        let postgres = json!({
            "image": "postgres:17-alpine", "status": "updateAvailable", "current": "sha256:aaaa", "latest": "sha256:bbbb",
            "published": "2026-12-20T09:14:00Z", "reason": null, "containers": ["shop-db-1"], "rollBackUntil": null,
        });
        let private = json!({
            "image": "ghcr.io/acme/api:2", "status": "needsSignIn", "current": "sha256:cccc", "latest": null,
            "published": null, "reason": "ghcr.io wants a sign-in.", "containers": [],
        });
        let images = match params["image"].as_str() {
            None => json!([postgres, private]),
            Some("ghcr.io/acme/api:2") => json!([private]),
            Some(_) => json!([postgres]),
        };
        Ok(json!({ "engine": "docker", "summary": { "checked": 2, "available": 1, "problems": 1, "cached": 0, "elapsedMs": 900 }, "images": images }))
    });
    let last = |app: &Fake| app.calls.lock().unwrap().last().map(|(_, p)| p.clone()).unwrap_or_default();

    let (code, out, err) = run(&app, "images updates", "");
    assert_eq!(code, 0, "{err}");
    for part in ["IMAGE", "postgres:17-alpine", "update available", "shop-db-1", "published 2026-12-20", "can't check", "ghcr.io wants a sign-in."] {
        assert!(out.contains(part), "{part} in {out}");
    }
    assert!(err.contains("1 image has an update, and 1 image couldn't be checked."), "{err}");
    assert!(err.contains("quayside open images/postgres:17-alpine"), "{err}");
    assert_eq!(last(&app), json!({ "image": null, "refresh": false }));

    let (code, out, _) = run(&app, "images updates postgres --refresh", "");
    assert_eq!(code, 0);
    assert_eq!(last(&app), json!({ "image": "postgres:latest", "refresh": true }), "a name alone means its latest tag");
    assert_eq!(out, "postgres:17-alpine has an update, published 2026-12-20.\nCurrent: sha256:aaaa\nLatest:  sha256:bbbb\nUsed by: shop-db-1\n");

    let (code, out, err) = run(&app, "images updates ghcr.io/acme/api:2", "");
    assert_eq!(code, 1, "a named image Quayside couldn't check is a failed check");
    assert_eq!(out, "Quayside couldn't check ghcr.io/acme/api:2. ghcr.io wants a sign-in.\nCurrent: sha256:cccc\n");
    assert!(err.contains("quayside open settings/registries"), "{err}");
    let (code, out, _) = run(&app, "images updates ghcr.io/acme/api:2 --json", "");
    assert_eq!(code, 1);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["images"][0]["status"], "needsSignIn");

    let calls = app.methods().len();
    let (code, _, err) = run(&app, "images updates alpine@sha256:0000000000000000000000000000000000000000000000000000000000000001", "");
    assert_eq!(code, 2, "{err}");
    assert_eq!(app.methods().len(), calls, "a digest is refused before Quayside is asked");
    let (code, out, _) = run(&app, "images", "");
    assert_eq!(code, 2);
    assert!(out.contains("updates"), "a bare group shows its commands: {out}");
}

#[test]
fn check_reads_a_compose_file_without_quayside_and_fails_on_a_blocker() {
    let dir = std::env::temp_dir().join(format!("quayside-cli-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("compose.yaml"), "name: vpn\nservices:\n  tunnel:\n    image: alpine:3.21\n    privileged: true\n").unwrap();
    let path = dir.to_string_lossy().into_owned();
    let away = nobody("check-away");
    let (code, out, err) = run(&away, &format!("check {path}"), "");
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("ENGINE") && lines[0].ends_with("VERDICT"), "{out}");
    // "1 blocker", then "· not on this computer" anywhere but Windows.
    assert!(lines.iter().any(|l| l.starts_with("WSL Containers") && l.contains("1 blocker")), "{out}");
    assert!(lines.iter().any(|l| l.starts_with("Docker Engine") && l.ends_with("Ready")), "{out}");
    let (code, out, _) = run(&away, &format!("check {path} --engine wslc"), "");
    assert_eq!(code, 1, "a blocker on the engine asked about: {out}");
    assert!(out.contains("Blocker: tunnel runs privileged") && out.contains("Remove privileged: true"), "{out}");
    let (code, out, _) = run(&away, &format!("check {path} --engine docker --json"), "");
    let answer: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, answer["name"].as_str(), answer["engines"][0]["status"].as_str()), (0, Some("vpn"), Some("ready")));
    assert!(away.methods().is_empty(), "a file needs no Quayside");

    let file = dir.join("compose.yaml").to_string_lossy().into_owned();
    let app = Fake::start("check-app", move |_, _, _| Ok(json!({ "app": "vpn", "file": file })));
    let (code, _, _) = run(&app, "check vpn --engine podman", "");
    assert_eq!((code, app.params("check.app")), (0, json!({ "name": "vpn" })));
    let (code, _, err) = run(&app, "check vpn --engine dokcer", "");
    assert_eq!(code, 2, "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn templates_app(tag: &str, licensed: bool) -> Fake {
    Fake::start(tag, move |method, params, notes| match method {
        "templates.plan" => Ok(json!({
            "template": "postgres", "title": "PostgreSQL", "name": "postgres", "on": "Docker Engine", "stack": false,
            "lines": ["Creates and starts the container postgres from postgres:18.7-alpine, downloading what Docker Engine doesn't have."],
            "volumes": ["postgres-data"],
            "licenses": if licensed { json!([{ "name": "the PostgreSQL License", "url": "https://www.postgresql.org/about/licence/" }]) } else { json!([]) },
            "accepted": false,
        })),
        "templates.launch" => {
            assert_eq!(params["acceptLicense"], licensed);
            notes.send(json!({ "line": "Download postgres:18.7-alpine (8.2 s)" }));
            Ok(json!({
                "templateName": "PostgreSQL", "bind": "127.0.0.1", "ready": true,
                "ports": [{ "host": 5432, "container": 5432, "protocol": "tcp" }],
                "connections": [{ "label": "Connection string", "value": "postgresql://postgres:••••••••@localhost:5432/postgres", "secret": true }],
            }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn a_template_launch_shows_what_it_makes_asks_and_prints_how_to_connect() {
    let app = templates_app("templates", false);
    let (code, _, err) = run(&app, "templates launch postgres", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.contains("Launching PostgreSQL as postgres on Docker Engine:") && err.contains("Keeps its data in postgres-data."), "{err}");
    assert_eq!(app.methods(), ["templates.plan"], "nothing launches until yes");
    let (code, out, err) = run(&app, "templates launch postgres", "y\n");
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("Download postgres:18.7-alpine (8.2 s)"), "{err}");
    for part in [
        "Launched PostgreSQL as postgres on Docker Engine, and it's ready.",
        "Ports: 127.0.0.1:5432 -> 5432/tcp",
        "Connection string: postgresql://postgres:••••••••@",
    ] {
        assert!(out.contains(part), "{part} in {out}");
    }
}

#[test]
fn a_template_with_a_license_launches_only_once_its_accepted() {
    let app = templates_app("templates-license", true);
    let (code, _, err) = run(&app, "templates launch postgres --yes", "");
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("comes with the PostgreSQL License (https://www.postgresql.org/about/licence/)") && err.contains("Add --accept-license"), "{err}");
    let (code, _, _) = run(&app, "templates launch postgres --accept-license --yes", "");
    assert_eq!(code, 0);
    assert_eq!(app.methods().last().map(String::as_str), Some("templates.launch"));
}

#[test]
fn failures_from_the_app_keep_their_message_hint_and_exit_code() {
    let app = Fake::start("failures", |_, _, _| Err(Failure::not_found("There's no container named web.").with_hint("Did you mean shop-web-1?")));
    let (code, _, err) = run(&app, "logs web", "");
    assert_eq!(code, 5);
    assert_eq!(err, "Error: There's no container named web.\nDid you mean shop-web-1?\n");
    let (_, _, err) = run(&app, "logs web --json", "");
    assert_eq!(
        serde_json::from_str::<Value>(&err).unwrap(),
        json!({ "error": { "code": "notFound", "message": "There's no container named web.", "hint": "Did you mean shop-web-1?" } })
    );
}

#[test]
fn an_app_without_a_method_says_which_version_is_running() {
    let app = Fake::start("unknown-method", |_, _, _| Ok(json!(null)));
    let (mut ctx, _, _) = Ctx::test(&app.address, "");
    ctx.what = "quayside ports".into();
    let failure = ctx.call("nobody.has.this", json!({})).unwrap_err();
    assert_eq!(failure.message, "The Quayside that's running (9.9.9) doesn't have quayside ports yet.");
}

/// A reset says what goes, asks, and runs only after a yes.
fn reset_app(tag: &str) -> Fake {
    Fake::start(tag, |method, _, notes| match method {
        "reset.preview" => Ok(json!({
            "engine": "docker",
            "restart": "The Ubuntu WSL distro stops and starts again with Docker Engine.",
            "reason": null,
            "usage": [{ "kind": "images", "count": 4, "active": 1, "sizeBytes": 1_288_490_189u64 }],
            "networks": 0,
        })),
        "reset.run" => {
            notes.send(json!({ "line": "Deleting images, networks and the build cache…" }));
            notes.send(json!({ "line": "Docker Engine is running" }));
            Ok(json!({ "engine": "docker", "reset": true }))
        }
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn a_reset_asks_first_and_stops_at_no() {
    let app = reset_app("reset-no");
    let (code, _, err) = run(&app, "reset docker --everything", "n\n");
    assert_eq!(code, 7);
    assert!(err.starts_with("Resetting Docker Engine deletes 4 images (1.2 GB). Then: The Ubuntu WSL distro stops"), "{err}");
    assert!(err.contains("Delete everything on Docker Engine and reset it? [y/N] Error: Nothing was reset."), "{err}");
    assert_eq!(app.methods(), ["reset.preview"], "nothing ran");
}

#[test]
fn a_reset_runs_after_yes_and_shows_each_step() {
    let app = reset_app("reset-yes");
    let (code, out, err) = run(&app, "reset docker", "y\n");
    assert_eq!(code, 0);
    assert_eq!(out, "Reset Docker Engine.\n");
    assert!(err.contains("Reset Docker Engine? [y/N] Deleting images, networks and the build cache…\nDocker Engine is running\n"), "{err}");
    assert_eq!(app.params("reset.run"), json!({ "engine": "docker", "level": "system" }));
}

#[test]
fn a_reset_without_a_terminal_needs_yes() {
    let app = reset_app("reset-script");
    let (code, _, err) = run(&app, "reset docker", "");
    assert_eq!(code, 2);
    assert!(err.contains("There's no terminal to answer a question in. Add --yes to go ahead without one."), "{err}");
    assert_eq!(app.methods(), ["reset.preview"]);
    let (code, _, _) = run(&app, "reset docker --yes --json", "");
    assert_eq!(code, 0);
    assert_eq!(app.methods(), ["reset.preview", "reset.preview", "reset.run"]);
}

/// Volumes with their save points, and the jobs a save point, a backup and a restore run.
fn volumes_app(tag: &str) -> Fake {
    Fake::start(tag, |method, params, notes| {
        let now = 1_800_000_000_000_u64;
        let point = |id: &str, volume: &str, minutes: u64, trigger: Value| json!({ "id": id, "engine": "docker", "volume": volume, "createdMs": now - minutes * 60_000, "sizeBytes": 61_300_000, "trigger": trigger });
        let newest = point("quayside-sp-shop_pgdata-20270115-084000", "shop_pgdata", 26, json!({ "kind": "applyChanges", "app": "shop" }));
        match method {
            "volumes.list" => {
                let points = [
                    newest,
                    point("quayside-sp-shop_pgdata-20270112-090000", "shop_pgdata", 3 * 1_440, json!({ "kind": "manual" })),
                    point("quayside-sp-old_data-20270101-120000", "old_data", 14 * 1_440, json!({ "kind": "manual" })),
                ];
                let mine: Vec<Value> = points.into_iter().filter(|p| params["volume"].is_null() || p["volume"] == params["volume"]).collect();
                Ok(json!({
                    "engine": "docker", "engineName": "Docker Engine", "now": now, "usedBytes": 183_900_000, "automatic": true,
                    "volumes": ["shop_cache", "shop_pgdata"], "savePoints": mine,
                }))
            }
            "volumes.savePoint" => {
                notes.send(json!({ "line": "Copying shop_pgdata" }));
                Ok(point("quayside-sp-shop_pgdata-20270115-090600", "shop_pgdata", 0, json!({ "kind": "manual" })))
            }
            "volumes.backUp" => {
                notes.send(json!({ "line": "Compressing · 12 MB of 58 MB" }));
                Ok(json!({
                    "destination": { "kind": "folder", "file": "D:\\Backups\\shop_pgdata-20270115-091000.tar.zst" },
                    "bytes": 14_200_000, "tarBytes": 61_300_000, "encrypted": false,
                }))
            }
            "volumes.restorePlan" => Ok(json!({ "kind": "savePoint", "savePoint": newest, "missing": false, "stops": ["shop-db-1"], "now": now })),
            "volumes.restore" => {
                notes.send(json!({ "line": "Stopping shop-db-1" }));
                Ok(json!({ "kept": [{ "id": "quayside-sp-shop_pgdata-20270115-090700" }] }))
            }
            other => Err(Failure::failed(format!("unexpected {other}"))),
        }
    })
}

#[test]
fn volumes_list_each_volume_with_its_save_points_and_one_volumes_in_full() {
    let app = volumes_app("volumes");
    let words = |line: &str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let (code, out, _) = run(&app, "volumes", "");
    assert_eq!(code, 0);
    let rows: Vec<String> = out.lines().map(words).collect();
    assert_eq!(
        rows,
        [
            "VOLUME SAVE POINTS NEWEST WHY",
            "old_data (gone) 1 · 58 MB 14 days ago taken by you",
            "shop_cache none",
            "shop_pgdata 2 · 117 MB 26 min ago before Apply Changes to shop",
        ]
    );
    let (code, out, _) = run(&app, "volumes list shop_pgdata", "");
    assert_eq!(code, 0);
    let rows: Vec<String> = out.lines().map(words).collect();
    assert_eq!(
        rows,
        [
            "SAVE POINT TAKEN WHY SIZE",
            "quayside-sp-shop_pgdata-20270115-084000 26 min ago before Apply Changes to shop 58 MB",
            "quayside-sp-shop_pgdata-20270112-090000 3 days ago taken by you 58 MB",
        ]
    );
    assert_eq!(app.params("volumes.list"), json!({ "volume": null }));
    let (_, out, _) = run(&app, "volumes --json", "");
    let answer: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((answer["engine"].as_str(), answer["savePoints"].as_array().map(Vec::len)), (Some("docker"), Some(3)));
}

#[test]
fn a_save_point_holds_the_containers_as_asked_and_names_what_it_took() {
    let app = volumes_app("volumes-take");
    let (code, out, err) = run(&app, "volumes save-point shop_pgdata --stop --note before-migration", "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Took a save point of shop_pgdata: quayside-sp-shop_pgdata-20270115-090600 (58 MB).\n");
    assert_eq!(err, "Copying shop_pgdata\n");
    assert_eq!(app.params("volumes.savePoint"), json!({ "volume": "shop_pgdata", "hold": "stopped", "note": "before-migration" }));
    let (code, _, err) = run(&app, "volumes save-point shop_pgdata --stop --pause", "");
    assert_eq!((code, err.as_str()), (2, "Error: Choose --stop or --pause, not both.\n"));
}

#[test]
fn a_backup_needs_one_place_to_go_and_reads_a_folder_from_where_its_typed() {
    let app = volumes_app("volumes-backup");
    let (code, _, err) = run(&app, "volumes back-up shop_pgdata", "");
    assert_eq!((code, err.as_str()), (2, "Error: Say where the backup goes: --to <folder> or --registry <repository>.\n"));
    let (code, _, _) = run(&app, "volumes back-up shop_pgdata --to backups --registry ghcr.io/you/backups", "");
    assert_eq!(code, 2);
    assert!(app.methods().is_empty(), "nothing reached the app");
    let (code, out, err) = run(&app, "volumes back-up shop_pgdata --to backups", "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Backed up shop_pgdata to D:\\Backups\\shop_pgdata-20270115-091000.tar.zst (14 MB, 58 MB before compression).\n");
    let to = app.params("volumes.backUp")["to"].clone();
    assert_eq!(to["kind"], "folder");
    assert!(std::path::Path::new(to["folder"].as_str().unwrap()).is_absolute(), "the app runs elsewhere, so a relative folder is made whole: {to}");
}

#[test]
fn a_restore_says_what_it_replaces_asks_and_stops_at_no() {
    let app = volumes_app("volumes-restore-no");
    let (code, _, err) = run(&app, "volumes restore shop_pgdata", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(
        err.starts_with(
            "Restoring shop_pgdata replaces everything in it with its save point from 26 min ago (before Apply Changes to shop, 58 MB).\n\
             shop-db-1 stops while the data is copied, and starts again after.\n\
             Quayside keeps a save point of what's there now first, so this can be undone.\n"
        ),
        "{err}"
    );
    assert!(err.ends_with("Restore shop_pgdata? [y/N] Error: Nothing was restored.\n"), "{err}");
    assert_eq!(app.methods(), ["volumes.restorePlan"], "nothing was restored");
}

#[test]
fn a_restore_runs_after_yes_and_names_the_save_point_that_undoes_it() {
    let app = volumes_app("volumes-restore-yes");
    let (code, out, err) = run(&app, "volumes restore shop_pgdata", "y\n");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Restored shop_pgdata. What was there before is in the save point quayside-sp-shop_pgdata-20270115-090700.\n");
    assert!(err.ends_with("Restore shop_pgdata? [y/N] Stopping shop-db-1\n"), "{err}");
    assert_eq!(
        app.params("volumes.restore"),
        json!({ "volume": "shop_pgdata", "savePoint": "quayside-sp-shop_pgdata-20270115-084000", "backup": null, "passphrase": null })
    );
}

#[test]
fn a_restore_without_a_terminal_needs_yes() {
    let app = volumes_app("volumes-restore-script");
    let (code, _, err) = run(&app, "volumes restore shop_pgdata", "");
    assert_eq!(code, 2);
    assert!(err.contains("There's no terminal to answer a question in. Add --yes to go ahead without one."), "{err}");
    assert_eq!(app.methods(), ["volumes.restorePlan"]);
    let (code, out, _) = run(&app, "volumes restore shop_pgdata --yes --json", "");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["kept"][0]["id"], "quayside-sp-shop_pgdata-20270115-090700");
    let (code, _, err) = run(&app, "volumes restore shop_pgdata --backup D:\\Backups\\gone.tar.zst --yes", "");
    assert_eq!((code, err.as_str()), (5, "Error: There's no backup file at D:\\Backups\\gone.tar.zst.\n"));
}

#[test]
fn a_sandbox_shows_what_it_reaches_before_its_first_start() {
    let app = Fake::start("sandbox", |method, params, _| match (method, params.get("approve").and_then(Value::as_str)) {
        ("sandbox.start", None) => Ok(
            json!({ "needsReview": true, "name": "untrusted-pr", "fingerprint": "f00d", "reach": ["No network: it can't reach the internet, this computer or other containers.", "Reads C:\\src\\pr as /work (read-only)."] }),
        ),
        ("sandbox.start", Some("f00d")) => Ok(json!({ "started": true, "sandbox": { "name": "untrusted-pr", "status": "running" } })),
        _ => Err(Failure::failed("unexpected")),
    });
    let (code, _, err) = run(&app, "sandbox start untrusted-pr", "n\n");
    assert_eq!(code, 7);
    assert!(
        err.contains("untrusted-pr hasn't been approved yet. Here's what it can reach:\n  No network:") && err.contains("Approve this and start it? [y/N]"),
        "{err}"
    );
    let (code, out, _) = run(&app, "sandbox start untrusted-pr", "yes\n");
    assert_eq!((code, out.as_str()), (0, "Started untrusted-pr.\n"));
    assert_eq!(app.calls.lock().unwrap().last().unwrap().1, json!({ "sandbox": "untrusted-pr", "approve": "f00d" }));
}

#[test]
fn a_start_shows_each_step_and_fails_when_its_install_does() {
    let app = Fake::start("sandbox-install", |method, _, notes| match method {
        "sandbox.start" => {
            for (step, state) in [("pull", "running"), ("pull", "done"), ("install", "running")] {
                notes.send(json!({ "step": step, "state": state }));
            }
            notes.send(json!({ "step": "install", "state": "running", "text": "npm error code E403" }));
            notes.send(json!({ "step": "install", "state": "failed", "text": "npm error 403 Forbidden" }));
            Ok(json!({ "started": true, "sandbox": { "name": "claude-review", "status": "running" }, "installError": "npm error 403 Forbidden" }))
        }
        _ => Err(Failure::failed("unexpected")),
    });
    let (code, out, err) = run(&app, "sandbox start claude-review", "");
    assert_eq!((code, out.as_str()), (1, "Started claude-review.\n"));
    assert!(err.contains("Pulling the image…\nRunning its install command…\n  npm error code E403\n  npm error 403 Forbidden\n"), "{err}");
    assert!(err.contains("Its install command didn't finish: npm error 403 Forbidden"), "{err}");
}

#[test]
fn a_new_sandbox_from_a_preset_says_what_it_needs_before_it_starts() {
    let app = Fake::start("sandbox-new", |method, params, notes| match method {
        "sandbox.new" => {
            notes.send(json!({ "text": "Checking that runsc gives a container its own kernel…" }));
            Ok(json!({ "sandbox": { "name": params["name"], "preset": params["preset"] }, "missingKeys": ["ANTHROPIC_API_KEY"] }))
        }
        _ => Err(Failure::failed("unexpected")),
    });
    let (code, out, err) = run(&app, "sandbox new claude-shop --preset claude-code --folder .", "");
    assert_eq!((code, out.as_str()), (0, "Made claude-shop from the Claude Code preset.\n"));
    assert!(err.contains("Checking that runsc gives a container its own kernel…"), "{err}");
    assert!(err.contains("ANTHROPIC_API_KEY isn't saved yet.") && err.contains("quayside sandbox start claude-shop"), "{err}");
    let folder = app.params("sandbox.new")["folder"].as_str().unwrap().to_string();
    assert!(std::path::Path::new(&folder).is_absolute() && !folder.starts_with(r"\\?\"), "the app gets a full path: {folder}");
    let (code, _, err) = run(&app, "sandbox new scratch --folder no-such-folder-here", "");
    assert_eq!(code, protocol::exit::NOT_FOUND);
    assert!(err.contains("There's no folder at no-such-folder-here."), "{err}");
    assert_eq!(app.methods(), ["sandbox.new"], "a missing folder stops before the app is asked");
}

#[test]
fn expose_prints_the_address_to_open() {
    let app = Fake::start("sandbox-expose", |method, params, _| match method {
        "sandbox.expose" if params["close"] == json!(true) => Ok(json!({ "sandbox": "claude-shop", "port": 5173, "closed": true })),
        "sandbox.expose" => Ok(json!({ "sandbox": "claude-shop", "port": 5173, "hostPort": 15173, "url": "http://127.0.0.1:15173", "open": false })),
        _ => Err(Failure::failed("unexpected")),
    });
    let (code, out, err) = run(&app, "sandbox expose claude-shop 5173 --host-port 15173", "");
    assert_eq!((code, out.as_str()), (0, "Port 5173 of claude-shop answers at http://127.0.0.1:15173\n"));
    assert!(err.contains("It opens when claude-shop starts.") && err.contains("listen on 0.0.0.0"), "{err}");
    assert_eq!(app.params("sandbox.expose"), json!({ "sandbox": "claude-shop", "port": 5173, "hostPort": 15173, "close": false }));
    let (code, out, _) = run(&app, "sandbox expose claude-shop 5173 --close", "");
    assert_eq!((code, out.as_str()), (0, "Closed port 5173 of claude-shop.\n"));
    let (code, _, err) = run(&app, "sandbox expose claude-shop http", "");
    assert_eq!(code, protocol::exit::USAGE);
    assert!(err.contains("The port is a number from 1 to 65535."), "{err}");
}

#[test]
fn a_flight_record_prints_its_summary_then_markdown_or_json_when_asked() {
    let app = Fake::start("sandbox-record", |method, params, _| match (method, params["format"].as_str()) {
        ("sandbox.record", Some("summary")) => Ok(json!({
            "sandbox": "claude-shop",
            "recording": true,
            "summary": { "commands": 2, "failedCommands": 1, "toolCalls": 3, "requests": 40, "denied": 2, "bytes": 9, "hosts": [{ "host": "api.anthropic.com", "requests": 38, "denied": 0, "bytes": 9 }], "filesChanged": 7 },
            "events": [{ "kind": "command", "atMs": 1_798_491_581_000u64, "by": "You, from the command line", "command": "npm test", "exitCode": 1, "durationMs": 1400 }],
        })),
        ("sandbox.record", Some("markdown")) => Ok(json!({ "markdown": "# claude-shop\n" })),
        ("sandbox.record", Some("json")) => Ok(json!({ "sandbox": "claude-shop", "events": [] })),
        _ => Err(Failure::failed("unexpected")),
    });
    let (code, out, _) = run(&app, "sandbox record claude-shop -n 5", "");
    assert_eq!(code, 0);
    assert!(
        out.starts_with(
            "claude-shop: recording now.\n2 commands (1 failed), 3 agent tool calls.\n40 requests through the gateway, 2 refused. 7 file changes.\nBusiest hosts: api.anthropic.com (38).\n"
        ),
        "{out}"
    );
    assert!(out.contains("npm test"), "{out}");
    assert_eq!(app.params("sandbox.record")["last"], 5);
    let (code, out, _) = run(&app, "sandbox record claude-shop --markdown", "");
    assert_eq!((code, out.as_str()), (0, "# claude-shop\n"));
    let (code, out, _) = run(&app, "sandbox record claude-shop --json", "");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["sandbox"], "claude-shop");
}

#[test]
fn exec_passes_output_through_and_exits_with_the_commands_code() {
    let app = Fake::start("exec", |_, params, notes| {
        assert_eq!(params["command"], json!(["sh", "-c", "echo hi; exit 3"]));
        notes.send(json!({ "stream": "stdout", "text": "hi\n" }));
        notes.send(json!({ "stream": "stderr", "text": "oops\n" }));
        Ok(json!({ "sandbox": "box", "exitCode": 3 }))
    });
    let args: Vec<String> = ["sandbox", "exec", "box", "--", "sh", "-c", "echo hi; exit 3"].map(String::from).to_vec();
    let (mut ctx, stdout, stderr) = Ctx::test(&app.address, "");
    assert_eq!(run_with(&args, &mut ctx), 3);
    assert_eq!((stdout.text(), stderr.text()), ("hi\n".to_string(), "oops\n".to_string()));
}

#[test]
fn completion_offers_commands_options_and_the_apps_names() {
    let app = Fake::start("complete", |method, _, _| match method {
        "containers.names" => Ok(json!([["web", "nginx:1.27"], ["worker", "python:3.13"], ["db", "postgres:17"]])),
        _ => Ok(json!([])),
    });
    let complete = |line: &str| {
        let mut args: Vec<String> = vec!["__complete".into(), "fish".into(), "--".into()];
        args.extend(line.split(' ').map(String::from));
        let (mut ctx, stdout, _) = Ctx::test(&app.address, "");
        assert_eq!(run_with(&args, &mut ctx), 0);
        stdout.text()
    };
    assert!(complete("st").starts_with("status\tWhether Quayside is running"), "{}", complete("st"));
    assert_eq!(complete("logs w"), "web\tnginx:1.27\nworker\tpython:3.13\n");
    assert!(complete("logs web --f").starts_with("--follow\t"), "{}", complete("logs web --f"));
    assert_eq!(
        complete("sandbox st"),
        "start\tStart a sandbox; the first time, read what it can reach and approve it\nstop\tStop a sandbox; its files stay on its disk\n"
    );
    assert_eq!(complete("completions z"), "zsh\n");
    assert_eq!(complete("update check --channel p"), "preview\n");
    let engines = complete("engine use ");
    assert!(engines.contains("docker\tDocker Engine"), "{engines}");
    let away = nobody("complete-away");
    let (mut ctx, stdout, _) = Ctx::test(&away.address, "");
    assert_eq!(run_with(&["__complete".into(), "bash".into(), "--".into(), "logs".into(), String::new()], &mut ctx), 0);
    assert_eq!(stdout.text(), "", "with Quayside closed there's nothing to offer, and it isn't started");
}

#[test]
fn every_shell_gets_a_script_that_calls_back() {
    let away = nobody("scripts");
    for shell in super::complete::SHELLS {
        let (code, out, _) = run(&away, &format!("completions {shell}"), "");
        assert_eq!(code, 0, "{shell}");
        assert!(out.contains("quayside __complete") && out.contains("--at"), "{shell}: {out}");
    }
    let (code, _, err) = run(&away, "completions tcsh", "");
    assert_eq!(code, 2);
    assert!(err.contains("<shell> is one of bash, zsh, fish or powershell, not tcsh."), "{err}");
}

#[test]
fn hanging_up_cancels_the_request() {
    let address = pipe::test_address("hang-up");
    let cancelled = Arc::new(AtomicBool::new(false));
    let seen = cancelled.clone();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    runtime.block_on(async move {
        let mut listener = pipe::Listener::bind_named(&address).await.unwrap();
        let server = tokio::spawn(async move {
            let stream = listener.accept().await.unwrap().unwrap();
            serve_one(stream, "9.9.9", move |_, _, notes, cancel| {
                Some(async move {
                    while notes.send(json!({ "lines": ["tick"] })) && !cancel.is_cancelled() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    seen.store(cancel.is_cancelled(), Ordering::SeqCst);
                    Err(Failure::interrupted())
                })
            })
            .await
        });
        let client = pipe::connect_named(&address).await.unwrap();
        let (read, mut write) = tokio::io::split(client);
        write.write_all(protocol::request(1, "logs", &json!({})).as_bytes()).await.unwrap();
        let mut lines = BufReader::new(read).lines();
        assert!(lines.next_line().await.unwrap().unwrap().contains("tick"), "notes arrive while it runs");
        drop(lines);
        drop(write);
        let served = tokio::time::timeout(Duration::from_secs(10), server).await.unwrap().unwrap().unwrap();
        assert!(served.gone, "the client left before the answer");
    });
    assert!(cancelled.load(Ordering::SeqCst), "the work saw the cancellation");
}

#[test]
fn a_round_trip_takes_milliseconds() {
    let app = Fake::start("latency", |_, _, _| Ok(json!({ "features": [] })));
    let (mut ctx, _, _) = Ctx::test(&app.address, "");
    let mut times: Vec<Duration> = (0..30)
        .map(|_| {
            let started = Instant::now();
            ctx.call("features.list", json!({})).unwrap();
            started.elapsed()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    println!("control channel round trip: median {median:?}, slowest {:?}", times[times.len() - 1]);
    // Connecting, the request and the answer; the median holds even when every test runs at once.
    assert!(median < Duration::from_millis(25), "median round trip {median:?}");
}

/// Quayside's cluster in containers on Docker Engine, running, as `cluster.status` reports it.
fn running_cluster() -> Value {
    json!({
        "support": "available", "state": "running", "kind": "k3d", "engine": "docker",
        "runtimes": [{ "kind": "wsl", "engine": null, "support": "available" }, { "kind": "k3d", "engine": "docker", "support": "available" }],
        "version": "v1.36.8+k3s1", "versionStatus": "supported", "upgrades": ["v1.37.4+k3s1"],
        "metrics": true, "agents": 1, "ports": [{ "host": 8080, "cluster": 80 }], "port": 6550,
        "context": "quayside", "inKubeconfig": true, "addContext": true, "error": null,
    })
}

fn no_cluster() -> Value {
    json!({
        "support": "available", "state": "notInstalled", "kind": null, "engine": null,
        "runtimes": [{ "kind": "k3d", "engine": "docker", "support": "available" }],
        "version": "v1.37.4+k3s1", "versionStatus": "supported", "upgrades": [], "metrics": false, "agents": 0, "ports": [], "port": 6443,
        "inKubeconfig": false, "addContext": true,
    })
}

/// A stand-in for the app's side of `quayside cluster`, with the cluster in state `before`.
fn cluster_app(tag: &str, before: Value) -> Fake {
    Fake::start(tag, move |method, params, notes| match method {
        "cluster.status" => Ok(before.clone()),
        "cluster.plan" => Ok(json!({
            "request": { "kind": "k3d", "version": "v1.36.8+k3s1", "metrics": params["metrics"], "addContext": true, "location": null, "agents": params["agents"], "ports": params["ports"] },
            "engine": "docker",
            "lines": [
                "Downloads k3d 5.9.0 into Quayside's tools folder, checked against a pinned checksum.",
                "Publishes the API server on 127.0.0.1:6550 and 127.0.0.1:8080 to port 80, reachable from this computer only.",
            ],
            "problems": [],
        })),
        "cluster.setup" | "cluster.upgrade" => {
            notes.send(json!({ "line": "Create 1 server and 1 agent on k3s v1.36.8+k3s1…" }));
            notes.send(json!({ "line": "  1 server and 1 agent on Docker Engine, API server on 127.0.0.1:6550 (41.0 s)" }));
            Ok(running_cluster())
        }
        "cluster.start" | "cluster.reset" => {
            notes.send(json!({ "line": "Starting cluster 'quayside'" }));
            Ok(running_cluster())
        }
        "cluster.load" => Ok(json!({ "image": params["image"], "loaded": true })),
        "cluster.stop" => Ok(json!({ "state": "stopped" })),
        "cluster.remove" => Ok(json!({ "state": "notInstalled" })),
        other => Err(Failure::failed(format!("unexpected {other}"))),
    })
}

#[test]
fn cluster_status_says_where_it_runs_and_how_kubectl_reaches_it() {
    let app = cluster_app("cluster-status", running_cluster());
    let (code, out, _) = run(&app, "cluster", "");
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "Quayside's cluster is running, in containers on Docker Engine.\n\
         k3s v1.36.8+k3s1, supported upstream. v1.37.4+k3s1 is out: quayside cluster upgrade\n\
         1 server and 1 agent · API server on 127.0.0.1:6550 · kubectl context quayside · metrics-server on\n\
         LoadBalancer ports: 127.0.0.1:8080 -> 80\n"
    );
    let (code, out, _) = run(&app, "cluster status --json", "");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["kind"], "k3d");
}

#[test]
fn a_cluster_that_isnt_set_up_says_how_and_nothing_else_runs() {
    let app = cluster_app("cluster-none", no_cluster());
    let (code, out, _) = run(&app, "cluster", "");
    assert_eq!((code, out.as_str()), (0, "Quayside's cluster isn't set up. It can run in containers on Docker Engine: quayside cluster setup\n"));
    for line in ["cluster start", "cluster stop", "cluster upgrade -y", "cluster reset -y", "cluster remove -y", "cluster load web:dev"] {
        let (code, _, err) = run(&app, line, "");
        assert_eq!(code, 5, "{line}");
        assert_eq!(err, "Error: Quayside's cluster isn't set up.\nSet it up with quayside cluster setup.\n", "{line}");
    }
    assert!(app.methods().iter().all(|m| m == "cluster.status"), "nothing ran: {:?}", app.methods());
    let reason = "Apple's containers can't run the privileged containers k3s needs. Choose Docker Engine or Podman to run Quayside's cluster.";
    let apple = cluster_app(
        "cluster-apple",
        json!({ "support": "unsupported", "reason": reason, "state": "notInstalled", "runtimes": [{ "kind": "k3d", "engine": "apple", "support": "unsupported", "reason": reason }] }),
    );
    let (code, out, _) = run(&apple, "cluster", "");
    assert_eq!((code, out), (6, format!("Quayside's cluster can't run here. {reason}\n")));
}

#[test]
fn cluster_setup_says_what_it_makes_asks_and_shows_each_step() {
    let app = cluster_app("cluster-setup", no_cluster());
    let (code, _, err) = run(&app, "cluster setup --agents 1 --ports 8080:80", "n\n");
    assert_eq!(code, 7, "{err}");
    assert!(err.starts_with("Setting up Quayside's cluster in containers on Docker Engine, on k3s v1.36.8+k3s1:\n  Downloads k3d 5.9.0"), "{err}");
    assert!(err.ends_with("Set it up? [y/N] Error: Nothing was set up.\n"), "{err}");
    let asked = json!({ "kind": null, "version": null, "agents": 1, "ports": [{ "host": 8080, "cluster": 80 }], "location": null, "metrics": true, "addContext": null });
    assert_eq!(app.params("cluster.plan"), asked, "what it leaves out, Quayside fills in as Settings does");
    assert_eq!(app.methods(), ["cluster.plan"], "nothing is made until yes");
    let (code, out, err) = run(&app, "cluster setup --agents 1 --ports 8080:80", "y\n");
    assert_eq!(code, 0, "{err}");
    assert!(err.ends_with("Set it up? [y/N] Create 1 server and 1 agent on k3s v1.36.8+k3s1…\n  1 server and 1 agent on Docker Engine, API server on 127.0.0.1:6550 (41.0 s)\n"), "{err}");
    assert_eq!(
        out,
        "Quayside's cluster is running in containers on Docker Engine, with its API server on https://127.0.0.1:6550.\n\
         kubectl reaches it as the quayside context: kubectl --context quayside get nodes\n"
    );
    assert_eq!(app.params("cluster.setup")["ports"], json!([{ "host": 8080, "cluster": 80 }]), "it makes what the plan showed");
}

#[test]
fn cluster_setup_options_are_checked_before_quayside_is_asked() {
    let away = nobody("cluster-options");
    for (line, says) in [
        ("cluster setup --in vm", "--in is one of containers or wsl, not vm."),
        ("cluster setup --agents 3", "--agents takes a whole number from 0 to 2."),
        ("cluster setup --ports 8080", "--ports takes pairs of ports, like 8080:80,8443:443, not 8080."),
        ("cluster setup --in wsl --agents 1", "A cluster in a WSL distro has one node and no load balancer"),
        ("cluster setup --in containers --location D:\\k3s", "--location is for a cluster in a WSL distro."),
        ("cluster setup --version 1.2", "Quayside's cluster can't run k3s 1.2."),
    ] {
        let (code, _, err) = run(&away, line, "");
        assert_eq!(code, 2, "{line}: {err}");
        assert!(err.contains(says), "{line}: {err}");
    }
    assert!(away.methods().is_empty());
}

#[test]
fn cluster_upgrade_goes_to_the_newest_and_refuses_one_it_cant() {
    let app = cluster_app("cluster-upgrade", running_cluster());
    let (code, _, err) = run(&app, "cluster upgrade v1.36.8+k3s1 -y", "");
    assert_eq!((code, err.as_str()), (2, "Error: Quayside's cluster can't move from k3s v1.36.8+k3s1 to v1.36.8+k3s1.\nIt can move to v1.37.4+k3s1.\n"));
    let (code, out, err) = run(&app, "cluster upgrade", "y\n");
    assert_eq!(code, 0, "{err}");
    assert!(err.starts_with("Upgrading Quayside's cluster from k3s v1.36.8+k3s1 to v1.37.4+k3s1. Quayside makes its containers again"), "{err}");
    assert!(err.contains("Upgrade to v1.37.4+k3s1? [y/N] "), "{err}");
    assert_eq!(out, "Quayside's cluster runs k3s v1.37.4+k3s1.\n");
    assert_eq!(app.params("cluster.upgrade"), json!({ "version": "v1.37.4+k3s1" }));
}

#[test]
fn cluster_reset_and_remove_ask_first_and_a_script_needs_yes() {
    let app = cluster_app("cluster-reset", running_cluster());
    let (code, _, err) = run(&app, "cluster remove", "");
    assert_eq!(code, 2);
    assert!(err.starts_with("Quayside deletes the cluster's containers on Docker Engine and their volumes"), "{err}");
    assert!(err.ends_with("There's no terminal to answer a question in. Add --yes to go ahead without one.\n"), "{err}");
    let (code, _, err) = run(&app, "cluster reset --everything", "n\n");
    assert_eq!(code, 7);
    assert!(err.contains("It then makes the cluster again on k3s v1.36.8+k3s1, empty, with metrics-server.\n"), "{err}");
    assert!(err.ends_with("Delete everything in Quayside's cluster? [y/N] Error: Nothing was reset.\n"), "{err}");
    assert!(app.methods().iter().all(|m| m == "cluster.status"), "nothing ran: {:?}", app.methods());
    let (code, out, err) = run(&app, "cluster reset", "y\n");
    assert_eq!((code, out.as_str()), (0, "Reset Quayside's cluster. It's running.\n"));
    assert!(err.ends_with("Reset the cluster's system? [y/N] Starting cluster 'quayside'\n"), "{err}");
    assert_eq!(app.params("cluster.reset"), json!({ "level": "system" }));
    let (code, out, _) = run(&app, "cluster remove --yes --json", "");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["state"], "notInstalled");
}

#[test]
fn cluster_start_stop_and_load_pass_what_happens_on() {
    let mut stopped = running_cluster();
    stopped["state"] = json!("stopped");
    let app = cluster_app("cluster-start", stopped);
    let (code, out, err) = run(&app, "cluster start", "");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "Quayside's cluster is running, in containers on Docker Engine.\n", "Starting cluster 'quayside'\n"));
    let (code, out, _) = run(&app, "cluster load web:dev", "");
    assert_eq!((code, out.as_str()), (0, "web:dev is in Quayside's cluster. A pod runs it with imagePullPolicy: IfNotPresent or Never.\n"));
    assert_eq!(app.params("cluster.load"), json!({ "image": "web:dev" }));
    let (code, out, _) = run(&app, "cluster stop", "");
    assert_eq!((code, out.as_str()), (0, "Stopped Quayside's cluster. Its workloads and data stay, and quayside cluster start starts it again.\n"));
}

#[test]
fn a_cluster_that_cant_start_says_why_and_start_brings_its_network_back() {
    let mut pruned = running_cluster();
    pruned["state"] = json!("stopped");
    pruned["damage"] = json!({ "kind": "network", "network": "k3d-quayside" });
    pruned["error"] = json!("Its network, k3d-quayside, was removed, so it can't start. Start makes it again as k3d made it.");
    let app = cluster_app("cluster-pruned", pruned);
    let (code, out, _) = run(&app, "cluster", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("Quayside's cluster is stopped, in containers on Docker Engine.\n"), "{out}");
    assert!(
        out.ends_with(
            "Its network, k3d-quayside, was removed, so it can't start as it is. quayside cluster start makes it again as k3d made it, then starts it.\n"
        ),
        "{out}"
    );
    assert!(!out.contains("Last error"), "the reason, once: {out}");
    let (code, out, _) = run(&app, "cluster start", "");
    assert_eq!((code, out.as_str()), (0, "Quayside's cluster is running, in containers on Docker Engine.\n"));
    assert_eq!(app.methods().last().map(String::as_str), Some("cluster.start"), "the app makes the network again as it starts");

    let mut gone = running_cluster();
    gone["state"] = json!("failed");
    gone["damage"] =
        json!({ "kind": "parts", "containers": ["k3d-quayside-server-0"], "volumes": ["k3d-quayside-server-0-data", "k3d-quayside-server-0-node"] });
    let app = cluster_app("cluster-parts", gone);
    let (code, out, _) = run(&app, "cluster", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("Quayside's cluster can't start, in containers on Docker Engine.\n"), "{out}");
    let why = "It can't start: k3d-quayside-server-0 and the volumes k3d-quayside-server-0-data and k3d-quayside-server-0-node are gone. quayside cluster reset --everything makes it again, empty.";
    assert!(out.ends_with(&format!("{why}\n")), "{out}");
    let (code, _, err) = run(&app, "cluster start", "");
    assert_eq!((code, err), (1, format!("Error: {why}\n")));
    assert!(app.methods().iter().all(|m| m == "cluster.status"), "nothing ran: {:?}", app.methods());

    let unregistered = json!({
        "support": "available", "state": "notInstalled", "kind": null, "engine": null, "runtimes": [{ "kind": "wsl", "engine": null, "support": "available" }],
        "damage": { "kind": "unregistered", "distro": "quayside-k3s" },
    });
    let app = cluster_app("cluster-unregistered", unregistered);
    let (code, out, _) = run(&app, "cluster", "");
    assert_eq!(
        (code, out.as_str()),
        (
            0,
            "Quayside's cluster can't start: its WSL distro, quayside-k3s, was removed outside Quayside, and what the cluster stored with it. Set it up again: quayside cluster setup\n"
        )
    );
    let (code, _, err) = run(&app, "cluster start", "");
    assert_eq!(
        (code, err.as_str()),
        (
            5,
            "Error: Quayside's cluster can't start: its WSL distro, quayside-k3s, was removed outside Quayside.\nSet it up again with quayside cluster setup.\n"
        )
    );
}

#[test]
fn cluster_versions_need_no_quayside() {
    let away = nobody("cluster-versions");
    let (code, out, _) = run(&away, "cluster versions", "");
    assert_eq!(code, 0);
    assert!(out.starts_with("VERSION") && out.contains(&format!("{} (default)", crate::kube::versions::default_version())), "{out}");
    let (_, out, _) = run(&away, "cluster versions --json", "");
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap().as_array().unwrap().len(), crate::kube::versions::RELEASES.len());
    assert!(away.methods().is_empty());
}
