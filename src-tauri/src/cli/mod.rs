//! `quayside <command>`: Quayside from a terminal (website/content/docs/command-line.md).
//!
//! `main` hands the process here before any window, tray or single-instance check exists, as it
//! does for `quayside mcp`. Each subcommand is a file in `commands/` that describes its arguments
//! and runs in the terminal. What it needs from Quayside it asks the running app over the control
//! channel, a per-user pipe or socket beside the MCP server's (`mcp/pipe.rs`, with the same access
//! checks), as JSON-RPC the app serves with the functions its own window uses (`server.rs`). When
//! Quayside isn't running, a command starts it unless it's given `--no-launch`.
//!
//! A new subcommand is a new file in `commands/`: build.rs lists the folder for `commands::ALL`.

mod args;
mod client;
pub mod complete;
pub mod names;
pub mod onpath;
mod protocol;
pub(crate) mod server;
pub mod steps;
mod term;
#[cfg(test)]
mod tests;

pub mod commands {
    //! Every subcommand, one file each.
    include!(concat!(env!("OUT_DIR"), "/cli_commands.rs"));
}

use std::ffi::OsString;

pub use args::{Arg, Complete, Kind, Parsed};
pub use client::{Ctx, Ended};
pub use protocol::{Failure, exit};
pub use server::{BoxFuture, Job, Method, Notes, Request};
pub use term::{Cell, Out, Tone};

/// Set by the `quayside.cmd` shim on Windows: `quayside` alone, typed in a terminal, opens the app.
pub const SHIM_ENV: &str = "QUAYSIDE_CLI";
/// Where the docs for the command line live.
pub const DOCS: &str = "https://ievangelist.github.io/quayside/docs/command-line";

/// What a command does in the terminal: returns the exit code, `exit::OK` when it worked.
pub type Run = fn(&mut Ctx, &Parsed) -> Result<i32, Failure>;

/// One subcommand: its arguments, its help, what it does in the terminal and what the app serves
/// for it.
pub struct Command {
    /// What it's typed as: `ps`, or `use` under `engine`.
    pub name: &'static str,
    /// One line, for the command list and the top of its help.
    pub summary: &'static str,
    /// Where it sits in `quayside --help`, smallest first.
    pub order: u16,
    pub args: &'static [Arg],
    pub subcommands: &'static [Command],
    /// The subcommand that runs when none is named.
    pub default: Option<&'static str>,
    pub run: Option<Run>,
    /// What the app answers for it over the control channel.
    pub methods: &'static [Method],
    /// A command line and what it does, for its help.
    pub examples: &'static [(&'static str, &'static str)],
    /// Left out of help and completion: the installer's and the shells' own.
    pub hidden: bool,
}

impl Command {
    /// A command with nothing set, for `..Command::EMPTY`.
    pub const EMPTY: Command =
        Command { name: "", summary: "", order: u16::MAX, args: &[], subcommands: &[], default: None, run: None, methods: &[], examples: &[], hidden: false };

    fn sub(&self, name: &str) -> Option<&'static Command> {
        self.subcommands.iter().find(|c| c.name == name)
    }
}

/// The top-level commands in help order.
pub fn top() -> Vec<&'static Command> {
    let mut list: Vec<&'static Command> = commands::ALL.to_vec();
    list.sort_by_key(|c| (c.order, c.name));
    list
}

fn find_top(name: &str) -> Option<&'static Command> {
    commands::ALL.iter().copied().find(|c| c.name == name)
}

/// Whether `main` should run the command line rather than the app: the first argument is a
/// command, or a word shaped like one (so a typo gets an answer rather than a window), or help or
/// version. Links (`quayside://…`), `--minimized` and paths still start the app. With no
/// arguments, only the shim, or the Store package's `quayside` alias, asks for the command line.
pub fn requested<I: IntoIterator<Item = OsString>>(args: I) -> bool {
    let mut args = args.into_iter().skip(1);
    match args.next() {
        None => std::env::var_os(SHIM_ENV).is_some_and(|v| v == "1") || crate::msix::from_alias(),
        Some(first) => first.to_str().is_some_and(|first| {
            matches!(first, "-h" | "--help" | "-V" | "--version" | "--json" | "--no-launch")
                || (!matches!(first, "mcp" | "wsl-bridge")
                    && first.len() <= 40
                    && first.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && first.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        }),
    }
}

/// Runs the command line to completion and returns the process exit code.
pub fn run() -> i32 {
    #[cfg(windows)]
    let _console = term::Console::attach();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let mut ctx = Ctx::real();
    run_with(&args, &mut ctx)
}

/// Runs `args` (the command line without the program) with `ctx`'s terminal and connection.
pub fn run_with(args: &[String], ctx: &mut Ctx) -> i32 {
    // Errors in reading the command line itself are still JSON when it asked for JSON.
    ctx.json = args.iter().take_while(|a| *a != "--").any(|a| a == "--json");
    match dispatch(args, ctx) {
        Ok(code) => code,
        Err(failure) => {
            let json = ctx.json;
            ctx.out.failure(&failure, json);
            failure.exit_code()
        }
    }
}

fn dispatch(args: &[String], ctx: &mut Ctx) -> Result<i32, Failure> {
    let first = args.iter().position(|a| !a.starts_with('-') || a == "-");
    let leading = &args[..first.unwrap_or(args.len())];
    let flag = |names: &[&str]| leading.iter().any(|a| names.contains(&a.as_str()));
    if flag(&["--version", "-V"]) {
        return Ok(version(ctx));
    }
    let Some(first) = first else {
        if flag(&["--help", "-h"]) || leading.is_empty() && !ctx.shim {
            ctx.out.say(overview());
            return Ok(exit::OK);
        }
        if leading.is_empty() {
            // `quayside` alone in a terminal: open the app, as its Start menu entry would.
            return run_path(ctx, &["open"], &[]);
        }
        let unknown = leading.iter().find(|a| !matches!(a.as_str(), "--json" | "--no-launch" | "--help" | "-h"));
        return Err(match unknown {
            Some(option) => Failure::usage(format!("quayside has no option {option} before a command.")).with_hint("Run quayside --help to see its commands."),
            None => Failure::usage("Name a command.").with_hint("Run quayside --help to see them."),
        });
    };
    let name = args[first].as_str();
    if name == "help" {
        let topic: Vec<&str> = args[first + 1..].iter().map(String::as_str).filter(|a| !a.starts_with('-')).collect();
        return help_for(ctx, &topic);
    }
    let mut rest: Vec<String> = leading.to_vec();
    rest.extend(args[first + 1..].iter().cloned());
    run_path(ctx, &[name], &rest)
}

/// Runs the command at `path` (a top-level name, then subcommands as they're found in `words`).
fn run_path(ctx: &mut Ctx, path: &[&str], words: &[String]) -> Result<i32, Failure> {
    let Some(mut command) = find_top(path[0]).filter(|c| !c.hidden || path[0].starts_with("__")) else {
        return Err(unknown_command(path[0]));
    };
    let mut names = vec![command.name];
    let mut words: Vec<String> = words.to_vec();
    // A subcommand is the first word after the command that isn't an option or an option's value.
    while !command.subcommands.is_empty() {
        let at = first_word(command, &words);
        let named = at.and_then(|i| command.sub(&words[i]).map(|sub| (i, sub)));
        match (named, at) {
            (Some((i, sub)), _) => {
                words.remove(i);
                command = sub;
            }
            (None, Some(i)) if command.run.is_none() || command.default.is_some() => {
                let path = names.join(" ");
                let given: String = words[i].chars().filter(|c| !c.is_control()).take(40).collect();
                let failure = Failure::usage(format!("quayside {path} has no command {given}."));
                let near = args::closest(&words[i], command.subcommands.iter().filter(|c| !c.hidden).map(|c| c.name));
                return Err(match near {
                    Some(near) => failure.with_hint(format!("Did you mean quayside {path} {near}?")),
                    None => failure.with_hint(format!("Run quayside {path} --help to see them.")),
                });
            }
            _ => match command.default.and_then(|d| command.sub(d)) {
                Some(sub) if !words.iter().any(|w| w == "--help" || w == "-h") => command = sub,
                _ => break,
            },
        }
        names.push(command.name);
    }
    let path = names.join(" ");
    ctx.what = format!("quayside {path}");
    let parsed = args::parse(command, &path, &words)?;
    ctx.json = parsed.flag("json");
    ctx.no_launch = parsed.flag("no-launch");
    if parsed.flag("help") {
        ctx.out.say(args::help(command, &path));
        return Ok(exit::OK);
    }
    match command.run {
        Some(run) => run(ctx, &parsed),
        None => {
            ctx.out.say(args::help(command, &path));
            Err(Failure::usage(format!("quayside {path} needs a command.")).with_hint(format!("Run quayside {path} --help to see them.")))
        }
    }
}

/// The first word in `words` that isn't an option or the value of one, reading options as
/// `command`, or the subcommand it runs when none is named, takes them: in `quayside gpus --engine
/// docker`, `docker` is `--engine`'s value, not a command.
fn first_word(command: &Command, words: &[String]) -> Option<usize> {
    let default = command.default.and_then(|d| command.sub(d)).map_or(&[][..], |d| d.args);
    let takes_value = |word: &str| {
        let mut options = command.args.iter().chain(default).chain(args::GLOBAL).filter(|a| matches!(a.kind, Kind::Value(_)));
        match word.strip_prefix("--") {
            Some(long) => !long.contains('=') && options.any(|a| a.name == long),
            None => word.chars().count() == 2 && options.any(|a| a.short == word.chars().nth(1)),
        }
    };
    let mut value_next = false;
    for (i, word) in words.iter().enumerate() {
        if std::mem::take(&mut value_next) {
            continue;
        }
        if !word.starts_with('-') {
            return Some(i);
        }
        value_next = takes_value(word);
    }
    None
}

fn unknown_command(name: &str) -> Failure {
    let shown: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let failure = Failure::usage(format!("quayside has no command {shown}."));
    let names: Vec<&str> = top().iter().filter(|c| !c.hidden).map(|c| c.name).chain(["help"]).collect();
    match args::closest(name, names.into_iter()) {
        Some(near) => failure.with_hint(format!("Did you mean quayside {near}?")),
        None => failure.with_hint("Run quayside --help to see its commands."),
    }
}

fn help_for(ctx: &mut Ctx, topic: &[&str]) -> Result<i32, Failure> {
    let Some((first, subs)) = topic.split_first() else {
        ctx.out.say(overview());
        return Ok(exit::OK);
    };
    let mut command = find_top(first).filter(|c| !c.hidden).ok_or_else(|| unknown_command(first))?;
    let mut path = vec![command.name];
    for sub in subs {
        command = command.sub(sub).filter(|c| !c.hidden).ok_or_else(|| Failure::usage(format!("quayside {} has no command {sub}.", path.join(" "))))?;
        path.push(command.name);
    }
    ctx.out.say(args::help(command, &path.join(" ")));
    Ok(exit::OK)
}

/// `quayside --help`.
pub fn overview() -> String {
    let visible: Vec<&Command> = top().into_iter().filter(|c| !c.hidden).collect();
    let width = visible.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut text =
        format!("Quayside {}: check on and drive Quayside from a terminal.\n\nUsage: quayside <command> [options]\n\nCommands:\n", env!("CARGO_PKG_VERSION"));
    for command in visible {
        text.push_str(&format!("  {:width$}  {}\n", command.name, command.summary));
    }
    text.push_str("\nOptions for every command:\n      --json       Print JSON for scripts instead of text\n      --no-launch  Fail instead of starting Quayside when it isn't running\n  -h, --help       Show help\n  -V, --version    Show the version\n");
    text.push_str(&format!("\nRun quayside help <command> for its options and examples. Exit codes and more: {DOCS}\n"));
    text
}

fn version(ctx: &mut Ctx) -> i32 {
    let version = env!("CARGO_PKG_VERSION");
    if ctx.json {
        ctx.out.json(&serde_json::json!({ "version": version }));
    } else {
        ctx.out.say(format!("quayside {version}"));
    }
    exit::OK
}
