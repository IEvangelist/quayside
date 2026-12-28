//! `quayside diagnose`: Diagnostics' health checks in the terminal (the engine, registries, the
//! network, storage, Labs), and with `--bundle` the same zip Diagnostics' Export saves, with
//! passwords and tokens masked.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "diagnose",
    summary: "Check Quayside, its engine and the network, and save a bundle for a bug report",
    order: 50,
    args: &[Arg::value("bundle", None, "<path>", "Also save a diagnostics bundle (a zip) there: a file, or a folder to put one in").complete(Complete::Files)],
    run: Some(run),
    methods: &[Method { name: "diagnose", handler: diagnose }],
    examples: &[
        ("quayside diagnose", "Each check with its result; exit code 1 when one failed"),
        ("quayside diagnose --bundle .", "The checks, and a quayside-diagnostics zip in this folder"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let bundle = parsed.value("bundle").map(bundle_path).transpose()?;
    if bundle.is_some() && ctx.out.err_tty && !ctx.json {
        ctx.out.tell("Checking, then saving the bundle…");
    }
    let answer = ctx.call("diagnose", json!({ "bundle": bundle }))?;
    let checks = answer["checks"].as_array().cloned().unwrap_or_default();
    let failed = checks.iter().any(|c| c["status"] == "error");
    let code = if failed { exit::FAILED } else { exit::OK };
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(code);
    }
    let rows: Vec<Vec<Cell>> = checks
        .iter()
        .map(|c| {
            let tone = match c["status"].as_str() {
                Some("ok") => Tone::Ok,
                Some("warn") => Tone::Warn,
                Some("error") => Tone::Bad,
                _ => Tone::Info,
            };
            vec![Cell::lamp(tone, c["label"].as_str().unwrap_or_default()), Cell::from(c["summary"].as_str().unwrap_or_default())]
        })
        .collect();
    ctx.out.table(&["CHECK", "RESULT"], &rows, Some(1));
    if let Some(path) = answer["bundle"].as_str() {
        ctx.out.say(format!("\nSaved the diagnostics bundle to {path}. Passwords and tokens in it are masked; share it only with people you trust."));
    }
    Ok(code)
}

/// Where the bundle goes, as a full path: a folder gets a file named for the time.
fn bundle_path(given: &str) -> Result<String, Failure> {
    let path = PathBuf::from(given);
    let path =
        if path.is_absolute() { path } else { std::env::current_dir().map_err(|e| Failure::failed(format!("Couldn't read this folder: {e}")))?.join(path) };
    let path = if path.is_dir() {
        let stamp = time::OffsetDateTime::now_utc().format(time::macros::format_description!("[year][month][day]-[hour][minute][second]")).unwrap_or_default();
        path.join(format!("quayside-diagnostics-{stamp}.zip"))
    } else {
        path
    };
    check(&path)?;
    Ok(path.display().to_string())
}

/// A bundle goes to a new file in a folder that exists.
fn check(path: &Path) -> Result<(), Failure> {
    if !path.is_absolute() {
        return Err(Failure::usage("The bundle needs a full path."));
    }
    if path.exists() {
        return Err(Failure::usage(format!("{} already exists. Choose another name, or a folder.", path.display())));
    }
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(Failure::usage(format!("The folder for {} doesn't exist.", path.display())));
    }
    Ok(())
}

fn diagnose(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            bundle: Option<String>,
        }
        let bundle = req.params::<Params>()?.bundle;
        if let Some(path) = &bundle {
            check(Path::new(path))?;
        }
        let engine = req.state().active().map(|a| a.kind);
        let checks = crate::telemetry::diagnostics_health(req.state(), engine, Caller::current()).await?;
        if let Some(path) = &bundle {
            let from = json!({ "from": "quayside diagnose", "version": env!("CARGO_PKG_VERSION") });
            crate::telemetry::diagnostics_export(req.state(), path.clone(), engine, from, Caller::current()).await?;
        }
        Ok(json!({ "checks": checks, "bundle": bundle }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_goes_somewhere_new() {
        let dir = std::env::temp_dir().join(format!("quayside-cli-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let named = bundle_path(&dir.display().to_string()).unwrap();
        assert!(named.starts_with(&dir.display().to_string()) && named.ends_with(".zip") && named.contains("quayside-diagnostics-"), "{named}");
        let taken = dir.join("taken.zip");
        std::fs::write(&taken, b"x").unwrap();
        assert!(bundle_path(&taken.display().to_string()).unwrap_err().message.ends_with("already exists. Choose another name, or a folder."));
        assert!(bundle_path(&dir.join("nowhere").join("b.zip").display().to_string()).unwrap_err().message.starts_with("The folder for"));
        assert_eq!(check(Path::new("relative.zip")).unwrap_err().exit_code(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
