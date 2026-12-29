//! `quayside domains`: the names that open containers on this computer, such as
//! `web.shop.localhost`, with the container and port each opens and its address, as Settings >
//! Local domains and the Ports page show them. Local domains are a Labs feature: while it's off,
//! the command says how to turn it on and exits with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    features::FeatureId,
};

pub const COMMAND: Command = Command {
    name: "domains",
    summary: "List the names that open containers, such as web.shop.localhost",
    order: 45,
    run: Some(run),
    methods: &[Method { name: "domains.list", handler: list }],
    examples: &[
        ("quayside domains", "Each name, the container and port it opens, and its address"),
        ("quayside domains --json", "Everything Settings > Local domains shows, as JSON"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, _parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("domains.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    if let Some(why) = answer["unsupported"].as_str() {
        let line = ctx.out.lamp(Tone::Warn, why);
        ctx.out.say(line);
        return Ok(exit::OK);
    }
    let routes = answer["routes"].as_array().cloned().unwrap_or_default();
    if routes.is_empty() {
        if ctx.out.tty {
            ctx.out.say("No container has a name yet. A running container that publishes a web port gets one.");
        }
    } else {
        let rows: Vec<Vec<Cell>> = routes
            .iter()
            .map(|r| vec![Cell::from(r["name"].as_str().unwrap_or_default()), Cell::from(opens(r)), Cell::from(r["url"].as_str().unwrap_or("-"))])
            .collect();
        ctx.out.table(&["NAME", "OPENS", "ADDRESS"], &rows, Some(1));
    }
    if ctx.out.tty {
        for line in notes(&answer) {
            ctx.out.tell(line);
        }
    }
    Ok(exit::OK)
}

/// What a name opens: `shop-web-1:80`, or `web in shop (shop-web-1:80)` for an app's service.
fn opens(route: &Value) -> String {
    let s = |key: &str| route[key].as_str().unwrap_or_default();
    let port = route["containerPort"].as_u64().unwrap_or(0);
    match (route["app"].as_str(), route["service"].as_str()) {
        (Some(app), Some(service)) => format!("{service} in {app} ({}:{port})", s("container")),
        _ => format!("{}:{port}", s("container")),
    }
}

/// What a person needs to know under the list: a port Quayside couldn't use, and whether HTTPS is
/// trusted here.
fn notes(status: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for listener in [&status["http"], &status["https"]] {
        for skip in listener["skipped"].as_array().into_iter().flatten() {
            if let Some(reason) = skip["reason"].as_str() {
                lines.push(format!("{reason}."));
            }
        }
    }
    match (status["authority"].is_null(), status["trusted"] == Value::Bool(true)) {
        (true, _) => lines.push("HTTPS is off: there's no certificate authority. Settings > Local domains makes one.".into()),
        (false, false) => lines.push("Browsers warn about HTTPS until you trust Quayside's certificate authority in Settings > Local domains.".into()),
        (false, true) => {}
    }
    lines
}

fn list(_req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        if !crate::features::enabled(FeatureId::LocalDomains) {
            return Err(Failure::new("featureOff", crate::features::refusal(FeatureId::LocalDomains))
                .with_hint("Run quayside features on local-domains to turn it on."));
        }
        Ok(json!(crate::domains::status()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_it_opens_and_notes_say_what_to_do() {
        let service = json!({ "name": "web.shop.localhost", "container": "shop-web-1", "app": "shop", "service": "web", "containerPort": 80 });
        assert_eq!(opens(&service), "web in shop (shop-web-1:80)");
        assert_eq!(opens(&json!({ "container": "docs", "containerPort": 4000 })), "docs:4000");
        let status = json!({
            "http": { "skipped": [{ "port": 80, "reason": "System (PID 4) holds port 80" }] },
            "https": { "skipped": [] },
            "authority": { "name": "Quayside local domains 1a2b3c4d" },
            "trusted": false,
        });
        assert_eq!(
            notes(&status),
            ["System (PID 4) holds port 80.", "Browsers warn about HTTPS until you trust Quayside's certificate authority in Settings > Local domains."]
        );
        assert!(notes(&json!({ "authority": null }))[0].starts_with("HTTPS is off"));
    }
}
