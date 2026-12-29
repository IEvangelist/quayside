//! `quayside builders`: the engine's Buildx builders, as the Builds page's Builders tab lists them.
//! `create` shows the commands making one runs and asks, then prints each step as it settles; `use`
//! makes one the builder `docker build` uses; `remove` says what goes and asks. `history` lists the
//! builds BuildKit recorded on a builder, where its BuildKit can be read safely (0.29 or later).

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names, steps},
    engine::builders::{self, NewBuilder},
    telemetry::Caller,
};

const NAME: Arg = Arg::positional("builder", "The builder's name").complete(Complete::App("builders.names"));
const YES: Arg = Arg::flag("yes", Some('y'), "Go ahead without asking");
const DRIVERS: &[&str] = &["docker-container", "remote", "kubernetes"];

const LIST: Command = Command {
    name: "list",
    summary: "List the engine's builders",
    run: Some(list),
    examples: &[("quayside builders", "Each builder with its driver, state, BuildKit version and platforms")],
    ..Command::EMPTY
};

const CREATE: Command = Command {
    name: "create",
    summary: "Make a builder: BuildKit in a container, a BuildKit you run, or pods in Kubernetes",
    args: &[
        Arg::positional("name", "What to call it, like multiarch"),
        Arg::value("driver", Some('d'), "<driver>", "docker-container (the default), remote or kubernetes").complete(Complete::Choices(DRIVERS)),
        Arg::value("image", None, "<image>", "docker-container: the BuildKit image to run"),
        Arg::value("endpoint", None, "<address>", "remote: where BuildKit listens, like tcp://buildkit:1234 or ssh://dev@build-box"),
        Arg::value("ca-cert", None, "<file>", "remote over TCP: the authority that signed BuildKit's certificate").complete(Complete::Files),
        Arg::value("cert", None, "<file>", "remote over TCP: a client certificate").complete(Complete::Files),
        Arg::value("key", None, "<file>", "remote over TCP: the client certificate's key").complete(Complete::Files),
        Arg::value("server-name", None, "<name>", "remote over TCP: the name on BuildKit's certificate"),
        Arg::value("namespace", None, "<namespace>", "kubernetes: where its pods run"),
        Arg::value("replicas", None, "<n>", "kubernetes: how many pods"),
        Arg::value("platform", None, "<platform>", "A platform it builds for, like linux/arm64; give it once for each"),
        Arg::flag("load", None, "Load what it builds into the engine"),
        Arg::flag("use", None, "Make it the builder docker build uses once it's running"),
        YES,
    ],
    run: Some(create),
    examples: &[
        ("quayside builders create multiarch --platform linux/amd64 --platform linux/arm64", "BuildKit in a container, building for both"),
        ("quayside builders create farm -d remote --endpoint ssh://dev@build-box", "A builder for the BuildKit on build-box"),
    ],
    ..Command::EMPTY
};

const USE: Command = Command {
    name: "use",
    summary: "Make a builder the one docker build and Quayside's builds use",
    args: &[NAME],
    run: Some(use_builder),
    examples: &[("quayside builders use multiarch", "Build with multiarch from now on")],
    ..Command::EMPTY
};

const REMOVE: Command = Command {
    name: "remove",
    summary: "Remove a builder with its BuildKit container and cache",
    args: &[NAME, YES],
    run: Some(remove),
    examples: &[("quayside builders remove multiarch", "Say what goes, ask, then remove it")],
    ..Command::EMPTY
};

const HISTORY: Command = Command {
    name: "history",
    summary: "List the builds BuildKit recorded on a builder, newest first",
    args: &[
        Arg::optional("builder", "The builder; the one docker build uses unless you say").complete(Complete::App("builders.names")),
        Arg::value("limit", Some('n'), "<n>", "Show this many (50 unless you say, at most 200)"),
    ],
    run: Some(history),
    examples: &[("quayside builders history", "The builds the current builder recorded, from Quayside, a terminal or an editor alike")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "builders",
    summary: "List, create, use and remove builders, and list their build history",
    order: 47,
    subcommands: &[LIST, CREATE, USE, REMOVE, HISTORY],
    default: Some("list"),
    methods: &[
        Method { name: "builders.list", handler: builders_list },
        Method { name: "builders.names", handler: builder_names },
        Method { name: "builders.plan", handler: plan },
        Method { name: "builders.create", handler: create_one },
        Method { name: "builders.use", handler: use_one },
        Method { name: "builders.remove", handler: remove_one },
        Method { name: "builders.history", handler: history_list },
    ],
    examples: &[
        ("quayside builders", "Each builder with its state"),
        ("quayside builders create multiarch --use", "Make a builder and build with it"),
        ("quayside builders history", "What the current builder built"),
    ],
    ..Command::EMPTY
};

fn state(status: &str) -> Tone {
    match status {
        "running" => Tone::Run,
        "error" => Tone::Bad,
        "inactive" | "stopped" => Tone::Off,
        _ => Tone::Info,
    }
}

fn list(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("builders.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = answer
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let name = b["name"].as_str().unwrap_or_default();
            let name = if b["current"] == true { format!("{name} (in use)") } else { name.to_string() };
            let platforms: Vec<&str> = b["platforms"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let status = b["status"].as_str().unwrap_or("unknown");
            vec![
                Cell::from(name),
                Cell::from(b["driver"].as_str().unwrap_or_default()),
                Cell::lamp(state(status), status),
                Cell::from(b["buildkit"].as_str().unwrap_or_default()),
                Cell::from(platforms.join(", ")),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "DRIVER", "STATE", "BUILDKIT", "PLATFORMS"], &rows, Some(4));
    for b in answer.as_array().into_iter().flatten() {
        if let Some(error) = b["error"].as_str() {
            ctx.out.tell(format!("{}: {error}", b["name"].as_str().unwrap_or_default()));
        }
    }
    Ok(exit::OK)
}

/// What the New Builder dialog sends, from the options. The app checks every field again.
pub fn spec(parsed: &Parsed) -> Result<Value, Failure> {
    let name = builders::checked_name(parsed.required("name"))?;
    let file = |key: &str| -> Result<Option<String>, Failure> {
        parsed
            .value(key)
            .map(|f| std::path::absolute(f).map(|p| p.display().to_string()).map_err(|e| Failure::usage(format!("{f} isn't a path: {e}"))))
            .transpose()
    };
    let driver = match parsed.value("driver").unwrap_or("docker-container") {
        "remote" => {
            let endpoint = parsed.value("endpoint").ok_or_else(|| Failure::usage("A remote builder needs --endpoint, like tcp://buildkit:1234."))?;
            let tls = match file("ca-cert")? {
                Some(ca) => json!({ "caCert": ca, "cert": file("cert")?, "key": file("key")?, "serverName": parsed.value("server-name") }),
                None if parsed.value("cert").is_some() || parsed.value("key").is_some() => {
                    return Err(Failure::usage("--cert and --key go with --ca-cert."));
                }
                None => Value::Null,
            };
            json!({ "kind": "remote", "endpoint": endpoint, "tls": tls })
        }
        "kubernetes" => {
            let replicas = parsed.value("replicas").map(|r| r.parse::<u32>().map_err(|_| Failure::usage("--replicas takes a whole number."))).transpose()?;
            json!({ "kind": "kubernetes", "namespace": parsed.value("namespace"), "replicas": replicas })
        }
        _ => json!({ "kind": "dockerContainer", "image": parsed.value("image") }),
    };
    let spec =
        json!({ "name": name, "driver": driver, "platforms": parsed.values("platform"), "load": parsed.flag("load"), "makeDefault": parsed.flag("use") });
    serde_json::from_value::<NewBuilder>(spec.clone()).map_err(|e| Failure::usage(format!("Quayside can't make that builder: {e}")))?;
    Ok(spec)
}

fn create(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let spec = spec(parsed)?;
    let name = spec["name"].as_str().unwrap_or_default().to_string();
    let plan = ctx.call("builders.plan", json!({ "spec": spec }))?;
    if !ctx.json {
        ctx.out.tell(format!("Making {name} runs:"));
        for step in plan.as_array().into_iter().flatten() {
            ctx.out.tell(format!("  {}", step["command"].as_str().unwrap_or_default()));
            ctx.out.tell(format!("    {}", step["does"].as_str().unwrap_or_default()));
        }
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Create {name}?"), "--yes")? {
        return Err(Failure::declined("Nothing was made."));
    }
    let json = ctx.json;
    let mut shown = steps::Steps::default();
    let report = ctx.follow("builders.create", json!({ "spec": spec }), |out, note| {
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
        if failed && report["created"] == true {
            ctx.out.tell(format!("{name} was made but doesn't work. quayside builders remove {name} removes it."));
        }
    }
    Ok(if failed { exit::FAILED } else { exit::OK })
}

/// The builder by its name, or what was meant.
fn known(ctx: &mut Ctx, name: &str) -> Result<Value, Failure> {
    let list = ctx.call("builders.list", json!({}))?;
    let builders = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if let Some(builder) = builders.iter().find(|b| b["name"] == name) {
        return Ok(builder.clone());
    }
    let shown: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    let failure = Failure::not_found(format!("There's no builder named {shown}."));
    Err(match crate::cli::args::closest(name, builders.iter().filter_map(|b| b["name"].as_str())) {
        Some(near) => failure.with_hint(format!("Did you mean {near}?")),
        None => failure.with_hint("Run quayside builders to see them."),
    })
}

fn use_builder(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = parsed.required("builder");
    known(ctx, name)?;
    let answer = ctx.call("builders.use", json!({ "name": name }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!("docker build and Quayside's builds use {name} now."));
    }
    Ok(exit::OK)
}

fn remove(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let name = parsed.required("builder");
    known(ctx, name)?;
    if !ctx.json {
        ctx.out.tell(format!("Removing {name} removes its BuildKit container and its build cache. The images it built stay."));
    }
    if !parsed.flag("yes") && !ctx.confirm(&format!("Remove {name}?"), "--yes")? {
        return Err(Failure::declined("Nothing was removed."));
    }
    let answer = ctx.call("builders.remove", json!({ "name": name }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!("Removed {name}."));
    }
    Ok(exit::OK)
}

fn history(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let limit = parsed.number("limit", 50, 200)? as usize;
    let answer = ctx.call("builders.history", json!({ "builder": parsed.positional("builder") }))?;
    if answer["ability"]["list"] != true {
        let why = answer["ability"]["reason"].as_str().unwrap_or("This builder keeps no history Quayside can read.");
        return Err(Failure::unsupported(why));
    }
    let mut records = answer["records"].as_array().cloned().unwrap_or_default();
    records.truncate(limit);
    if ctx.json {
        ctx.out.json(&json!({ "records": records, "more": answer["more"] == true || records.len() < answer["records"].as_array().map_or(0, Vec::len) }));
        return Ok(exit::OK);
    }
    if records.is_empty() {
        if ctx.out.tty {
            ctx.out.say("This builder hasn't recorded any builds.");
        }
        return Ok(exit::OK);
    }
    let now = crate::timeline::now_ms();
    let rows: Vec<Vec<Cell>> = records
        .iter()
        .map(|r| {
            let status = r["status"].as_str().unwrap_or("completed");
            let tone = match status {
                "completed" => Tone::Ok,
                "running" => Tone::Busy,
                "error" => Tone::Bad,
                _ => Tone::Off,
            };
            let when = r["createdMs"].as_i64().map(|at| super::timeline::ago(at, now)).unwrap_or_default();
            let took = match (r["createdMs"].as_u64(), r["completedMs"].as_u64()) {
                (Some(start), Some(end)) if end >= start => steps::took(end - start),
                _ => String::new(),
            };
            let cached = r["cachedSteps"].as_u64().unwrap_or(0);
            let stepped = format!("{} of {}", r["completedSteps"], r["totalSteps"]) + &if cached > 0 { format!(", {cached} cached") } else { String::new() };
            vec![
                Cell::from(r["name"].as_str().unwrap_or_else(|| r["id"].as_str().unwrap_or_default())),
                Cell::lamp(tone, status),
                Cell::from(when),
                Cell::from(took),
                Cell::from(stepped),
                Cell::from(r["id"].as_str().unwrap_or_default()),
            ]
        })
        .collect();
    ctx.out.table(&["BUILD", "STATUS", "STARTED", "TOOK", "STEPS", "ID"], &rows, Some(0));
    if answer["more"] == true && ctx.out.tty {
        ctx.out.say(format!("Older builds are left out. The Builds page lists up to {}.", names::count(200, "build", "builds")));
    }
    Ok(exit::OK)
}

fn builders_list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (engine, _) = req.engine().await?;
        let list = crate::commands::buildx_builders(req.state(), engine, Caller::current()).await?;
        Ok(serde_json::to_value(list).unwrap_or_default())
    })
}

/// Builders for Tab completion. It never picks an engine: with none in use, there's nothing to offer.
fn builder_names(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let list = crate::commands::buildx_builders(req.state(), active.kind, Caller::current()).await?;
        Ok(list.iter().map(|b| json!([b.name, b.driver.clone().unwrap_or_default()])).collect())
    })
}

#[derive(serde::Deserialize)]
struct Spec {
    spec: NewBuilder,
}

#[derive(serde::Deserialize)]
struct Named {
    name: String,
}

fn plan(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Spec { spec } = req.params()?;
        let (engine, _) = req.engine().await?;
        let planned = crate::buildkit::commands::builder_plan(req.state(), engine, spec, Caller::current())?;
        Ok(serde_json::to_value(planned).unwrap_or_default())
    })
}

fn create_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Spec { spec } = req.params()?;
        let (engine, _) = req.engine().await?;
        let job = req.job("builder");
        let report = crate::buildkit::commands::builder_create(req.state(), engine, spec, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}

fn use_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Named { name } = req.params()?;
        let (engine, _) = req.engine().await?;
        crate::buildkit::commands::builder_use(req.state(), engine, name.clone(), Caller::current()).await?;
        Ok(json!({ "builder": name, "current": true }))
    })
}

fn remove_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Named { name } = req.params()?;
        let (engine, _) = req.engine().await?;
        crate::buildkit::commands::builder_remove(req.state(), engine, name.clone(), Caller::current()).await?;
        Ok(json!({ "builder": name, "removed": true }))
    })
}

fn history_list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            builder: Option<String>,
        }
        let params: Params = req.params()?;
        let (engine, _) = req.engine().await?;
        let list = crate::buildkit::commands::buildkit_history(req.state(), engine, params.builder, Caller::current()).await?;
        Ok(serde_json::to_value(list).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Parsed {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&CREATE, "builders create", &words).unwrap()
    }

    #[test]
    fn the_options_make_the_new_builder_dialogs_spec() {
        let container = spec(&parsed("multiarch --platform linux/amd64 --platform linux/arm64 --use")).unwrap();
        assert_eq!(
            container,
            json!({ "name": "multiarch", "driver": { "kind": "dockerContainer", "image": null }, "platforms": ["linux/amd64", "linux/arm64"], "load": false, "makeDefault": true })
        );
        let farm = spec(&parsed("farm -d remote --endpoint tcp://buildkit:1234")).unwrap();
        assert_eq!(farm["driver"], json!({ "kind": "remote", "endpoint": "tcp://buildkit:1234", "tls": null }));
        let pods = spec(&parsed("pods -d kubernetes --namespace ci --replicas 2")).unwrap();
        assert_eq!(pods["driver"], json!({ "kind": "kubernetes", "namespace": "ci", "replicas": 2 }));
        assert_eq!(spec(&parsed("farm -d remote")).unwrap_err().message, "A remote builder needs --endpoint, like tcp://buildkit:1234.");
        assert_eq!(spec(&parsed("farm -d remote --endpoint tcp://x:1 --cert c.pem")).unwrap_err().message, "--cert and --key go with --ca-cert.");
        assert_eq!(spec(&parsed("pods -d kubernetes --replicas two")).unwrap_err().exit_code(), 2);
        assert_eq!(spec(&parsed("-- -bad")).map(|_| ()).unwrap_err().exit_code(), 2, "the name is checked as Buildx checks it");
    }
}
