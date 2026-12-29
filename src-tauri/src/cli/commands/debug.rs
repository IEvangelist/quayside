//! `quayside debug <container>`: a debug shell in a container, including one with no shell of its
//! own, as the Terminal tab opens one. Quayside gets it ready (a toolbox beside the container, or
//! BusyBox copied in) and hands the engine's command to this terminal, where the shell runs. When
//! it exits, the command line hangs up and Quayside removes what it made.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Ended, Failure, Method, Out, Parsed, Request, exit},
    engine::debug::{self, Strategy, Toolbox},
};

const WAYS: &[&str] = &["toolbox", "copy"];

pub const COMMAND: Command = Command {
    name: "debug",
    summary: "Open a debug shell in a container, even one with no shell of its own",
    order: 41,
    args: &[
        Arg::positional("container", "The container's name or ID").complete(Complete::App("containers.names")),
        Arg::value("way", None, "<way>", "toolbox runs one beside it; copy puts BusyBox in it. The one that works here unless you say")
            .complete(Complete::Choices(WAYS)),
        Arg::flag("netshoot", None, "Use the netshoot toolbox, about 160 MB of network tools, instead of BusyBox"),
        Arg::flag("yes", Some('y'), "Copy BusyBox in without asking"),
    ],
    run: Some(run),
    methods: &[Method { name: "debug.options", handler: options }, Method { name: "debug.shell", handler: shell }],
    examples: &[
        ("quayside debug rates", "A shell beside rates, with its files at /target"),
        ("quayside debug rates --netshoot", "The same, with curl, dig, tcpdump and more"),
        ("quayside debug rates --way copy", "Copy BusyBox into rates, after asking, and run the shell there"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    if !ctx.interactive {
        return Err(Failure::usage("A debug shell needs a terminal to type in.").with_hint("Run quayside debug from a terminal, not a script."));
    }
    let container = parsed.required("container").to_string();
    let options = ctx.call("debug.options", json!({ "container": container }))?;
    let name = options["name"].as_str().unwrap_or(&container).to_string();
    let way = pick(&options, parsed.value("way"))?;
    let toolbox = if parsed.flag("netshoot") { "netshoot" } else { "busybox" };
    if way == "copy" && parsed.flag("netshoot") {
        return Err(Failure::usage("netshoot runs as a toolbox. Leave out --way copy, or --netshoot."));
    }
    if !ctx.json {
        ctx.out.tell(describe(&options, way, toolbox, &name));
    }
    if way == "copy" && !parsed.flag("yes") && !ctx.confirm(&format!("Copy BusyBox into {name}?"), "--yes")? {
        return Err(Failure::declined("Nothing was copied."));
    }
    let params = json!({ "container": options["id"], "strategy": way, "toolbox": toolbox });
    let ended = ctx.session("debug.shell", params, |out, note| {
        if let Some(text) = note["status"].as_str() {
            out.tell(text);
            return None;
        }
        let program = note["shell"]["program"].as_str()?;
        let args: Vec<String> = note["shell"]["args"].as_array()?.iter().filter_map(Value::as_str).map(str::to_string).collect();
        Some(run_shell(out, program, &args))
    })?;
    match ended {
        Ended::HungUp(code) => Ok(code),
        Ended::Answer(_) => Err(Failure::failed("Quayside didn't hand over the shell.")),
    }
}

/// The way someone asked for, or the one that works for this container; refused with the reason
/// when it can't work here.
fn pick<'a>(options: &Value, asked: Option<&'a str>) -> Result<&'a str, Failure> {
    let reason =
        |way: &str| options["ways"].as_array().into_iter().flatten().find(|w| w["strategy"] == way).and_then(|w| w["reason"].as_str().map(str::to_string));
    if let Some(way) = asked {
        return match reason(way) {
            Some(why) => Err(Failure::unsupported(why)),
            None => Ok(way),
        };
    }
    match options["recommended"].as_str() {
        Some("toolbox") => Ok("toolbox"),
        Some("copy") => Ok("copy"),
        _ => {
            let reasons: Vec<String> = WAYS.iter().filter_map(|w| reason(w)).collect();
            Err(Failure::unsupported(if reasons.is_empty() { "Quayside can't open a debug shell in this container.".into() } else { reasons.join(" ") }))
        }
    }
}

/// What opening the shell does, before it's done.
fn describe(options: &Value, way: &str, toolbox: &str, name: &str) -> String {
    if way == "toolbox" {
        let (tools, pull) = if toolbox == "netshoot" { ("netshoot 0.17", " Quayside pulls it the first time, about 160 MB.") } else { ("BusyBox 1.37", "") };
        return format!(
            "The shell runs in a {tools} toolbox beside {name}, sharing its processes and network, with {name}'s files at /target. Nothing is written into {name}.{pull}"
        );
    }
    let size = options["copyBytes"].as_u64().map(|b| format!(" ({})", crate::cli::names::size(b))).unwrap_or_default();
    let dir = options["copyDir"].as_str().unwrap_or(debug::COPY_DIR);
    format!("Quayside copies BusyBox {}{size} into {name} at {dir} and runs the shell there as root. It's removed when the shell ends.", debug::BUSYBOX_VERSION)
}

/// Runs the shell Quayside got ready, in this terminal, and returns its exit code. Ctrl+C belongs to
/// the shell while it runs.
fn run_shell(out: &mut Out, program: &str, args: &[String]) -> i32 {
    let mut command = std::process::Command::new(program);
    command.args(args).env("DOCKER_CLI_HINTS", "false");
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            out.failure(&Failure::failed(format!("The command line couldn't start {program}: {e}")), false);
            return exit::FAILED;
        }
    };
    let _ignoring = interrupts::Ignored::now();
    match child.wait() {
        Ok(status) => status.code().unwrap_or(exit::INTERRUPTED),
        Err(_) => exit::FAILED,
    }
}

/// Ctrl+C left to the program the terminal is handed to. Set after it starts, so it isn't passed on.
mod interrupts {
    pub struct Ignored;

    impl Ignored {
        pub fn now() -> Ignored {
            #[cfg(windows)]
            // SAFETY: with no handler, TRUE makes this process ignore Ctrl+C until it's set back.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1);
            }
            #[cfg(unix)]
            // SAFETY: setting a signal's disposition to ignore it is async-signal-safe.
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_IGN);
            }
            Ignored
        }
    }

    impl Drop for Ignored {
        fn drop(&mut self) {
            #[cfg(windows)]
            // SAFETY: puts back the default Ctrl+C handling.
            unsafe {
                windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
            }
            #[cfg(unix)]
            // SAFETY: as above, back to the default.
            unsafe {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
            }
        }
    }
}

#[derive(serde::Deserialize)]
struct Params {
    container: String,
    #[serde(default)]
    strategy: Option<Strategy>,
    #[serde(default)]
    toolbox: Option<Toolbox>,
}

/// The ways into a container and which one works best, as the Terminal tab offers them.
fn options(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let (_, backend) = req.engine().await?;
        let containers = backend.containers().await?;
        let c = super::logs::find(&containers, &params.container)?.clone();
        let options = debug::options(&backend, &c.id).await?;
        let mut answer = serde_json::to_value(options).unwrap_or_default();
        answer["id"] = json!(c.id);
        answer["name"] = json!(c.name);
        Ok(answer)
    })
}

/// Gets the shell ready, hands its command to the terminal, then waits for the command line to
/// hang up, which it does when the shell exits, to remove what it made.
fn shell(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let strategy = params.strategy.ok_or_else(|| Failure::usage("Say which way to open the shell: toolbox or copy."))?;
        let (_, backend) = req.engine().await?;
        let job = req.job("debug");
        let notes = req.notes.clone();
        let mut status = move |text: String| {
            notes.send(json!({ "status": text }));
        };
        let prepared = debug::ready(&req.state(), &backend, &params.container, strategy, params.toolbox.unwrap_or_default(), &job.id, &mut status).await?;
        drop(job);
        req.notes.send(json!({ "shell": { "program": backend.exe, "args": backend.argv(prepared.args.clone()), "session": prepared.session } }));
        req.cancel.cancelled().await;
        debug::finish(&backend, &req.state().data_dir(), &prepared.leftover).await;
        Ok(json!({ "session": prepared.session }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(recommended: Option<&str>) -> Value {
        json!({
            "running": true, "platform": "linux/amd64", "recommended": recommended, "copyBytes": 1_214_736, "copyDir": "/.quayside-debug",
            "ways": [
                { "strategy": "toolbox", "support": "unsupported", "reason": "WSL Containers can't start a container inside another one's processes (wslc run has no --pid), so use Copy In.", "engines": ["docker", "podman"] },
                { "strategy": "copy", "support": "available", "engines": ["wslc", "docker", "podman", "apple"] },
            ],
        })
    }

    #[test]
    fn the_way_that_works_is_picked_and_one_that_cant_says_why() {
        assert_eq!(pick(&options(Some("copy")), None).unwrap(), "copy");
        assert_eq!(pick(&options(Some("copy")), Some("copy")).unwrap(), "copy");
        let refused = pick(&options(Some("copy")), Some("toolbox")).unwrap_err();
        assert_eq!(refused.exit_code(), 6);
        assert!(refused.message.starts_with("WSL Containers can't start a container"), "{}", refused.message);
        let mut none = options(None);
        none["ways"][1] = json!({ "strategy": "copy", "support": "unsupported", "reason": "rates has no tar.", "engines": [] });
        assert!(pick(&none, None).unwrap_err().message.ends_with("so use Copy In. rates has no tar."));
    }

    #[test]
    fn it_says_what_each_way_does_to_the_container() {
        let toolbox = describe(&options(Some("toolbox")), "toolbox", "busybox", "rates");
        assert!(toolbox.contains("BusyBox 1.37 toolbox beside rates") && toolbox.ends_with("Nothing is written into rates."), "{toolbox}");
        assert!(describe(&options(None), "toolbox", "netshoot", "rates").ends_with("about 160 MB."));
        let copy = describe(&options(Some("copy")), "copy", "busybox", "rates");
        assert_eq!(
            copy,
            "Quayside copies BusyBox 1.37.0 (1.2 MB) into rates at /.quayside-debug and runs the shell there as root. It's removed when the shell ends."
        );
    }
}
