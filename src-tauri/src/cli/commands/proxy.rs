//! `quayside proxy`: the proxy settings in Settings > Network, what each address Quayside reaches
//! goes through, and whether the engine and new containers use them. `proxy test` runs Settings'
//! Test: it connects to each address through the proxy and says what went wrong and how to fix it.

use serde_json::{Value, json};

use crate::{
    cli::{BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, exit, names, steps},
    telemetry::Caller,
};

const SHOW: Command = Command {
    name: "show",
    summary: "Show the proxy settings and what goes through them",
    run: Some(show),
    examples: &[("quayside proxy", "The proxy mode, the proxy each address goes through, and the engine's")],
    ..Command::EMPTY
};

const TEST: Command = Command {
    name: "test",
    summary: "Connect to each address through the proxy, as Settings' Test does",
    run: Some(test),
    examples: &[("quayside proxy test", "Each connection step by step; exits with 1 when one fails")],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "proxy",
    summary: "Show the proxy settings, and test them",
    order: 72,
    subcommands: &[SHOW, TEST],
    default: Some("show"),
    methods: &[Method { name: "proxy.show", handler: proxy_show }, Method { name: "proxy.test", handler: test_settings }],
    examples: &[("quayside proxy", "The proxy settings and what goes through them"), ("quayside proxy test", "Test them")],
    ..Command::EMPTY
};

/// The mode in Settings > Network's words.
fn mode(settings: &Value) -> String {
    match settings["mode"].as_str().unwrap_or_default() {
        "manual" => {
            let http = settings["httpProxy"].as_str().unwrap_or_default();
            let https = settings["httpsProxy"].as_str().filter(|h| !h.is_empty() && *h != http);
            match https {
                Some(https) => format!("Quayside uses {http} for http:// addresses and {https} for https:// ones."),
                None => format!("Quayside uses the proxy {http}."),
            }
        }
        "pac" => format!("Quayside uses the auto-config script at {}.", settings["pacUrl"].as_str().unwrap_or_default()),
        "off" => "Quayside connects directly, whatever the system's settings say.".into(),
        _ => "Quayside uses the system's proxy settings.".into(),
    }
}

fn show(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("proxy.show", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let status = &answer["status"];
    ctx.out.say(mode(&status["settings"]));
    if let Some(bypass) = status["settings"]["bypass"].as_str().filter(|b| !b.is_empty() && status["settings"]["mode"] == "manual") {
        ctx.out.say(format!("These connect directly: {bypass}"));
    }
    let rows: Vec<Vec<Cell>> = status["routes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            vec![
                Cell::from(r["label"].as_str().unwrap_or_default()),
                Cell::from(r["host"].as_str().unwrap_or_default()),
                Cell::from(r["proxy"].as_str().unwrap_or("directly")),
            ]
        })
        .collect();
    if !rows.is_empty() {
        ctx.out.say("");
        ctx.out.table(&["FOR", "ADDRESS", "GOES THROUGH"], &rows, Some(1));
    }
    let certificates = status["certificates"].as_array().map_or(0, Vec::len) as u64;
    let mut facts = vec![format!("{} added", names::count(certificates, "certificate", "certificates"))];
    if status["signedIn"] == true {
        facts.push(format!("signed in to the proxy as {}", status["settings"]["username"].as_str().unwrap_or_default()));
    }
    ctx.out.say(format!("\n{}.", capitalized(&facts.join(", "))));
    let notes: Vec<&Value> = status["notes"].as_array().into_iter().flatten().collect();
    for note in notes.iter().rev().take(3).rev() {
        ctx.out.tell(format!("{}: {}", note["host"].as_str().unwrap_or_default(), note["text"].as_str().unwrap_or_default()));
    }
    let engine = &answer["engine"];
    if let Some(name) = engine["name"].as_str() {
        let line = ctx.out.lamp(
            super::mirrors::applied(engine["state"].as_str().unwrap_or_default()),
            &format!("{name}: {}", engine["summary"].as_str().unwrap_or_default()),
        );
        ctx.out.say(line);
    }
    let containers = &answer["containers"];
    if !containers.is_null() {
        let proxy = if containers["proxy"] == true { "get the proxy" } else { "don't get the proxy" };
        let certs = if containers["certificates"] == true { "trust the added certificates" } else { "don't get the added certificates" };
        ctx.out.say(format!("New containers {proxy} and {certs}."));
    }
    Ok(exit::OK)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn test(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let json = ctx.json;
    let mut shown = steps::Steps::default();
    let report = ctx.follow("proxy.test", json!({}), |out, note| {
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

fn proxy_show(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let status = crate::http::commands::network_status(req.state(), Caller::current()).await?;
        let containers = crate::engine::proxy::commands::network_containers_status(Caller::current()).await.ok();
        let engine = match req.engine().await {
            Ok((kind, _)) => crate::engine::proxy::commands::network_engine_status(req.state(), kind, false, Caller::current()).await.ok(),
            Err(_) => None,
        };
        Ok(json!({ "status": status, "engine": engine, "containers": containers }))
    })
}

fn test_settings(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let job = req.job("proxy-test");
        let report = crate::http::commands::network_test(req.state(), None, job.id.clone(), req.channel("report"), Caller::current()).await?;
        Ok(serde_json::to_value(report).unwrap_or_default())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_reads_as_settings_says_it() {
        assert_eq!(mode(&json!({ "mode": "manual", "httpProxy": "http://proxy:8080", "httpsProxy": "" })), "Quayside uses the proxy http://proxy:8080.");
        assert_eq!(
            mode(&json!({ "mode": "manual", "httpProxy": "http://proxy:8080", "httpsProxy": "http://secure:8443" })),
            "Quayside uses http://proxy:8080 for http:// addresses and http://secure:8443 for https:// ones."
        );
        assert_eq!(mode(&json!({ "mode": "system" })), "Quayside uses the system's proxy settings.");
        assert_eq!(capitalized("2 certificates added"), "2 certificates added");
        assert_eq!(capitalized("no certificates"), "No certificates");
    }
}
