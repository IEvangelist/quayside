//! `quayside remote`: remote engines, as Settings > Engines > Remote engines keeps them. `remote`
//! lists them with their state, `test` runs Add Remote Engine's connection test, `add` tests one
//! and saves it, and `remove` forgets one after asking. A host key nothing here trusts yet is shown
//! by its fingerprint, and trusted only once you say so, or when `--host-key` names that one.

use serde_json::{Value, json};

use super::engine::remote_named;
use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, steps},
    engine::remote::{self, RemoteEngine, uri},
    telemetry::Caller,
};

const ENGINE: Arg = Arg::positional("engine", "A remote engine's name").complete(Complete::App("remote.names"));
const PODMAN: Arg = Arg::flag("podman", None, "The host runs Podman rather than Docker Engine");
const KEY: Arg = Arg::value("key", None, "<file>", "Sign in with this key file rather than the SSH agent").complete(Complete::Files);
const HOST_KEY: Arg = Arg::value("host-key", None, "<fingerprint>", "Trust the host's key when it's this one (SHA256:…), without asking");

const LIST: Command = Command {
    name: "list",
    summary: "List remote engines with their state",
    run: Some(list),
    examples: &[("quayside remote", "Each remote engine, whether it answers and how long a round trip takes")],
    ..Command::EMPTY
};

const TEST: Command = Command {
    name: "test",
    summary: "Test the connection to a remote engine, step by step",
    args: &[
        Arg::positional("engine", "A saved remote engine's name, or a host: build-box, dev@build-box or ssh://dev@build-box:2222")
            .complete(Complete::App("remote.names")),
        PODMAN,
        KEY,
        HOST_KEY,
    ],
    run: Some(test),
    examples: &[
        ("quayside remote test build-box", "Test the saved engine build-box"),
        ("quayside remote test ssh://dev@10.0.0.5:2222 --podman", "Test a host before adding it"),
    ],
    ..Command::EMPTY
};

const ADD: Command = Command {
    name: "add",
    summary: "Test a host's engine and save it as a remote engine",
    args: &[
        Arg::positional("name", "What to call it, like build-box"),
        Arg::positional("host", "The host: build-box, dev@build-box or ssh://dev@build-box:2222"),
        PODMAN,
        KEY,
        HOST_KEY,
        Arg::flag("use", None, "Switch Quayside to it once it's added"),
    ],
    run: Some(add),
    examples: &[
        ("quayside remote add build-box dev@build-box.lan", "Test Docker Engine on build-box.lan over SSH, then add it"),
        ("quayside remote add nas ssh://admin@nas:2222 --podman --use", "Add Podman on nas and switch to it"),
    ],
    ..Command::EMPTY
};

const REMOVE: Command = Command {
    name: "remove",
    summary: "Forget a remote engine; nothing on its host changes",
    args: &[ENGINE, Arg::flag("yes", Some('y'), "Go ahead without asking")],
    run: Some(forget),
    examples: &[("quayside remote remove build-box", "Say what goes, ask, then forget build-box")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "remote",
    summary: "List, test, add and remove remote engines",
    order: 22,
    subcommands: &[LIST, TEST, ADD, REMOVE],
    default: Some("list"),
    methods: &[
        Method { name: "remote.list", handler: engines },
        Method { name: "remote.names", handler: names },
        Method { name: "remote.draft", handler: draft_of },
        Method { name: "remote.test", handler: test_one },
        Method { name: "remote.trust", handler: trust },
        Method { name: "remote.add", handler: add_one },
        Method { name: "remote.remove", handler: remove_one },
    ],
    examples: &[
        ("quayside remote", "Each remote engine with its state"),
        ("quayside remote add build-box dev@build-box.lan", "Test and add Docker Engine on build-box.lan"),
        ("quayside engine use build-box", "Switch Quayside to it"),
    ],
    ..Command::EMPTY
};

/// A remote engine's state as a lamp: in use, answering, or why it doesn't.
fn lamp(view: &Value, active: Option<&str>) -> (Tone, String) {
    if active.is_some_and(|a| view["id"] == a) {
        return (Tone::Run, "in use".into());
    }
    let state = &view["info"]["state"];
    match state["kind"].as_str() {
        Some("ready") => (Tone::Ok, "answers".into()),
        _ if view["checkedMs"].is_null() => (Tone::Off, "not checked".into()),
        Some("unreachable") => (Tone::Bad, "doesn't answer".into()),
        _ => (Tone::Warn, "not ready".into()),
    }
}

fn list(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    if ctx.out.err_tty && !ctx.json {
        ctx.out.progress("Checking each remote engine…");
    }
    let answer = ctx.call("remote.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let engines = answer["engines"].as_array().cloned().unwrap_or_default();
    if engines.is_empty() {
        ctx.out.progress_done();
        if ctx.out.tty {
            ctx.out.say("There are no remote engines. quayside remote add <name> <host> adds one.");
        }
        return Ok(exit::OK);
    }
    let active = answer["active"].as_str();
    let rows: Vec<Vec<Cell>> = engines
        .iter()
        .map(|e| {
            let (tone, word) = lamp(e, active);
            let kind = if e["kind"] == "podman" { "Podman" } else { "Docker Engine" };
            let version = e["info"]["state"]["version"].as_str().unwrap_or_default();
            let ms = e["latency"]["ms"].as_u64().map(|ms| format!("{ms} ms")).unwrap_or_default();
            vec![
                Cell::from(e["name"].as_str().unwrap_or_default()),
                Cell::from(kind),
                Cell::from(e["label"].as_str().unwrap_or_default()),
                Cell::lamp(tone, word),
                Cell::from(version),
                Cell::from(ms),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "ENGINE", "HOST", "STATE", "VERSION", "ROUND TRIP"], &rows, Some(2));
    for e in &engines {
        if let Some(reason) = e["info"]["state"]["reason"].as_str().filter(|_| !e["checkedMs"].is_null()) {
            ctx.out.tell(format!("{}: {reason}", e["name"].as_str().unwrap_or_default()));
        }
    }
    Ok(exit::OK)
}

/// What Add Remote Engine sends for a host someone typed.
pub fn draft(name: &str, host: &str, parsed: &Parsed) -> Result<Value, Failure> {
    let typed = uri::parse(host)?;
    let identity = match parsed.value("key") {
        Some(key) => {
            let path = std::path::absolute(key).map_err(|e| Failure::usage(format!("{key} isn't a path: {e}")))?;
            if !path.is_file() {
                return Err(Failure::not_found(format!("There's no key file at {}.", path.display())));
            }
            json!({ "kind": "key", "path": path })
        }
        None => json!({ "kind": "agent" }),
    };
    let kind = if parsed.flag("podman") { "podman" } else { "docker" };
    Ok(json!({ "name": name, "kind": kind, "host": typed.host, "user": typed.user, "port": typed.port, "identity": identity }))
}

/// Runs the connection test, printing each step as it settles. When the host offers a key nothing
/// trusts yet, it shows the key, trusts it once you say so (or `--host-key` names it), and tests
/// again. Returns the last report.
fn tested(ctx: &mut Ctx, draft: &Value, parsed: &Parsed) -> Result<Value, Failure> {
    let json = ctx.json;
    let mut trusted = false;
    loop {
        let mut shown = steps::Steps::default();
        let report = ctx.follow("remote.test", json!({ "draft": draft }), |out, note| {
            if !json {
                shown.show(out, &note["report"]["steps"]);
            }
        })?;
        if !json {
            shown.show(&mut ctx.out, &report["steps"]);
        }
        let offered = &report["hostKey"];
        if trusted || report["verdict"]["next"] != "trust" || offered.is_null() {
            return Ok(report);
        }
        let fingerprint = offered["fingerprint"].as_str().unwrap_or_default().to_string();
        let host = offered["host"].as_str().or(draft["host"].as_str()).unwrap_or_default().to_string();
        match parsed.value("host-key") {
            Some(given) if given.trim() == fingerprint => {}
            Some(_) => {
                return Err(Failure::declined(format!("{host}'s host key is {fingerprint}, not the one --host-key gives, so Quayside didn't trust it.")));
            }
            None => {
                if !json {
                    ctx.out.tell(format!("{host} offered the {} host key {fingerprint}.", offered["keyType"].as_str().unwrap_or("SSH")));
                }
                if !ctx.confirm(&format!("Trust {host}'s host key?"), "--host-key <fingerprint>")? {
                    return Err(Failure::declined(format!("Quayside didn't trust {host}'s host key.")));
                }
            }
        }
        ctx.call("remote.trust", json!({ "draft": draft, "fingerprint": fingerprint }))?;
        trusted = true;
    }
}

fn verdict(ctx: &mut Ctx, report: &Value) -> bool {
    if ctx.json {
        return report["verdict"]["status"] == "fail";
    }
    steps::verdict(&mut ctx.out, &report["verdict"])
}

fn test(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let word = parsed.required("engine");
    // A saved engine's own settings, or a host to try, named for itself while it's tested.
    let draft = match ctx.call("remote.draft", json!({ "engine": word }))? {
        Value::Null => {
            let host = uri::parse(word)?.host;
            draft(&uri::name(&host).unwrap_or_else(|_| "remote".into()), word, parsed)?
        }
        saved => saved,
    };
    let report = tested(ctx, &draft, parsed)?;
    let failed = verdict(ctx, &report);
    if ctx.json {
        ctx.out.json(&report);
    }
    Ok(if failed { exit::FAILED } else { exit::OK })
}

fn add(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = uri::name(parsed.required("name"))?;
    let draft = draft(&name, parsed.required("host"), parsed)?;
    let report = tested(ctx, &draft, parsed)?;
    if verdict(ctx, &report) {
        if ctx.json {
            ctx.out.json(&report);
        }
        return Err(Failure::failed(format!("{name} wasn't added: the test failed.")).with_hint("Fix what the test found, then add it again."));
    }
    let answer = ctx.call("remote.add", json!({ "draft": draft, "socket": report["socket"], "use": parsed.flag("use") }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let added = answer["engines"].as_array().into_iter().flatten().find(|e| e["name"] == name.as_str());
    let label = added.and_then(|e| e["label"].as_str()).unwrap_or_default();
    ctx.out.say(if parsed.flag("use") { format!("Added {name} ({label}), and Quayside now uses it.") } else { format!("Added {name} ({label}).") });
    if let Some(context) = added.and_then(|e| e["terminal"].as_str()) {
        let program = if added.is_some_and(|e| e["kind"] == "podman") { "podman --connection" } else { "docker --context" };
        ctx.out.tell(format!("Your terminal reaches it too: {program} {context} ps"));
    }
    if !parsed.flag("use") {
        ctx.out.tell(format!("quayside engine use {name} switches Quayside to it."));
    }
    Ok(exit::OK)
}

fn forget(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let word = parsed.required("engine");
    let saved = ctx.call("remote.draft", json!({ "engine": word, "view": true }))?;
    if saved.is_null() {
        return Err(Failure::not_found(format!("There's no remote engine named {}.", word.chars().filter(|c| !c.is_control()).take(60).collect::<String>()))
            .with_hint("Run quayside remote to see them."));
    }
    let name = saved["name"].as_str().unwrap_or(word).to_string();
    if !ctx.json {
        let terminal = match saved["terminal"].as_str() {
            Some(context) if saved["kind"] == "podman" => format!(" and the {context} Podman connection it made for your terminal"),
            Some(context) => format!(" and the {context} Docker context it made for your terminal"),
            None => String::new(),
        };
        ctx.out.tell(format!(
            "Quayside forgets {name}{terminal}. Nothing on {} changes: its containers, images and volumes stay where they are.",
            saved["host"].as_str().unwrap_or_default()
        ));
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Remove {name}?"), "--yes")? {
        return Err(Failure::declined("Nothing was removed."));
    }
    let answer = ctx.call("remote.remove", json!({ "id": saved["id"] }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!("Removed {name}."));
    }
    Ok(exit::OK)
}

fn active_remote(req: &Request) -> Option<String> {
    req.state().active().and_then(|a| a.remote).map(|r| r.id)
}

fn engines(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let overview = remote::commands::remote_engines_check(req.state(), false, Caller::current()).await?;
        Ok(serde_json::to_value(overview).unwrap_or_default())
    })
}

/// Remote engines for Tab completion, with where each one is.
fn names(_req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move { Ok(remote::list().iter().map(|e| json!([e.name, e.label()])).collect()) })
}

/// A saved remote engine as Add Remote Engine's draft, so a test of it tests what's saved; with
/// `view`, as Settings lists it. Null when nothing is saved under that name.
fn draft_of(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            engine: String,
            #[serde(default)]
            view: bool,
        }
        let params: Params = req.params()?;
        let saved = remote::list();
        let Some(engine) = remote_named(&saved, &params.engine) else { return Ok(Value::Null) };
        if params.view {
            let active = active_remote(&req);
            let view = remote::commands::views(active.as_deref()).into_iter().find(|v| v.engine.id == engine.id);
            return Ok(serde_json::to_value(view).unwrap_or_default());
        }
        Ok(saved_draft(engine))
    })
}

/// The draft that tests a saved engine.
fn saved_draft(engine: &RemoteEngine) -> Value {
    json!({ "name": engine.name, "kind": engine.kind, "host": engine.host, "user": engine.user, "port": engine.port, "identity": engine.identity })
}

#[derive(serde::Deserialize)]
struct Drafted {
    draft: remote::check::Draft,
}

fn test_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Drafted { draft } = req.params()?;
        let job = req.job("remote-test");
        let report = remote::commands::remote_engine_test(req.state(), draft, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}

fn trust(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Drafted { draft } = req.params()?;
        let fingerprint = req.params.get("fingerprint").and_then(Value::as_str).unwrap_or_default().to_string();
        let key = remote::commands::remote_engine_trust(req.state(), draft, fingerprint, Caller::current()).await?;
        Ok(serde_json::to_value(key).unwrap_or_default())
    })
}

fn add_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            draft: remote::check::Draft,
            #[serde(default)]
            socket: Option<String>,
            #[serde(default, rename = "use")]
            use_now: bool,
        }
        let params: Params = req.params()?;
        let overview =
            remote::commands::remote_engine_add(req.app.clone(), req.state(), params.draft, None, params.socket, params.use_now, Caller::current()).await?;
        Ok(serde_json::to_value(overview).unwrap_or_default())
    })
}

fn remove_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let id = req.params.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let overview = remote::commands::remote_engine_remove(req.state(), id, Caller::current()).await?;
        Ok(serde_json::to_value(overview).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Parsed {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&ADD, "remote add", &words).unwrap()
    }

    #[test]
    fn a_typed_host_becomes_add_remote_engines_draft() {
        let made = draft("build-box", "ssh://dev@build-box.lan:2222", &parsed("build-box ssh://dev@build-box.lan:2222")).unwrap();
        assert_eq!(
            made,
            json!({ "name": "build-box", "kind": "docker", "host": "build-box.lan", "user": "dev", "port": 2222, "identity": { "kind": "agent" } })
        );
        assert!(serde_json::from_value::<remote::check::Draft>(made).is_ok(), "the app reads it as the dialog's draft");
        assert_eq!(draft_podman()["kind"], "podman");
        let missing = draft("nas", "nas", &parsed("nas nas --key no-such-key-file")).unwrap_err();
        assert_eq!(missing.exit_code(), 5);
        assert_eq!(draft("x", "dev@[::1", &parsed("x y")).unwrap_err().exit_code(), 2, "a host that doesn't read is a usage error");
    }

    fn draft_podman() -> Value {
        draft("nas", "admin@nas", &parsed("nas admin@nas --podman")).unwrap()
    }

    #[test]
    fn a_saved_engine_tests_with_what_was_saved() {
        let saved: RemoteEngine = serde_json::from_value(
            json!({ "id": "0a1b2c3d", "name": "build-box", "kind": "podman", "host": "build-box.lan", "user": "dev", "port": 2222, "identity": { "kind": "key", "path": "C:\\keys\\id_ed25519" } }),
        )
        .unwrap();
        let saved_one = saved_draft(&saved);
        assert_eq!(saved_one["identity"], json!({ "kind": "key", "path": "C:\\keys\\id_ed25519" }));
        assert!(serde_json::from_value::<remote::check::Draft>(saved_one).is_ok());
        let view = json!({ "id": "0a1b2c3d", "checkedMs": 1, "info": { "state": { "kind": "unreachable", "reason": "Connection refused" } } });
        assert_eq!(lamp(&view, None), (Tone::Bad, "doesn't answer".into()));
        assert_eq!(lamp(&view, Some("0a1b2c3d")), (Tone::Run, "in use".into()));
        assert_eq!(lamp(&json!({ "id": "x", "checkedMs": null, "info": { "state": { "kind": "unreachable" } } }), None), (Tone::Off, "not checked".into()));
    }
}
