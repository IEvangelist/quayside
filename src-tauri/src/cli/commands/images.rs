//! `quayside images updates`: whether a newer image is published under each tag on the engine
//! Quayside uses, as the Images page's Updates column shows it. The app checks with
//! `layers::updates::check`, as Check for Updates and the MCP tool `check_image_updates` do: it
//! reads manifests, downloads no layers, and reuses answers less than 6 hours old unless
//! `--refresh`. Taking an update stays in the window, on the image's Updates tab, which shows what
//! it changes and who signed it first.

use std::path::Path;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit, names},
    engine::{Backend, error::EngineError, model::Container},
    layers::updates::{self, Applied, Check, CheckEvent},
};

/// `quayside images`, whose one command is `updates`.
pub const COMMAND: Command =
    Command { name: "images", summary: "Check images for newer versions published under their tags", order: 43, subcommands: &[UPDATES], ..Command::EMPTY };

const UPDATES: Command = Command {
    name: "updates",
    summary: "Check tagged images for updates, as Check for Updates on the Images page does",
    args: &[
        Arg::optional("image", "One image by its tag, such as postgres:17-alpine; every tagged image otherwise").complete(Complete::App("images.tags")),
        Arg::flag("refresh", None, "Ask the registries again about tags checked in the last 6 hours"),
    ],
    run: Some(run),
    methods: &[Method { name: "images.updates", handler: check }, Method { name: "images.tags", handler: tags }],
    examples: &[
        ("quayside images updates", "Each tagged image: up to date, an update and when it was published, or why it couldn't be checked"),
        ("quayside images updates postgres:17-alpine", "One image: the digest you have, the one its tag names now, and the containers on it"),
        ("quayside images updates --refresh --json", "Ask every registry again and print the results as JSON"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    // Checked here too, so a name that can't be a tag doesn't start Quayside first.
    let image = parsed.positional("image").map(tag).transpose()?;
    let progress = ctx.out.err_tty && !ctx.json;
    let named = image.clone();
    let answer = ctx.follow("images.updates", json!({ "image": image, "refresh": parsed.flag("refresh") }), |out, note| {
        if let Some(total) = note["total"].as_u64().filter(|n| progress && *n > 0) {
            out.tell(match &named {
                Some(image) => format!("Checking {image} for an update…"),
                None => format!("Checking {} for updates…", names::count(total, "image", "images")),
            });
        }
    })?;
    let first = &answer["images"][0];
    // A named image its registry couldn't answer for is a check that failed.
    let code = if image.is_some() && !answered(first) { exit::FAILED } else { exit::OK };
    if ctx.json {
        ctx.out.json(&answer);
    } else if image.is_some() {
        one(ctx, first);
    } else {
        list(ctx, &answer);
    }
    Ok(code)
}

/// The tag someone means: `postgres` is `postgres:latest`. A digest never moves, so it has no update.
fn tag(image: &str) -> Result<String, Failure> {
    let image = image.trim();
    let shown: String = image.chars().filter(|c| !c.is_control()).take(80).collect();
    if image.contains('@') {
        return Err(Failure::usage(format!("{shown} names a digest, which never changes. Give the image's tag, such as postgres:17.")));
    }
    let name = image.rsplit('/').next().unwrap_or(image);
    let full = if name.contains(':') { image.to_string() } else { format!("{image}:latest") };
    updates::target(&full).map(|_| full).ok_or_else(|| Failure::usage(format!("{shown} isn't an image tag, such as postgres:17-alpine.")))
}

/// Whether the registry answered: the image is up to date, has an update, or was built here.
fn answered(c: &Value) -> bool {
    matches!(c["status"].as_str(), Some("upToDate" | "updateAvailable" | "local"))
}

/// An image's state in the Images page's words: a lamp, its word, and what goes after it.
pub fn status(c: &Value) -> (Tone, &'static str, String) {
    match c["status"].as_str() {
        Some("updateAvailable") => (Tone::Info, "update available", published(c).map(|p| format!("published {p}")).unwrap_or_default()),
        Some("upToDate") => (Tone::Ok, "up to date", String::new()),
        Some("local") => (Tone::Off, "built here", String::new()),
        Some("needsSignIn") => (Tone::Warn, "can't check", reason(c)),
        _ => (Tone::Off, "can't check", reason(c)),
    }
}

/// The day the newer image was published.
fn published(c: &Value) -> Option<&str> {
    c["published"].as_str().map(|p| p.get(..10).unwrap_or(p))
}

fn reason(c: &Value) -> String {
    c["reason"].as_str().filter(|r| !r.trim().is_empty()).unwrap_or("Its registry didn't say why.").to_string()
}

fn containers(c: &Value) -> Vec<&str> {
    c["containers"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn list(ctx: &mut Ctx, answer: &Value) {
    let images = answer["images"].as_array().cloned().unwrap_or_default();
    if images.is_empty() {
        if ctx.out.tty {
            let on = answer["engine"].as_str().and_then(|id| names::engine_named(id).ok()).map_or("this engine", |k| k.display_name());
            ctx.out.say(format!("There are no tagged images on {on}."));
        }
        return;
    }
    let rows: Vec<Vec<Cell>> = images
        .iter()
        .map(|c| {
            let (tone, word, note) = status(c);
            vec![Cell::from(c["image"].as_str().unwrap_or_default()), Cell::lamp(tone, word), Cell::from(containers(c).join(", ")), Cell::from(note)]
        })
        .collect();
    ctx.out.table(&["IMAGE", "STATUS", "USED BY", "NOTES"], &rows, Some(3));
    for line in totals(&answer["summary"], &images) {
        ctx.out.tell(line);
    }
}

/// What a check of every image adds up to, for under its table.
fn totals(summary: &Value, images: &[Value]) -> Vec<String> {
    let n = |key: &str| summary[key].as_u64().unwrap_or(0);
    let (available, problems, cached) = (n("available"), n("problems"), n("cached"));
    let mut first = match available {
        0 => "No image has an update".to_string(),
        _ => names::count(available, "image has an update", "images have updates"),
    };
    if problems > 0 {
        first.push_str(&format!(", and {} couldn't be checked", names::count(problems, "image", "images")));
    }
    first.push('.');
    if cached > 0 {
        first.push_str(" Answers less than 6 hours old were reused; --refresh asks again.");
    }
    let mut lines = vec![first];
    if available > 0 {
        let updated: Vec<&str> = images.iter().filter(|c| c["status"] == "updateAvailable").filter_map(|c| c["image"].as_str()).collect();
        let page = if let [only] = updated.as_slice() { (*only).to_string() } else { "<image>".to_string() };
        lines.push(format!("An image's page in Quayside shows what its update changes and takes it: quayside open images/{page}"));
    }
    lines
}

fn one(ctx: &mut Ctx, c: &Value) {
    let image = c["image"].as_str().unwrap_or_default();
    let (tone, _, _) = status(c);
    let headline = match c["status"].as_str() {
        Some("updateAvailable") => format!("{image} has an update{}.", published(c).map(|p| format!(", published {p}")).unwrap_or_default()),
        Some("upToDate") => format!("{image} is up to date."),
        Some("local") => format!("{image} was built or loaded here, so there's no registry digest to compare it with."),
        _ => format!("Quayside couldn't check {image}. {}", reason(c)),
    };
    let line = ctx.out.lamp(tone, &headline);
    ctx.out.say(line);
    let current = c["current"].as_str();
    let on = containers(c);
    let facts = [
        ("Current", current.map(str::to_string)),
        ("Latest", c["latest"].as_str().filter(|l| Some(*l) != current).map(str::to_string)),
        ("Used by", (!on.is_empty()).then(|| on.join(", "))),
    ];
    for (label, value) in facts {
        if let Some(value) = value {
            ctx.out.say(format!("{:<9}{value}", format!("{label}:")));
        }
    }
    if let Some(until) = c["rollBackUntil"].as_str() {
        ctx.out.say(format!("Roll Back on its Updates tab puts the previous image back until {}.", until.get(..10).unwrap_or(until)));
    }
    match c["status"].as_str() {
        Some("updateAvailable") => {
            ctx.out.tell(format!("Its page in Quayside shows what the update changes and who signed it, and takes it: quayside open images/{image}"))
        }
        Some("needsSignIn") => ctx.out.tell("Sign in to its registry in Quayside: quayside open settings/registries"),
        _ => {}
    }
}

#[derive(serde::Deserialize)]
struct Params {
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    refresh: bool,
}

fn check(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let params: Params = req.params()?;
        let reference = params.image.as_deref().map(tag).transpose()?;
        let (_, backend) = req.engine().await?;
        let data_dir = req.state().data_dir();
        let notes = req.notes.clone();
        let on_total = move |total: usize| {
            let _ = notes.send(json!({ "total": total }));
        };
        report(&backend, &data_dir, reference, params.refresh, &req.cancel, on_total).await
    })
}

/// Checks `reference`, or every tagged image, and answers as `--json` prints it. `on_total` hears
/// how many images the check covers before it asks any registry.
pub(crate) async fn report(
    backend: &Backend,
    data_dir: &Path,
    reference: Option<String>,
    refresh: bool,
    token: &CancellationToken,
    mut on_total: impl FnMut(usize) + Send,
) -> Result<Value, Failure> {
    let kind = backend.kind;
    let refs = reference.clone().map(|r| vec![r]);
    let mut checks = Vec::new();
    let summary = updates::check(backend, data_dir, refs.as_deref(), refresh, token, |event| match event {
        CheckEvent::Started { total } => on_total(total),
        CheckEvent::Checked { checks: more, .. } => checks.extend(more),
    })
    .await
    .map_err(|e| match e {
        // With at most one tag named, the only check refused is one while another is running.
        EngineError::InvalidInput(message) => Failure::failed(message).with_hint("Wait for that check to finish, then try again."),
        other => Failure::from(other),
    })?;
    if let Some(reference) = reference.filter(|_| checks.is_empty()) {
        return Err(Failure::not_found(format!("There's no image {reference} on {}.", kind.display_name()))
            .with_hint("Run quayside images updates to check every tagged image."));
    }
    updates::by_urgency(&mut checks);
    let running = backend.containers().await?;
    let store = updates::read(data_dir);
    let now = updates::now_ms();
    let images: Vec<Value> = checks.iter().map(|c| item(c, &running, store.undoable(kind, &c.reference, now))).collect();
    Ok(json!({ "engine": names::engine_id(kind), "summary": summary, "images": images }))
}

/// One image's result as `--json` prints it: the fields of the MCP tool `check_image_updates`,
/// the containers on the image, and until when the update last taken can be rolled back.
fn item(c: &Check, containers: &[Container], undoable: Option<&Applied>) -> Value {
    let on: Vec<&str> = updates::target(&c.reference)
        .map(|t| containers.iter().filter(|x| updates::runs(&x.image, &t, &c.image_id)).map(|x| x.name.as_str()).collect())
        .unwrap_or_default();
    let mut value = json!({
        "image": c.reference,
        "status": c.status,
        "current": c.current,
        "latest": c.latest,
        "published": c.published,
        "reason": c.message,
        "containers": on,
    });
    if let Some(until) = undoable.and_then(|a| rfc3339(a.until_ms)) {
        value["rollBackUntil"] = json!(until);
    }
    value
}

fn rfc3339(ms: u64) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
    at.format(&time::format_description::well_known::Rfc3339).ok()
}

/// Tagged images for shell completion. It never picks an engine: with none in use, there's
/// nothing to complete.
fn tags(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let Some(active) = req.state().active() else { return Ok(json!([])) };
        let images = req.state().backend_for(active.kind)?.images().await?;
        let mut list: Vec<String> = images
            .iter()
            .filter_map(|i| Some(format!("{}:{}", i.repository.as_deref()?, i.tag.as_deref()?)))
            .filter(|r| updates::target(r).is_some())
            .collect();
        list.sort();
        list.dedup();
        Ok(json!(list))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::model::{ContainerState, EngineKind},
        layers::updates::Status,
    };

    #[test]
    fn a_name_without_a_tag_means_latest_and_a_digest_is_refused() {
        assert_eq!(tag("postgres").unwrap(), "postgres:latest");
        assert_eq!(tag(" postgres:17-alpine ").unwrap(), "postgres:17-alpine");
        assert_eq!(tag("localhost:5000/team/app").unwrap(), "localhost:5000/team/app:latest", "a registry's port isn't a tag");
        let digest = tag("alpine@sha256:0000000000000000000000000000000000000000000000000000000000000001").unwrap_err();
        assert_eq!(digest.exit_code(), exit::USAGE);
        assert!(digest.message.contains("names a digest"), "{}", digest.message);
        assert_eq!(tag("--rm").unwrap_err().exit_code(), exit::USAGE);
    }

    #[test]
    fn statuses_read_as_the_images_page_shows_them() {
        let c = |status: &str| json!({ "status": status, "published": "2026-12-20T09:14:00Z", "reason": "ghcr.io wants a sign-in." });
        assert_eq!(status(&c("updateAvailable")), (Tone::Info, "update available", "published 2026-12-20".into()));
        assert_eq!(status(&c("upToDate")), (Tone::Ok, "up to date", String::new()));
        assert_eq!(status(&c("local")), (Tone::Off, "built here", String::new()));
        assert_eq!(status(&c("needsSignIn")), (Tone::Warn, "can't check", "ghcr.io wants a sign-in.".into()));
        assert_eq!(status(&json!({ "status": "error", "reason": null })).2, "Its registry didn't say why.");
        assert!(answered(&c("local")) && !answered(&c("notFound")) && !answered(&Value::Null));
    }

    #[test]
    fn the_totals_count_updates_and_problems_and_point_at_the_one_update() {
        let images = [json!({ "image": "postgres:17-alpine", "status": "updateAvailable" }), json!({ "image": "redis:8", "status": "upToDate" })];
        let summary = json!({ "checked": 3, "available": 1, "problems": 1, "cached": 2 });
        assert_eq!(
            totals(&summary, &images),
            [
                "1 image has an update, and 1 image couldn't be checked. Answers less than 6 hours old were reused; --refresh asks again.",
                "An image's page in Quayside shows what its update changes and takes it: quayside open images/postgres:17-alpine",
            ]
        );
        assert_eq!(totals(&json!({ "checked": 2, "available": 0, "problems": 0, "cached": 0 }), &images[1..]), ["No image has an update."]);
    }

    #[test]
    fn a_result_names_the_containers_on_the_image_and_how_long_it_can_be_rolled_back() {
        let container = |name: &str, image: &str| Container {
            id: format!("{name}-id"),
            name: name.into(),
            image: image.into(),
            command: None,
            state: ContainerState::Running,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
            devcontainer: None,
        };
        let check = Check {
            reference: "postgres:17-alpine".into(),
            image_id: format!("sha256:{}", "a1".repeat(32)),
            status: Status::UpdateAvailable,
            current: Some("sha256:old".into()),
            latest: Some("sha256:new".into()),
            published: Some("2026-12-20T09:14:00Z".into()),
            message: None,
            registry: "docker.io".into(),
            checked_ms: 0,
        };
        let running = [container("shop-db-1", "docker.io/library/postgres:17-alpine"), container("cache", "redis:8")];
        let applied = Applied {
            engine: EngineKind::Docker,
            reference: "postgres:17-alpine".into(),
            previous_id: "sha256:before".into(),
            previous_digest: None,
            id: check.image_id.clone(),
            digest: "sha256:new".into(),
            containers: vec!["shop-db-1".into()],
            at_ms: 0,
            until_ms: 1_798_416_000_000,
            rolled_back_ms: None,
            saved: None,
        };
        let value = item(&check, &running, Some(&applied));
        assert_eq!(value["containers"], json!(["shop-db-1"]), "however the container names the tag");
        assert_eq!((value["status"].as_str(), value["published"].as_str()), (Some("updateAvailable"), Some("2026-12-20T09:14:00Z")));
        assert_eq!(value["rollBackUntil"], "2026-12-28T00:00:00Z");
        assert!(item(&check, &[], None).get("rollBackUntil").is_none());
    }
}
