//! `quayside logs <container>`: a container's logs, and with `-f` every new line until Ctrl+C.
//! Lines come through the same reader as the Logs tab, so `--json` gives each one's level, format
//! and fields as well as its text. `--query` keeps the entries a Logs tab query matches, each with
//! the lines that continue it, such as a stack trace's.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Command, Complete, Ctx, Failure, Method, Parsed, Request, exit},
    engine::{
        error::EngineError,
        logs::{LogLine, LogStream},
        model::Container,
    },
    logalerts::Reader,
    logquery::eval::{self, Compiled, EntryRef},
    streams::{Signal, stream_lines},
};

pub const COMMAND: Command = Command {
    name: "logs",
    summary: "Print a container's logs, and follow new lines with -f",
    order: 41,
    args: &[
        Arg::positional("container", "The container's name or ID").complete(Complete::App("containers.names")),
        Arg::flag("follow", Some('f'), "Keep printing new lines until you press Ctrl+C"),
        Arg::value("tail", Some('n'), "<n>", "Start this many lines from the end (1000 unless you say, at most 10000)"),
        Arg::flag("timestamps", Some('t'), "Start each line with when it was written"),
        Arg::value("query", Some('q'), "<query>", "Only the entries this query matches, as the Logs tab's query field reads it"),
    ],
    run: Some(run),
    methods: &[Method { name: "logs", handler: logs }, Method { name: "logs.query", handler: logs }],
    examples: &[
        ("quayside logs web", "web's last 1000 lines"),
        ("quayside logs web -f -n 50", "The last 50 lines, then each new one as it's written"),
        ("quayside logs web --json", "Each line as JSON, with the level and fields Quayside reads from it"),
        ("quayside logs api -f -q \"level:error and @-15m\"", "Errors from the last 15 minutes, then each new one"),
    ],
    ..Command::EMPTY
};

/// Lines sent to the terminal at once, as the Logs tab batches them.
const BATCH: usize = 500;

/// A query that doesn't read, with where it goes wrong marked under it.
fn unreadable(query: &str, error: &crate::logquery::lang::QueryError) -> Failure {
    let shown: String = query.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let marks = "^".repeat(error.len.clamp(1, 80) as usize);
    Failure::usage(format!("The query doesn't read: {}", error.message)).with_detail(format!("{shown}\n{}{marks}", " ".repeat(error.at as usize)))
}

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let tail = parsed.number("tail", 1000, 10_000)?;
    let (json, timestamps) = (ctx.json, parsed.flag("timestamps"));
    let query = parsed.value("query").map(str::trim).filter(|q| !q.is_empty());
    // Read here first, so a query that doesn't read says where without asking Quayside.
    if let Some(query) = query
        && let Some(error) = crate::logquery::check(query).error
    {
        return Err(unreadable(query, &error));
    }
    let mut params = json!({ "container": parsed.required("container"), "follow": parsed.flag("follow"), "tail": tail });
    // Its own method, so a Quayside from before queries says it can't, rather than ignoring one.
    let method = match query {
        Some(query) => {
            params["query"] = json!(query);
            "logs.query"
        }
        None => "logs",
    };
    ctx.follow(method, params, |out, note| {
        for line in note["lines"].as_array().into_iter().flatten() {
            if json {
                out.json_line(line);
                continue;
            }
            let text = line["text"].as_str().unwrap_or_default();
            let text = match line["timestamp"].as_str().filter(|_| timestamps) {
                Some(at) => format!("{at} {text}"),
                None => text.to_string(),
            };
            if line["stream"] == "stderr" {
                out.raw(&format!("{text}\n"), true);
            } else {
                out.say(text);
            }
        }
    })?;
    Ok(exit::OK)
}

/// The container someone means: its name, its ID, or the start of its ID, as the docker CLI reads them.
pub fn find<'a>(containers: &'a [Container], query: &str) -> Result<&'a Container, Failure> {
    let named: Vec<(&str, &str)> = containers.iter().map(|c| (c.name.as_str(), c.id.as_str())).collect();
    pick(&named, query).map(|i| &containers[i])
}

/// Which of `(name, id)` someone means by `query`.
fn pick(containers: &[(&str, &str)], query: &str) -> Result<usize, Failure> {
    let query = query.trim().trim_start_matches('/');
    if let Some(i) = containers.iter().position(|(name, id)| *name == query || *id == query) {
        return Ok(i);
    }
    let by_id: Vec<usize> = if query.len() >= 3 && query.chars().all(|c| c.is_ascii_hexdigit()) {
        containers.iter().enumerate().filter(|(_, (_, id))| id.starts_with(query)).map(|(i, _)| i).collect()
    } else {
        Vec::new()
    };
    match by_id.as_slice() {
        [one] => return Ok(*one),
        [] => {}
        many => return Err(Failure::usage(format!("{} containers have IDs starting {query}. Give more of the ID.", many.len()))),
    }
    let shown: String = query.chars().filter(|c| !c.is_control()).take(80).collect();
    let failure = Failure::not_found(format!("There's no container named {shown}."));
    let near: Vec<&str> = containers.iter().map(|(name, _)| *name).filter(|name| !query.is_empty() && name.contains(query)).take(3).collect();
    Err(match near.as_slice() {
        [] => failure.with_hint("Run quayside ps --all to see every container."),
        names => failure.with_hint(format!("Did you mean {}?", crate::cli::args::list_or(names))),
    })
}

fn logs(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Params {
            container: String,
            follow: bool,
            tail: u32,
            #[serde(default)]
            query: Option<String>,
        }
        let params: Params = req.params()?;
        let query = match params.query.as_deref() {
            Some(text) => eval::compile(text, crate::logquery::now_ms()).map_err(|e| unreadable(text, &e))?,
            None => None,
        };
        let (_, backend) = req.engine().await?;
        let containers = backend.containers().await?;
        let container = find(&containers, &params.container)?.clone();
        let mut args = backend.args_logs(&container.id, params.tail)?;
        if !params.follow {
            args.retain(|a| a != "--follow");
        }
        if let Some(query) = query {
            return matching(&req, &backend.exe, &args, &container, &query).await;
        }
        let (notes, cancel) = (req.notes.clone(), req.cancel.clone());
        let mut batch: Vec<LogLine> = Vec::new();
        let mut sent = 0usize;
        let mut flush = |batch: &mut Vec<LogLine>| {
            if batch.is_empty() {
                return;
            }
            sent += batch.len();
            if !notes.send(json!({ "lines": std::mem::take(batch) })) {
                cancel.cancel();
            }
        };
        // Each pipe keeps its own reading state, so a stack trace only joins an entry from its own stream.
        let mut streams = [LogStream::default(), LogStream::default()];
        let result = stream_lines(&backend.exe, &args, req.cancel.clone(), |signal| match signal {
            Signal::Line { stderr, text } => {
                streams[usize::from(stderr)].push(if stderr { "stderr" } else { "stdout" }, &text, &mut batch);
                if batch.len() >= BATCH {
                    flush(&mut batch);
                }
            }
            Signal::Tick => {
                streams.iter_mut().for_each(|s| s.tick(&mut batch));
                flush(&mut batch);
            }
            Signal::Started => {}
        })
        .await;
        streams.iter_mut().for_each(|s| s.finish(&mut batch));
        flush(&mut batch);
        match result {
            Ok(()) | Err(EngineError::Cancelled) => Ok(json!({ "container": container.name, "lines": sent })),
            Err(e) => Err(e.into()),
        }
    })
}

/// The lines of each entry `query` matches, folded into entries as the Logs tab folds them, so a
/// query that matches a stack trace's text keeps the whole trace.
async fn matching(req: &Request, exe: &std::path::Path, args: &[String], container: &Container, query: &Compiled) -> Result<Value, Failure> {
    let (notes, cancel) = (req.notes.clone(), req.cancel.clone());
    let source = container.compose_service.clone().unwrap_or_else(|| container.name.clone());
    let (mut batch, mut sent, mut entries) = (Vec::<Value>::new(), 0usize, 0usize);
    let mut keep = |done: Vec<(LogLine, Vec<String>)>, batch: &mut Vec<Value>| {
        for (line, more) in done {
            let entry = EntryRef { line: &line, more: &more, time: line.timestamp.as_deref().and_then(eval::time_ms), source: &source };
            if !query.matches(&entry) {
                continue;
            }
            entries += 1;
            batch.push(serde_json::to_value(&line).unwrap_or_default());
            batch.extend(more.iter().map(|text| json!({ "stream": line.stream, "timestamp": null, "text": text, "cont": true })));
        }
    };
    let mut flush = |batch: &mut Vec<Value>| {
        if batch.is_empty() {
            return;
        }
        sent += batch.len();
        if !notes.send(json!({ "lines": std::mem::take(batch) })) {
            cancel.cancel();
        }
    };
    let mut reader = Reader::default();
    let result = stream_lines(exe, args, req.cancel.clone(), |signal| match signal {
        Signal::Line { stderr, text } => reader.push(stderr, &text),
        Signal::Tick => {
            keep(reader.tick(), &mut batch);
            flush(&mut batch);
        }
        Signal::Started => {}
    })
    .await;
    keep(reader.finish(), &mut batch);
    flush(&mut batch);
    match result {
        Ok(()) | Err(EngineError::Cancelled) => Ok(json!({ "container": container.name, "lines": sent, "entries": entries, "query": query.text })),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_is_found_by_name_id_or_the_start_of_its_id() {
        let list = [("shop-web-1", "4f2a9c01d3e5"), ("shop-db-1", "4f2b1177aa00"), ("cache", "9e8d7c6b5a49")];
        assert_eq!(pick(&list, "cache").unwrap(), 2);
        assert_eq!(pick(&list, "/cache").unwrap(), 2, "the docker CLI's leading slash");
        assert_eq!(pick(&list, "9e8").unwrap(), 2);
        assert_eq!(pick(&list, "4f2a9c01d3e5").unwrap(), 0);
        let ambiguous = pick(&list, "4f2").unwrap_err();
        assert_eq!(ambiguous.message, "2 containers have IDs starting 4f2. Give more of the ID.");
        let missing = pick(&list, "web").unwrap_err();
        assert_eq!((missing.exit_code(), missing.message.as_str()), (5, "There's no container named web."));
        assert_eq!(missing.hint.as_deref(), Some("Did you mean shop-web-1?"));
        assert_eq!(pick(&list, "zzz").unwrap_err().hint.as_deref(), Some("Run quayside ps --all to see every container."));
    }
}
