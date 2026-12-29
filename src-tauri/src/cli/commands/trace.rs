//! `quayside trace <from> <to>`: Trace a Request in the terminal. From a running container to
//! another container, a service, `host:port` or a URL, it checks each step a request takes (the
//! probe, the name lookup, a shared network, what the target listens on, the connection and an
//! HTTP request) and prints each as it settles, then a verdict with the fix. The probe runs in a
//! BusyBox it asks before pulling.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit, steps},
    engine::Backend,
    netdiag::TraceRequest,
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "trace",
    summary: "Trace a request from a container to another, a host or a URL, step by step",
    order: 50,
    args: &[
        Arg::positional("from", "The running container the request starts in").complete(Complete::App("containers.names")),
        Arg::positional("to", "A container or service name, host:port or a URL"),
        Arg::value("port", Some('p'), "<port>", "The port, when <to> has none and listens on more than one"),
        Arg::flag("yes", Some('y'), "Pull the helper image without asking, when the engine doesn't have it"),
    ],
    run: Some(run),
    methods: &[Method { name: "trace.helper", handler: helper }, Method { name: "trace.run", handler: trace }],
    examples: &[
        ("quayside trace shop-web-1 db:5432", "Can shop-web-1 reach db on 5432, and where it stops if not"),
        ("quayside trace api http://payments:8080/health", "Through to an HTTP answer"),
        ("quayside trace api dns:53", "A DNS query over UDP"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let port = match parsed.value("port") {
        Some(text) => Some(text.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| Failure::usage("--port takes a port from 1 to 65535."))?),
        None => None,
    };
    let (from, to) = (parsed.required("from"), parsed.required("to"));
    let helper = ctx.call("trace.helper", json!({ "from": from }))?;
    let pull = helper["installed"] != true;
    if pull && !parsed.flag("yes") {
        let image = helper["image"].as_str().unwrap_or("BusyBox");
        if !ctx.json {
            ctx.out.tell(format!("The trace runs a probe from {image}, about 2 MB, which the engine doesn't have yet."));
        }
        if !ctx.confirm(&format!("Pull {image} and trace?"), "--yes")? {
            return Err(Failure::declined("Nothing was pulled or traced."));
        }
    }
    if !ctx.json && ctx.out.err_tty {
        ctx.out.tell(format!("Tracing {} -> {to}…", helper["from"]["name"].as_str().unwrap_or(from)));
    }
    let json = ctx.json;
    let mut shown = steps::Steps::default();
    let request = json!({ "source": helper["from"]["id"].as_str().unwrap_or(from), "target": to, "port": port, "allowPull": pull });
    let report = ctx.follow("trace.run", request, |out, note| {
        if !json {
            shown.show(out, &note["report"]["steps"]);
        }
    })?;
    let failed = report["verdict"]["status"] == "fail";
    if json {
        ctx.out.json(&report);
    } else {
        shown.show(&mut ctx.out, &report["steps"]);
        steps::verdict(&mut ctx.out, &report["verdict"]);
    }
    Ok(if failed { exit::FAILED } else { exit::OK })
}

#[derive(serde::Deserialize)]
pub(super) struct Starting {
    pub(super) from: Option<String>,
}

/// The container a request starts from, by its name or ID, as `{ id, name }`, so a mistyped name
/// gets what was meant before anything is pulled. Null when none was given.
pub(super) async fn starting(backend: &Backend, from: Option<&str>) -> Result<Value, Failure> {
    let Some(from) = from else { return Ok(Value::Null) };
    let containers = backend.containers().await?;
    let c = super::logs::find(&containers, from)?;
    Ok(json!({ "id": c.id, "name": c.name }))
}

/// Whether the engine has the image the probe runs, and the container the trace starts in.
fn helper(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Starting { from } = req.params()?;
        let (_, backend) = req.engine().await?;
        let from = starting(&backend, from.as_deref()).await?;
        let installed = backend.installed_helper_image().await?;
        Ok(json!({ "image": installed.clone().unwrap_or_else(|| crate::engine::volumes::HELPER_PULL.into()), "installed": installed.is_some(), "from": from }))
    })
}

fn trace(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let request: TraceRequest = req.params()?;
        let (engine, _) = req.engine().await?;
        let job = req.job("trace");
        let report = crate::netdiag::netdiag_trace(req.state(), engine, request, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}
