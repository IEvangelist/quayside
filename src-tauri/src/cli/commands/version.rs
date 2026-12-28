//! `quayside version`: this command line's version and, when Quayside is running, the app's.
//! They differ only while an update waits for Quayside to restart.

use std::time::Duration;

use serde_json::json;

use crate::cli::{Command, Ctx, Failure, Parsed, exit};

pub const COMMAND: Command = Command {
    name: "version",
    summary: "Show the version of this command line and of the Quayside that's running",
    order: 95,
    run: Some(run),
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let version = env!("CARGO_PKG_VERSION");
    let app = ctx.ask("status", json!({}), Duration::from_secs(5)).ok().flatten();
    let running = app.as_ref().and_then(|a| a["version"].as_str()).map(str::to_string);
    if ctx.json {
        ctx.out.json(&json!({ "version": version, "app": { "running": running.is_some(), "version": running } }));
        return Ok(exit::OK);
    }
    ctx.out.say(format!("quayside {version}"));
    match running {
        Some(app) if app == version => ctx.out.say(format!("Quayside {app} is running.")),
        Some(app) => ctx.out.say(format!("Quayside {app} is running. Restart it to use {version}.")),
        None => ctx.out.say("Quayside isn't running."),
    }
    Ok(exit::OK)
}
