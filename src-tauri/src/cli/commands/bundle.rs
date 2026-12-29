//! `quayside bundle`: offline bundles from a terminal. `show` reads one's manifest without the
//! app; `create` and `install` run in the app, as Settings > Organization's buttons do, and print
//! each item as it goes.

use std::path::Path;

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    org::bundle::{self, Choices, Group, Progress},
};

pub const COMMAND: Command = Command {
    name: "bundle",
    summary: "Make and install offline bundles of Quayside's tools, databases and images",
    order: 84,
    subcommands: &[SHOW, CREATE, INSTALL, KEY],
    ..Command::EMPTY
};

const FILE: Arg = Arg::positional("file", "The bundle, a .zip file");

const SHOW: Command = Command {
    name: "show",
    summary: "List what a bundle holds and check it's for this computer",
    args: &[FILE],
    run: Some(show_run),
    examples: &[("quayside bundle show quayside-offline.zip", "Each item with its version and where it goes")],
    ..Command::EMPTY
};

const CREATE: Command = Command {
    name: "create",
    summary: "Make a bundle of what Quayside downloads, for computers that can't",
    args: &[
        FILE,
        Arg::value(
            "include",
            None,
            "groups",
            "What to put in, separated by commas: docker-cli, scanners, databases, kubernetes, cosign, helpers, templates. All but templates when left out",
        ),
        Arg::value("sign", None, "key", "Sign it with this private key, a PEM file such as quayside bundle key writes"),
    ],
    run: Some(create_run),
    methods: &[Method { name: "bundle.create", handler: create }],
    examples: &[
        ("quayside bundle create offline.zip --include cosign,helpers", "cosign and the helper images"),
        ("quayside bundle create offline.zip --sign quayside-bundle.key", "Everything but template images, signed"),
    ],
    ..Command::EMPTY
};

const INSTALL: Command = Command {
    name: "install",
    summary: "Check a bundle, then install it into Quayside and the engine in use",
    args: &[FILE],
    run: Some(install_run),
    methods: &[Method { name: "bundle.install", handler: install }],
    examples: &[("quayside bundle install quayside-offline.zip", "Checks every file, then installs each item")],
    ..Command::EMPTY
};

const KEY: Command = Command {
    name: "key",
    summary: "Make a key pair to sign bundles with",
    args: &[Arg::positional("folder", "Where to write quayside-bundle.key and quayside-bundle.pub")],
    run: Some(key_run),
    examples: &[("quayside bundle key .", "The private key to sign with, and the public key a policy names")],
    ..Command::EMPTY
};

fn absolute(file: &str) -> Result<String, Failure> {
    let path = Path::new(file);
    let path = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().map_err(|e| Failure::failed(e.to_string()))?.join(path) };
    Ok(path.to_string_lossy().into_owned())
}

fn show_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let view = bundle::inspect(Path::new(&absolute(parsed.required("file"))?), &bundle::Shipped).map_err(|e| Failure::failed(e.to_string()))?;
    if ctx.json {
        ctx.out.json(&serde_json::to_value(&view).unwrap_or_default());
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = view
        .manifest
        .items
        .iter()
        .zip(&view.destinations)
        .map(|(item, to)| {
            vec![
                Cell::from(item.name.as_str()),
                Cell::from(item.version.as_str()),
                Cell::from(format!("{} MB", item.size.div_ceil(1 << 20))),
                Cell::from(to.as_str()),
            ]
        })
        .collect();
    ctx.out.table(&["ITEM", "VERSION", "SIZE", "GOES TO"], &rows, Some(3));
    ctx.out.say(match &view.signature {
        bundle::SignatureState::Verified { fingerprint } => format!("Signed with your organization's key, SHA-256 {}", &fingerprint[..16]),
        bundle::SignatureState::Signed { fingerprint } => format!("Signed with key SHA-256 {}, which no policy names", &fingerprint[..16]),
        bundle::SignatureState::Unsigned => "Not signed".to_string(),
    });
    Ok(exit::OK)
}

fn key_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let folder = absolute(parsed.required("folder"))?;
    let (private, public, key) = bundle::signing::write_pair(Path::new(&folder)).map_err(Failure::failed)?;
    if ctx.json {
        ctx.out.json(&json!({ "privateKey": private, "publicKey": public, "fingerprint": key.fingerprint() }));
        return Ok(exit::OK);
    }
    for path in [&private, &public] {
        ctx.out.say(format!("{} {}", ctx.out.lamp(Tone::Ok, "Wrote"), path.display()));
    }
    ctx.out.say(format!(
        "Sign bundles with {} and keep it private. Name {} in bundles.publicKey; its SHA-256 is {}.",
        private.display(),
        public.display(),
        key.fingerprint()
    ));
    Ok(exit::OK)
}

/// Prints one line per item as the app reports it.
fn progress_line(ctx_out: &mut crate::cli::Out, note: Value) {
    let Ok(p) = serde_json::from_value::<ProgressNote>(note) else { return };
    let tone = match p.phase.as_str() {
        "done" => Tone::Ok,
        "skipped" => Tone::Warn,
        _ => return,
    };
    let word = if p.phase == "done" { "done" } else { "skipped" };
    ctx_out.tell(format!("{} {} of {}: {}{}", ctx_out.lamp(tone, word), p.index, p.total, p.name, p.note.map(|n| format!(" ({n})")).unwrap_or_default()));
}

#[derive(serde::Deserialize)]
struct ProgressNote {
    name: String,
    index: usize,
    total: usize,
    phase: String,
    note: Option<String>,
}

fn create_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let path = absolute(parsed.required("file"))?;
    let groups: Vec<String> = match parsed.value("include") {
        Some(list) => list.split(',').map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect(),
        None => ["docker-cli", "scanners", "databases", "kubernetes", "cosign", "helpers"].map(String::from).into(),
    };
    let json = ctx.json;
    let sign_key = parsed.value("sign").map(absolute).transpose()?;
    let answer = ctx.follow("bundle.create", json!({ "path": path, "groups": groups, "signKey": sign_key }), |out, note| {
        if !json {
            progress_line(out, note);
        }
    })?;
    if json {
        ctx.out.json(&answer);
    } else {
        ctx.out.say(format!(
            "{} {} ({} MB)",
            ctx.out.lamp(Tone::Ok, "Made"),
            answer["path"].as_str().unwrap_or_default(),
            answer["bytes"].as_u64().unwrap_or(0).div_ceil(1 << 20)
        ));
    }
    Ok(exit::OK)
}

fn group_of(name: &str) -> Result<Group, Failure> {
    Ok(match name {
        "docker-cli" => Group::DockerCli,
        "scanners" => Group::Scanners,
        "databases" => Group::Databases,
        "kubernetes" => Group::Kubernetes,
        "cosign" => Group::Cosign,
        "helpers" => Group::Helpers,
        "templates" => Group::Templates,
        other => {
            let shown: String = other.chars().filter(|c| !c.is_control()).take(40).collect();
            return Err(Failure::usage(format!("A bundle has no {shown}. Use docker-cli, scanners, databases, kubernetes, cosign, helpers or templates.")));
        }
    })
}

fn create(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Params {
            path: String,
            groups: Vec<String>,
            #[serde(default)]
            sign_key: Option<String>,
        }
        let params: Params = req.params()?;
        let groups = params.groups.iter().map(|g| group_of(g)).collect::<Result<Vec<_>, _>>()?;
        let data_dir = req.state().data_dir();
        let notes = req.notes.clone();
        let mut on = move |p: Progress| {
            let _ = notes.send(serde_json::to_value(p).unwrap_or_default());
        };
        let source = bundle::Online { data_dir: data_dir.clone() };
        let choices = Choices { groups, os: None, arch: None, sign_key: params.sign_key };
        let created = bundle::create(&source, &data_dir, &choices, Path::new(&params.path), &req.cancel, &mut on).await?;
        Ok(serde_json::to_value(created).unwrap_or_default())
    })
}

fn install_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let path = absolute(parsed.required("file"))?;
    let json = ctx.json;
    let answer = ctx.follow("bundle.install", json!({ "path": path }), |out, note| {
        if !json {
            progress_line(out, note);
        }
    })?;
    if json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| {
            let outcome = i["outcome"].as_str().unwrap_or_default();
            let tone = match outcome {
                "waiting" => Tone::Warn,
                "refused" => Tone::Bad,
                _ => Tone::Ok,
            };
            vec![Cell::from(i["name"].as_str().unwrap_or_default()), Cell::lamp(tone, outcome), Cell::from(i["note"].as_str().unwrap_or_default())]
        })
        .collect();
    ctx.out.table(&["ITEM", "STATE", "NOTES"], &rows, Some(2));
    Ok(exit::OK)
}

fn install(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            path: String,
        }
        let params: Params = req.params()?;
        let data_dir = req.state().data_dir();
        let backend = req.engine().await.ok().map(|(_, b)| b);
        let notes = req.notes.clone();
        let mut on = move |p: Progress| {
            let _ = notes.send(serde_json::to_value(p).unwrap_or_default());
        };
        let installed = bundle::install(&data_dir, Path::new(&params.path), &bundle::Shipped, backend.as_ref(), &req.cancel, &mut on).await?;
        Ok(serde_json::to_value(installed).unwrap_or_default())
    })
}
