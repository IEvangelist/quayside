//! `quayside mirrors`: the registry mirrors in Settings > Registries, each with its health and how
//! often it answered, and whether the engine in use pulls through them. `mirrors test` runs
//! Settings' Test on each saved mirror, or on one that isn't saved yet.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit, steps},
    engine::mirrors::{self, commands as mirror_commands},
    telemetry::Caller,
};

const LIST: Command = Command {
    name: "list",
    summary: "List each registry's mirrors with their health",
    args: &[Arg::flag("refresh", None, "Check each mirror again rather than using a check from the last 10 minutes")],
    run: Some(list),
    examples: &[("quayside mirrors", "Each mirror, whether it answers, and whether the engine pulls through it")],
    ..Command::EMPTY
};

const TEST: Command = Command {
    name: "test",
    summary: "Test each saved mirror, or one by its address, as Settings' Test does",
    args: &[
        Arg::optional("mirror", "A mirror's address, saved or not, like https://mirror.gcr.io; every saved mirror unless you say"),
        Arg::value("registry", None, "<registry>", "The registry it mirrors (docker.io unless you say)"),
    ],
    run: Some(test),
    examples: &[
        ("quayside mirrors test", "Test every saved mirror; exits with 1 when one fails"),
        ("quayside mirrors test https://harbor.contoso.com/dockerhub-proxy", "Test a mirror before saving it"),
    ],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "mirrors",
    summary: "List registry mirrors with their health, and test them",
    order: 72,
    subcommands: &[LIST, TEST],
    default: Some("list"),
    methods: &[Method { name: "mirrors.list", handler: mirrors_list }, Method { name: "mirrors.test", handler: test_one }],
    examples: &[("quayside mirrors", "Each mirror with its health"), ("quayside mirrors test", "Test every saved mirror")],
    ..Command::EMPTY
};

/// Whether an engine uses what Quayside set, as a lamp: Settings' Apply states.
pub fn applied(state: &str) -> Tone {
    match state {
        "applied" => Tone::Ok,
        "needsRestart" | "notApplied" => Tone::Warn,
        "failed" => Tone::Bad,
        "readOnly" => Tone::Info,
        _ => Tone::Off,
    }
}

fn health(state: &str) -> Tone {
    match state {
        "ok" => Tone::Ok,
        "warn" => Tone::Warn,
        "down" => Tone::Bad,
        _ => Tone::Off,
    }
}

fn list(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    if ctx.out.err_tty && !ctx.json {
        ctx.out.progress("Checking each mirror…");
    }
    let answer = ctx.call("mirrors.list", json!({ "refresh": parsed.flag("refresh") }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let checks = answer["health"].as_array().cloned().unwrap_or_default();
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for registry in answer["registries"].as_array().into_iter().flatten() {
        let name = registry["upstream"].as_str().unwrap_or_default();
        for mirror in registry["mirrors"].as_array().into_iter().flatten() {
            let url = mirror["url"].as_str().unwrap_or_default();
            let check = checks.iter().find(|c| c["url"] == url && c["upstream"] == name);
            let state = check.map_or(Cell::lamp(Tone::Off, "not checked"), |c| {
                Cell::lamp(health(c["health"].as_str().unwrap_or_default()), c["summary"].as_str().unwrap_or_default())
            });
            let usage = &mirror["usage"];
            let served = match (usage["served"].as_u64().unwrap_or(0), usage["passed"].as_u64().unwrap_or(0)) {
                (0, 0) => String::new(),
                (served, passed) => format!("{served} served, {passed} passed on"),
            };
            rows.push(vec![Cell::from(name), Cell::from(url), state, Cell::from(served)]);
        }
    }
    if rows.is_empty() {
        ctx.out.progress_done();
        if ctx.out.tty {
            ctx.out.say("There are no registry mirrors. Add them in Quayside's Settings > Registries: quayside open settings/registries");
        }
    } else {
        ctx.out.table(&["REGISTRY", "MIRROR", "HEALTH", "SINCE QUAYSIDE STARTED"], &rows, Some(1));
    }
    if let Some(source) = answer["policy"]["source"].as_str() {
        let how = if answer["policy"]["locked"] == true { "sets these mirrors, and they can't change here" } else { "set where this list starts" };
        ctx.out.say(format!("Your organization's policy ({source}) {how}."));
    }
    let engine = &answer["engine"];
    if let Some(name) = engine["name"].as_str() {
        let line = ctx.out.lamp(applied(engine["state"].as_str().unwrap_or_default()), &format!("{name}: {}", engine["summary"].as_str().unwrap_or_default()));
        ctx.out.say(format!("\n{line}"));
    }
    Ok(exit::OK)
}

/// The mirrors to test: the one named, for the registry named, or every saved one.
fn targets(answer: &Value, parsed: &Parsed) -> Result<Vec<(String, String)>, Failure> {
    if let Some(url) = parsed.positional("mirror") {
        let registry = parsed.value("registry").unwrap_or("docker.io");
        mirrors::parse_upstream(registry).map_err(Failure::usage)?;
        mirrors::parse_mirror(url).map_err(Failure::usage)?;
        return Ok(vec![(registry.to_string(), url.to_string())]);
    }
    let wanted = parsed.value("registry");
    let all: Vec<(String, String)> = answer["registries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| wanted.is_none_or(|w| r["upstream"] == w))
        .flat_map(|r| {
            let upstream = r["upstream"].as_str().unwrap_or_default().to_string();
            r["mirrors"].as_array().into_iter().flatten().filter_map(move |m| Some((upstream.clone(), m["url"].as_str()?.to_string())))
        })
        .collect();
    if all.is_empty() {
        return Err(Failure::not_found("There are no saved mirrors to test.").with_hint("Give one's address: quayside mirrors test https://mirror.gcr.io"));
    }
    Ok(all)
}

fn test(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let saved = if parsed.positional("mirror").is_some() { Value::Null } else { ctx.call("mirrors.list", json!({ "refresh": false, "saved": true }))? };
    let json = ctx.json;
    let mut reports = Vec::new();
    let mut failed = false;
    for (n, (registry, url)) in targets(&saved, parsed)?.into_iter().enumerate() {
        if !json {
            ctx.out.say(format!("{}{url} for {registry}", if n > 0 { "\n" } else { "" }));
        }
        let mut shown = steps::Steps::default();
        let report = ctx.follow("mirrors.test", json!({ "upstream": registry, "url": url }), |out, note| {
            if !json {
                shown.show(out, &note["report"]["steps"]);
            }
        })?;
        failed |= report["verdict"]["status"] == "fail";
        if !json {
            shown.show(&mut ctx.out, &report["steps"]);
            steps::verdict(&mut ctx.out, &report["verdict"]);
        }
        reports.push(report);
    }
    if json {
        ctx.out.json(&Value::Array(reports));
    }
    Ok(if failed { exit::FAILED } else { exit::OK })
}

fn mirrors_list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            #[serde(default)]
            refresh: bool,
            /// Only the saved list: no checks, no engine.
            #[serde(default)]
            saved: bool,
        }
        let params: Params = req.params()?;
        let view = mirror_commands::registry_mirrors_get(Caller::current()).await?;
        if params.saved {
            return Ok(serde_json::to_value(view).unwrap_or_default());
        }
        let health = mirror_commands::registry_mirrors_health(params.refresh, Caller::current()).await?;
        let engine = match req.engine().await {
            Ok((kind, _)) => mirror_commands::registry_mirrors_engine_status(req.state(), kind, params.refresh, Caller::current()).await.ok(),
            Err(_) => None,
        };
        let mut answer = serde_json::to_value(view).unwrap_or_default();
        answer["health"] = json!(health);
        answer["engine"] = json!(engine);
        Ok(answer)
    })
}

fn test_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            upstream: String,
            url: String,
        }
        let params: Params = req.params()?;
        let job = req.job("mirror-test");
        let report =
            mirror_commands::registry_mirror_test(req.state(), params.upstream, params.url, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Parsed {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&TEST, "mirrors test", &words).unwrap()
    }

    #[test]
    fn every_saved_mirror_is_tested_unless_one_is_named() {
        let saved = json!({ "registries": [
            { "upstream": "docker.io", "mirrors": [{ "url": "https://mirror.gcr.io" }, { "url": "http://10.0.0.5:5000" }] },
            { "upstream": "ghcr.io", "mirrors": [{ "url": "https://ghcr-proxy.contoso.com" }] },
        ] });
        let all = targets(&saved, &parsed("")).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[2], ("ghcr.io".to_string(), "https://ghcr-proxy.contoso.com".to_string()));
        assert_eq!(targets(&saved, &parsed("--registry ghcr.io")).unwrap().len(), 1);
        assert_eq!(targets(&saved, &parsed("https://mirror.example.com")).unwrap(), [("docker.io".to_string(), "https://mirror.example.com".to_string())]);
        assert_eq!(targets(&saved, &parsed("ftp://mirror.example.com")).map(|_| ()).unwrap_err().exit_code(), 2);
        assert_eq!(targets(&json!({ "registries": [] }), &parsed("")).unwrap_err().exit_code(), 5);
        assert_eq!((applied("applied"), applied("notApplied"), applied("stopped")), (Tone::Ok, Tone::Warn, Tone::Off));
    }
}
