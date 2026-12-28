//! `quayside open [<page>]`: shows Quayside's window, on a page when one is named. Pages are the
//! ones a `quayside://open` link can open, with a Settings section (`settings/docker-api`) or one
//! item on a page (`containers/web`) as `show_in_quayside` gives agents. Starts Quayside, with its
//! window showing, when it isn't running.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit},
    links,
};

pub const COMMAND: Command = Command {
    name: "open",
    summary: "Open Quayside's window, on a page if you name one",
    order: 30,
    args: &[Arg::optional(
        "page",
        "A page such as containers, a Settings section such as settings/updates, one item such as containers/web, or a quayside:// link",
    )
    .complete(Complete::Suggest(links::PAGES))],
    run: Some(run),
    methods: &[Method { name: "open", handler: open }],
    examples: &[
        ("quayside open", "Show Quayside's window, starting it if needed"),
        ("quayside open containers/web", "The details of the container named web"),
        ("quayside open settings/docker-api", "Settings, at the Docker API section"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let page = parsed.positional("page");
    if let Some(page) = page {
        // Checked here too, so a page that doesn't exist doesn't start Quayside first.
        route(page)?;
    }
    if !ctx.running()? {
        if ctx.no_launch {
            return Err(Failure::not_running("Quayside isn't running.").with_hint("Leave out --no-launch to start it."));
        }
        ctx.start_app(true)?;
    }
    let answer = ctx.call("open", json!({ "page": page }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else if let Some(route) = answer["route"].as_str() {
        ctx.out.say(format!("Opened Quayside at {route}."));
    } else {
        ctx.out.say("Opened Quayside.");
    }
    Ok(exit::OK)
}

/// The window's route for what `quayside open` was given.
pub fn route(page: &str) -> Result<String, Failure> {
    let shown: String = page.chars().filter(|c| !c.is_control()).take(80).collect();
    let page = page.trim();
    let missing = || {
        Failure::not_found(format!("Quayside has no page {shown}."))
            .with_hint(format!("Pages: {}. Settings sections go after settings/.", links::PAGES.join(", ")))
    };
    if page.starts_with("quayside://") {
        return links::route(page)
            .ok_or_else(|| Failure::not_found(format!("{shown} doesn't open a page in Quayside.")).with_hint("Links look like quayside://open/containers."));
    }
    let page = page.trim_start_matches('/');
    if let Some(section) = page.strip_prefix("settings/") {
        return links::route(&format!("quayside://open/settings?section={section}")).ok_or_else(missing);
    }
    if let Some((name, item)) = page.split_once('/').filter(|(_, item)| !item.is_empty()) {
        return crate::mcp::tools::route(name, Some(item)).map_err(Failure::not_found);
    }
    links::route(&format!("quayside://open/{page}")).ok_or_else(missing)
}

fn open(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            page: Option<String>,
        }
        let Some(page) = req.params::<Params>()?.page else {
            crate::tray::show_main(&req.app);
            return Ok(json!({ "route": null }));
        };
        let route = route(&page)?;
        links::show(&req.app, route.clone());
        Ok(json!({ "route": route }))
    })
}

#[cfg(test)]
mod tests {
    use super::route;

    #[test]
    fn pages_sections_items_and_links_become_routes() {
        assert_eq!(route("containers").unwrap(), "/containers");
        assert_eq!(route("/images").unwrap(), "/images");
        assert_eq!(route("settings").unwrap(), "/settings");
        assert_eq!(route("settings/docker-api").unwrap(), "/settings?section=docker-api");
        assert_eq!(route("extensions?tab=marketplace").unwrap(), "/extensions?tab=marketplace");
        assert_eq!(route("containers/web").unwrap(), "/containers/web");
        assert_eq!(route("images/library/redis:latest").unwrap(), "/images/library%2Fredis%3Alatest");
        assert_eq!(route("quayside://open/volumes").unwrap(), "/volumes");
    }

    #[test]
    fn anything_else_is_not_found() {
        for page in ["nowhere", "settings/Docker API", "quayside://elsewhere", "storage/x", "containers/../settings", "containers?run=1"] {
            let failure = route(page).unwrap_err();
            assert_eq!(failure.exit_code(), 5, "{page}: {}", failure.message);
        }
        assert!(route("nowhere").unwrap_err().hint.unwrap().contains("containers, images"));
    }
}
