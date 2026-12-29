//! `quayside policy`: whether your organization's policy lets Quayside pull an image, and the
//! templates IT deploys a policy with (Group Policy's ADMX, a macOS profile, the Linux file and
//! the MSI's properties).

use std::path::Path;

use serde_json::{Value, json};

use crate::cli::{Arg, BoxFuture, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit};

pub const COMMAND: Command = Command {
    name: "policy",
    summary: "Check an image against your organization's policy, and write the policy's templates",
    order: 82,
    subcommands: &[CHECK, TEMPLATES],
    ..Command::EMPTY
};

const CHECK: Command = Command {
    name: "check",
    summary: "Say whether your organization's policy lets Quayside pull an image",
    args: &[Arg::positional("image", "An image, such as redis:7 or ghcr.io/owner/app:tag")],
    run: Some(check_run),
    methods: &[Method { name: "policy.check", handler: check }],
    examples: &[("quayside policy check redis:7", "Whether Quayside may pull redis:7 on the engine in use, and why not")],
    ..Command::EMPTY
};

const TEMPLATES: Command = Command {
    name: "templates",
    summary: "Write Group Policy's ADMX and ADML, a macOS profile, the Linux file and the MSI's properties",
    args: &[Arg::positional("folder", "The folder to write them to; it's made when it isn't there")],
    run: Some(templates_run),
    examples: &[("quayside policy templates C:\\policy", "Writes Quayside.admx, en-US\\Quayside.adml and the rest into C:\\policy")],
    ..Command::EMPTY
};

fn check_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("policy.check", json!({ "image": parsed.required("image") }))?;
    let allowed = answer["allowed"] == Value::Bool(true);
    if ctx.json {
        ctx.out.json(&answer);
    } else if allowed {
        let from = answer["origin"].as_str().unwrap_or_default();
        ctx.out.say(format!("{} {from}", ctx.out.lamp(Tone::Ok, "Allowed")));
        if answer["needsSignature"] == Value::Bool(true) {
            ctx.out.tell("Containers from it start once cosign verifies its signature (registries.requireSigned).");
        }
    } else {
        ctx.out.say(format!("{} {}", ctx.out.lamp(Tone::Bad, "Not allowed"), answer["refusal"]["message"].as_str().unwrap_or_default()));
    }
    Ok(if allowed { exit::OK } else { exit::DECLINED })
}

fn check(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            image: String,
        }
        let params: Params = req.params()?;
        let engine = req.state().active().map(|a| a.kind);
        let answer = crate::org::check(engine, &params.image).map_err(|e| Failure::usage(e.to_string()))?;
        Ok(serde_json::to_value(answer).unwrap_or_default())
    })
}

fn templates_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let folder = Path::new(parsed.required("folder"));
    std::fs::create_dir_all(folder).map_err(|e| Failure::failed(format!("Quayside couldn't make {}: {e}", folder.display())))?;
    let written = crate::org::it::write_all(folder).map_err(|e| Failure::failed(e.to_string()))?;
    if ctx.json {
        ctx.out.json(&json!({ "written": written }));
    } else {
        for path in &written {
            ctx.out.say(path);
        }
    }
    Ok(exit::OK)
}
