//! `quayside doctor [<target>]`: Network Doctor in the terminal. It checks the way out from a new
//! container, or one that's running, to a registry or any host, hop by hop, as Diagnostics' Network
//! Doctor does, printing each step as it settles, the path it took and a verdict with its fixes.
//! It needs a 2 MB BusyBox on the engine, which it asks before pulling.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit, steps},
    netdiag::doctor::{self, checks::DoctorRequest},
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "doctor",
    summary: "Check the way out from a container to a registry or host, hop by hop",
    order: 50,
    args: &[
        Arg::optional("target", "A host, host:port or URL; Docker Hub's registry unless you say"),
        Arg::value("from", None, "<container>", "Start from this running container rather than a new one").complete(Complete::App("containers.names")),
        Arg::flag("yes", Some('y'), "Pull the helper image without asking, when the engine doesn't have it"),
    ],
    run: Some(run),
    methods: &[Method { name: "doctor.context", handler: context }, Method { name: "doctor.run", handler: diagnose }],
    examples: &[
        ("quayside doctor", "Can a new container reach Docker Hub's registry, and where does it stop if not"),
        ("quayside doctor https://registry.contoso.com/v2/ --from api", "The way out from api to a company registry"),
        ("quayside doctor ghcr.io --json", "The whole report, each step with the commands it ran"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let context = ctx.call("doctor.context", json!({ "from": parsed.value("from") }))?;
    let pull = context["helperInstalled"] != true;
    if pull && !parsed.flag("yes") {
        let image = context["helperImage"].as_str().unwrap_or("BusyBox");
        if !ctx.json {
            ctx.out.tell(format!("Network Doctor runs its checks in {image}, about 2 MB, which the engine doesn't have yet."));
        }
        if !ctx.confirm(&format!("Pull {image} and run the doctor?"), "--yes")? {
            return Err(Failure::declined("Nothing was pulled or checked."));
        }
    }
    let target = parsed.positional("target").map(str::to_string).or_else(|| context["defaultTarget"].as_str().map(str::to_string));
    if !ctx.json && ctx.out.err_tty {
        let from = context["from"]["name"].as_str().or(parsed.value("from")).map_or_else(|| "a new container".to_string(), str::to_string);
        ctx.out.tell(format!("Checking the way out from {from} to {}…", target.as_deref().unwrap_or_default()));
    }
    let json = ctx.json;
    let mut shown = steps::Steps::default();
    let source = context["from"]["id"].as_str().or(parsed.value("from"));
    let request = json!({ "source": source, "target": target, "allowPull": pull });
    let report = ctx.follow("doctor.run", request, |out, note| {
        if !json {
            shown.show(out, &note["report"]["steps"]);
        }
    })?;
    let failed = report["verdict"]["status"] == "fail";
    if json {
        ctx.out.json(&report);
    } else {
        shown.show(&mut ctx.out, &report["steps"]);
        path(ctx, &report["hops"]);
        steps::verdict(&mut ctx.out, &report["verdict"]);
    }
    Ok(if failed { exit::FAILED } else { exit::OK })
}

/// The hops the check went through, each with its lamp, as the doctor's path strip shows them.
fn path(ctx: &mut Ctx, hops: &Value) {
    let hops: Vec<String> = hops
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            let label = h["label"].as_str().unwrap_or_default();
            match h["status"].as_str().and_then(steps::tone) {
                Some(tone) => ctx.out.lamp(tone, label),
                None => label.to_string(),
            }
        })
        .collect();
    if !hops.is_empty() {
        ctx.out.say(format!("\n{}", hops.join(" -> ")));
    }
}

/// Where the doctor checks to unless told, whether the engine has its helper image, and the
/// container it starts from, when one was named.
fn context(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let super::trace::Starting { from } = req.params()?;
        let (engine, backend) = req.engine().await?;
        let from = super::trace::starting(&backend, from.as_deref()).await?;
        let context = doctor::netdiag_doctor_context(req.state(), engine, Caller::current()).await?;
        let mut answer = serde_json::to_value(context).unwrap_or_default();
        answer["from"] = from;
        Ok(answer)
    })
}

fn diagnose(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let request: DoctorRequest = req.params()?;
        let (engine, _) = req.engine().await?;
        let job = req.job("doctor");
        let report = doctor::netdiag_doctor(req.state(), engine, request, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}
