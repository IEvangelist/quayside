//! `quayside bake [<target>...]`: runs a Bake definition's targets as the Builds page's Bake does,
//! each target recorded in the build history, and prints each build step as it settles, then how
//! each target ended. `--list` prints the targets and groups instead. Ctrl+C stops the run.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Complete, Ctx, Failure, Method, Out, Parsed, Request, Tone, exit, steps},
    engine::{bake::BakeSource, error::EngineError},
    locks::LockExt,
    telemetry::Caller,
};

pub const COMMAND: Command = Command {
    name: "bake",
    summary: "Build a Bake file's targets, each one recorded in the build history",
    order: 47,
    args: &[
        Arg::value("file", Some('f'), "<path>", "A Bake file, or the folder with one; give it once for each file. The folder you're in unless you say")
            .complete(Complete::Files),
        Arg::value("builder", None, "<name>", "Build with this builder rather than the one docker buildx uses").complete(Complete::App("builders.names")),
        Arg::flag("no-cache", None, "Build every step again rather than using the cache"),
        Arg::flag("pull", None, "Pull each base image again first"),
        Arg::flag("list", None, "List the targets and groups instead of building"),
        Arg::many("targets", "Targets or groups to build; the default group unless you say"),
    ],
    run: Some(run),
    methods: &[Method { name: "bake.read", handler: read }, Method { name: "bake.run", handler: bake }],
    examples: &[
        ("quayside bake", "Build the default group of the Bake file in this folder"),
        ("quayside bake api web --no-cache", "Build api and web, and what they build on, without the cache"),
        ("quayside bake -f deploy/docker-bake.hcl --list", "The targets and groups that file defines"),
    ],
    ..Command::EMPTY
};

/// The folder and files to read, made whole from the folder the command was typed in.
pub fn source(parsed: &Parsed) -> Result<BakeSource, Failure> {
    let whole = |given: &str| std::path::absolute(given).map_err(|e| Failure::usage(format!("{given} isn't a path: {e}")));
    let given: Vec<PathBuf> = parsed.values("file").into_iter().map(whole).collect::<Result<_, _>>()?;
    let Some(first) = given.first() else {
        let here = std::env::current_dir().map_err(|e| Failure::failed(format!("Couldn't read this folder: {e}")))?;
        return Ok(BakeSource { folder: here.display().to_string(), files: Vec::new() });
    };
    if let Some(missing) = given.iter().find(|p| !p.exists()) {
        return Err(Failure::not_found(format!("There's no file or folder at {}.", missing.display())));
    }
    if first.is_dir() {
        if given.len() > 1 {
            return Err(Failure::usage("Give one folder, or the files in it."));
        }
        return Ok(BakeSource { folder: first.display().to_string(), files: Vec::new() });
    }
    let folder = first.parent().map(|p| p.display().to_string()).unwrap_or_default();
    Ok(BakeSource { folder, files: given.iter().map(|p| p.display().to_string()).collect() })
}

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let source = source(parsed)?;
    if parsed.flag("list") {
        return list(ctx, &source);
    }
    let targets = parsed.rest().to_vec();
    let options = json!({ "builder": parsed.value("builder"), "noCache": parsed.flag("no-cache"), "pull": parsed.flag("pull") });
    if ctx.out.err_tty && !ctx.json {
        let what = if targets.is_empty() { "the default group".to_string() } else { targets.join(", ") };
        ctx.out.tell(format!("Baking {what} from {}…", source.folder));
    }
    let json = ctx.json;
    let mut shown = Settled::default();
    let report = ctx.follow("bake.run", json!({ "source": source, "targets": targets, "options": options }), |out, note| {
        if !json {
            shown.show(out, &note["report"]);
        }
    })?;
    let failed = report["targets"].as_array().into_iter().flatten().any(|t| t["status"] == "failed") || !report["error"].is_null();
    if json {
        ctx.out.json(&report);
        return Ok(if failed { exit::FAILED } else { exit::OK });
    }
    shown.show(&mut ctx.out, &report);
    summary(ctx, &report);
    Ok(if failed { exit::FAILED } else { exit::OK })
}

fn list(ctx: &mut Ctx, source: &BakeSource) -> Result<i32, Failure> {
    let def = ctx.call("bake.read", json!({ "source": source }))?;
    if ctx.json {
        ctx.out.json(&def);
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = def["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let words = |key: &str| t[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
            vec![
                Cell::from(t["name"].as_str().unwrap_or_default()),
                Cell::from(t["context"].as_str().unwrap_or_default()),
                Cell::from(words("tags")),
                Cell::from(words("platforms")),
            ]
        })
        .collect();
    ctx.out.table(&["TARGET", "CONTEXT", "TAGS", "PLATFORMS"], &rows, Some(2));
    for group in def["groups"].as_array().into_iter().flatten() {
        let members: Vec<&str> = group["targets"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        ctx.out.say(format!("Group {}: {}", group["name"].as_str().unwrap_or_default(), members.join(", ")));
    }
    let default: Vec<&str> = def["defaultTargets"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !default.is_empty() {
        ctx.out.say(format!("quayside bake on its own builds {}.", default.join(", ")));
    }
    for note in def["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        ctx.out.tell(note);
    }
    Ok(exit::OK)
}

/// Prints each build step once it settles, under its target's name.
#[derive(Default)]
struct Settled {
    printed: HashSet<(String, String, u64)>,
}

impl Settled {
    fn show(&mut self, out: &mut Out, report: &Value) {
        let targets = report["targets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let width = targets.iter().filter_map(|t| t["name"].as_str()).map(|n| n.chars().count()).max().unwrap_or(0);
        for target in targets {
            let name = target["name"].as_str().unwrap_or_default();
            for step in target["progress"]["steps"].as_array().into_iter().flatten() {
                let status = step["status"].as_str().unwrap_or_default();
                let Some(tone) = steps::tone(status) else { continue };
                let key = (name.to_string(), step["stage"].as_str().unwrap_or_default().to_string(), step["index"].as_u64().unwrap_or(0));
                if !self.printed.insert(key) {
                    continue;
                }
                let took = match (step["startedMs"].as_u64(), step["finishedMs"].as_u64()) {
                    (Some(start), Some(end)) if end > start && status != "cached" => format!(" {}", steps::took(end - start)),
                    _ => String::new(),
                };
                let what = format!("[{}/{}] {}", step["index"], step["total"], step["instruction"].as_str().unwrap_or_default());
                let lamp = out.lamp(tone, &format!("{name:width$}"));
                out.say(format!("{lamp}  {what}  {status}{took}"));
                if status == "failed" {
                    for line in step["output"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        out.say(format!("    {line}"));
                    }
                }
            }
        }
    }
}

/// How each target ended, with its record in the build history, and why one failed.
fn summary(ctx: &mut Ctx, report: &Value) {
    let targets: Vec<&Value> = report["targets"].as_array().into_iter().flatten().collect();
    let failed = targets.iter().any(|t| t["progress"]["error"].as_str().is_some_and(|e| !e.is_empty()));
    let rows: Vec<Vec<Cell>> = targets
        .iter()
        .map(|t| {
            let status = t["status"].as_str().unwrap_or_default();
            let tone = match status {
                "succeeded" => Tone::Ok,
                "failed" => Tone::Bad,
                "running" => Tone::Busy,
                _ => Tone::Off,
            };
            let mut row =
                vec![Cell::from(t["name"].as_str().unwrap_or_default()), Cell::lamp(tone, status), Cell::from(t["build"].as_str().unwrap_or_default())];
            if failed {
                row.push(Cell::from(t["progress"]["error"].as_str().unwrap_or_default()));
            }
            row
        })
        .collect();
    if !rows.is_empty() {
        ctx.out.say("");
        let head: &[&str] = if failed { &["TARGET", "RESULT", "BUILD", "ERROR"] } else { &["TARGET", "RESULT", "BUILD"] };
        ctx.out.table(head, &rows, Some(head.len() - 1));
    }
    if let Some(error) = report["error"].as_str() {
        ctx.out.tell(error);
    }
    if ctx.out.tty {
        ctx.out.tell("Each build's steps and log are on the Builds page: quayside open builds");
    }
}

fn read(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            source: BakeSource,
        }
        let Params { source } = req.params()?;
        let (engine, _) = req.engine().await?;
        let def = crate::buildkit::commands::bake_read(req.state(), engine, source, Caller::current()).await?;
        Ok(serde_json::to_value(def).unwrap_or_default())
    })
}

fn bake(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let request: crate::buildkit::run::BakeRequest = req.params()?;
        let (engine, _) = req.engine().await?;
        let job = req.job("bake");
        // A target that fails ends the run with an error, after the run's last report. That report
        // is the answer, so the terminal gets each target's result and a script the JSON.
        let last = Arc::new(Mutex::new(None::<Value>));
        let kept = last.clone();
        let channel = req.channel_seeing("report", move |report| {
            if report["finished"] == true {
                *kept.lock_safe() = Some(report.clone());
            }
        });
        match crate::buildkit::commands::bake_run(req.state(), engine, request, job.id.clone(), channel, Caller::current()).await {
            Ok(report) => Ok(serde_json::to_value(report).unwrap_or_default()),
            Err(EngineError::Cancelled) => Err(EngineError::Cancelled.into()),
            Err(e) => last.lock_safe().take().ok_or_else(|| e.into()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Parsed {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&COMMAND, "bake", &words).unwrap()
    }

    #[test]
    fn the_folder_and_files_come_from_where_its_typed() {
        let dir = std::env::temp_dir().join(format!("quayside-cli-bake-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("deploy")).unwrap();
        std::fs::write(dir.join("deploy").join("docker-bake.hcl"), "target \"web\" {}\n").unwrap();
        let file = dir.join("deploy").join("docker-bake.hcl");
        let one = source(&parsed(&format!("-f {} web api", file.display()))).unwrap();
        assert_eq!((one.folder.as_str(), one.files.len()), (dir.join("deploy").display().to_string().as_str(), 1));
        assert_eq!(parsed(&format!("-f {} web api", file.display())).rest(), ["web", "api"]);
        let folder = source(&parsed(&format!("-f {}", dir.display()))).unwrap();
        assert!(folder.files.is_empty() && folder.folder == dir.display().to_string(), "a folder means Bake's own files in it");
        assert!(std::path::Path::new(&source(&parsed("")).unwrap().folder).is_absolute(), "the folder you're in, whole");
        assert_eq!(source(&parsed(&format!("-f {}", dir.join("gone.hcl").display()))).unwrap_err().exit_code(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_step_prints_once_under_its_target() {
        let (mut out, stdout, _) = Out::memory();
        let report = |web: &str| {
            json!({ "targets": [
                { "name": "web", "status": "running", "progress": { "steps": [
                    { "index": 1, "total": 2, "instruction": "FROM nginx:1.29", "status": "cached" },
                    { "index": 2, "total": 2, "instruction": "COPY site /usr/share/nginx/html", "status": web, "startedMs": 1000, "finishedMs": 2400, "output": ["copying"] },
                ] } },
                { "name": "api", "status": "running", "progress": { "steps": [] } },
            ] })
        };
        let mut settled = Settled::default();
        settled.show(&mut out, &report("running"));
        settled.show(&mut out, &report("done"));
        settled.show(&mut out, &report("done"));
        assert_eq!(stdout.text(), "web  [1/2] FROM nginx:1.29  cached\nweb  [2/2] COPY site /usr/share/nginx/html  done 1.4 s\n");
    }
}
