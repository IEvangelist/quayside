//! `quayside update check`: whether a newer Quayside is out on a release channel. Installing it
//! stays in the app, where the update dialog shows the release notes and waits for running work.

use serde_json::{Value, json};
use tauri::Manager;

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    telemetry::Caller,
    updates::{InstallKind, UpdateChannel, Updates},
};

pub const COMMAND: Command = Command {
    name: "update",
    summary: "Check for a newer Quayside",
    order: 70,
    default: Some("check"),
    subcommands: &[Command {
        name: "check",
        summary: "Check a release channel for a newer Quayside",
        args: &[Arg::value("channel", None, "<channel>", "stable (the default) or preview").complete(Complete::Choices(&["stable", "preview"]))],
        run: Some(run),
        methods: &[Method { name: "update.check", handler: check }],
        examples: &[
            ("quayside update check", "Say whether a newer stable release is out"),
            ("quayside update check --channel preview", "The same for preview builds"),
        ],
        ..Command::EMPTY
    }],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let channel = parsed.value("channel").unwrap_or("stable");
    let answer = ctx.call("update.check", json!({ "channel": channel }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let current = answer["current"].as_str().unwrap_or("?");
    let Some(version) = answer["available"]["version"].as_str() else {
        let line = ctx.out.lamp(Tone::Ok, &format!("Quayside {current} is up to date on the {channel} channel."));
        ctx.out.say(line);
        return Ok(exit::OK);
    };
    let line = ctx.out.lamp(Tone::Info, &format!("Quayside {version} is out on the {channel} channel. You have {current}."));
    ctx.out.say(line);
    let how = match answer["source"]["kind"].as_str() {
        Some("scoop") => "Scoop updates this copy: run scoop update quayside.".to_string(),
        Some("flatpak") => format!("Flatpak updates this copy: run flatpak update {}.", answer["source"]["appId"].as_str().unwrap_or("dev.quayside.app")),
        Some("flatpak-bundle") => "Install the new release's Flatpak bundle to update this copy.".to_string(),
        _ if answer["available"]["downloaded"] == Value::Bool(true) => {
            "It's downloaded. Restart Quayside to install it: quayside open settings/updates".to_string()
        }
        _ => "Install it from Quayside: quayside open settings/updates".to_string(),
    };
    ctx.out.say(how);
    Ok(exit::OK)
}

fn check(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            channel: UpdateChannel,
        }
        let channel = req.params::<Params>()?.channel;
        let policy = crate::policy::current();
        if channel == UpdateChannel::Preview
            && let Some(("stable", source)) = policy.text("updates.channel")
        {
            return Err(Failure::new("managed", "Your organization keeps Quayside on the stable channel.").with_detail(format!("Set by {source}")));
        }
        let source = crate::updates::source();
        let updates = req.app.state::<Updates>();
        let available = crate::updates::update_check(req.app.clone(), updates, channel, Caller::current()).await?;
        Ok(json!({
            "current": env!("CARGO_PKG_VERSION"),
            "channel": channel,
            "available": available,
            "source": source,
            "selfUpdates": source.kind == InstallKind::Installer,
        }))
    })
}
