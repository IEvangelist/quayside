//! Podman secrets: list, create and remove, and `--secret` for a container that uses one.
//!
//! A secret's value is typed once in the window and comes here in that one call. It goes to
//! `podman secret create` on stdin, never in an argument, and nothing Quayside keeps or shows
//! afterwards holds it: the call log and the OpenTelemetry export record the command without it,
//! and anything Podman prints is scrubbed of it before it's recorded or returned as an error. No
//! MCP tool takes a value, because an agent's arguments go to the call log.

use std::{collections::BTreeMap, process::Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{object_name, require, secrets_support};
use crate::{
    engine::{
        ACTION_TIMEOUT, Backend, QUERY_TIMEOUT, cli,
        cli::operand,
        error::{EngineError, EngineResult},
        field, field_value, json_records,
        model::*,
        parse::parse_time,
        strings,
    },
    telemetry,
};

/// Podman's limit on a secret's size.
pub const MAX_VALUE: usize = 512_000;
/// What a secret's value becomes wherever Podman printed it.
const SCRUBBED: &str = "••••";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Secret {
    pub id: String,
    pub name: String,
    /// Where Podman keeps it: `file` unless set up otherwise.
    pub driver: String,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub labels: BTreeMap<String, String>,
}

/// A secret a container gets: a file in `/run/secrets` (or `target`), or an environment variable.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SecretMount {
    pub name: String,
    /// An environment variable rather than a file.
    #[serde(default)]
    pub env: bool,
    /// The file's path or name, or the variable's name. Empty uses the secret's name.
    #[serde(default)]
    pub target: Option<String>,
}

/// `podman secret ls --format '{{json .}}'`, a line per secret: `ID`, `Name`, `Driver` and times as
/// Podman words them (`3 hours ago`). A JSON array with the name in `Spec` reads too.
pub fn parse_secrets(out: &str) -> Vec<Secret> {
    parse_secrets_at(out, time::OffsetDateTime::now_utc().unix_timestamp())
}

pub(crate) fn parse_secrets_at(out: &str, now: i64) -> Vec<Secret> {
    let when = |r: &serde_json::Map<String, Value>, key: &str| field(r, key).and_then(|t| parse_time(&t).or_else(|| ago(&t, now)));
    let mut list: Vec<Secret> = json_records(out)
        .into_iter()
        .filter_map(|r| {
            let spec = field_value(&r, "Spec").and_then(Value::as_object);
            let name = spec.and_then(|s| field(s, "Name")).or_else(|| field(&r, "Name"))?;
            let driver = spec
                .and_then(|s| field_value(s, "Driver"))
                .and_then(Value::as_object)
                .and_then(|d| field(d, "Name"))
                .or_else(|| field(&r, "Driver"))
                .unwrap_or_else(|| "file".into());
            let labels = spec
                .and_then(|s| field_value(s, "Labels"))
                .and_then(Value::as_object)
                .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default();
            Some(Secret { id: field(&r, "ID").unwrap_or_default(), name, driver, created_at: when(&r, "CreatedAt"), updated_at: when(&r, "UpdatedAt"), labels })
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

/// A time Podman wrote as a duration since: `Less than a second ago`, `About an hour ago`,
/// `3 days ago`, as `units.HumanDuration` words them. Months and years are 30 and 365 days.
fn ago(text: &str, now: i64) -> Option<i64> {
    let words = text.trim().strip_suffix(" ago")?.trim().to_ascii_lowercase();
    let seconds = match words.as_str() {
        "less than a second" => 0,
        "about a minute" => 60,
        "about an hour" => 3600,
        _ => {
            let (count, unit) = words.split_once(' ')?;
            let unit = match unit.trim_end_matches('s') {
                "second" => 1,
                "minute" => 60,
                "hour" => 3600,
                "day" => 86_400,
                "week" => 604_800,
                "month" => 2_592_000,
                "year" => 31_536_000,
                _ => return None,
            };
            count.parse::<i64>().ok()?.checked_mul(unit)?
        }
    };
    Some(now - seconds)
}

/// `secret create <name> -`: the value comes on stdin.
pub fn args_create(name: &str) -> EngineResult<Vec<String>> {
    Ok(vec!["secret".into(), "create".into(), object_name(name, "secret")?, "-".into()])
}

/// Checks a value before it goes anywhere: not empty, within Podman's limit.
pub fn check_value(value: &str) -> EngineResult<()> {
    if value.is_empty() {
        return Err(EngineError::InvalidInput("Enter the secret's value.".into()));
    }
    if value.len() > MAX_VALUE {
        return Err(EngineError::InvalidInput("Keep the value to 500 KB or less, the most Podman keeps in a secret.".into()));
    }
    Ok(())
}

/// `text` with `value` taken out: the whole value however short, and each long line of it, so a key
/// printed one line at a time doesn't get through either.
pub fn scrub(text: &str, value: &str) -> String {
    let mut pieces: Vec<&str> = vec![value, value.trim()];
    pieces.extend(value.lines().map(str::trim).filter(|l| l.len() >= 8));
    pieces.retain(|p| !p.is_empty());
    pieces.sort_by_key(|p| std::cmp::Reverse(p.len()));
    pieces.dedup();
    let mut out = text.to_string();
    for piece in pieces {
        if out.contains(piece) {
            out = out.replace(piece, SCRUBBED);
        }
    }
    out
}

fn scrub_error(error: EngineError, value: &str) -> EngineError {
    match error {
        EngineError::Command { message, detail } => EngineError::Command { message: scrub(&message, value), detail: detail.map(|d| scrub(&d, value)) },
        EngineError::InvalidInput(m) => EngineError::InvalidInput(scrub(&m, value)),
        EngineError::Unsupported(m) => EngineError::Unsupported(scrub(&m, value)),
        EngineError::Io(m) => EngineError::Io(scrub(&m, value)),
        other => other,
    }
}

/// `--secret` for each secret a container gets.
pub(crate) fn args_secrets(kind: EngineKind, secrets: &[SecretMount], args: &mut Vec<String>) -> EngineResult<()> {
    if secrets.is_empty() {
        return Ok(());
    }
    require(secrets_support(kind))?;
    for s in secrets {
        let name = object_name(&s.name, "secret")?;
        let target = s.target.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let mut value = name.clone();
        if s.env {
            let variable = target.unwrap_or(&name);
            let valid =
                variable.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && variable.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return Err(EngineError::InvalidInput(format!(
                    "“{variable}” isn't a variable name for the secret {name}. Use letters, numbers and _, not starting with a number."
                )));
            }
            value.push_str(&format!(",type=env,target={variable}"));
        } else if let Some(target) = target {
            if target.contains(',') || target.contains('=') || target.chars().any(char::is_control) {
                return Err(EngineError::InvalidInput(format!("“{target}” isn't a file path for the secret {name}.")));
            }
            value.push_str(&format!(",type=mount,target={target}"));
        }
        args.extend(["--secret".into(), value]);
    }
    Ok(())
}

impl Backend {
    pub async fn secrets(&self) -> EngineResult<Vec<Secret>> {
        require(secrets_support(self.kind))?;
        // `secret ls` takes a Go template only; `--format json` prints the word.
        let out = self.run(strings(&["secret", "ls", "--format", "{{json .}}"]), QUERY_TIMEOUT).await?;
        Ok(parse_secrets(&out))
    }

    /// Makes a secret from `value`, given on stdin. Returns its ID.
    pub async fn secret_create(&self, name: &str, value: &str) -> EngineResult<String> {
        require(secrets_support(self.kind))?;
        check_value(value)?;
        let args = args_create(name)?;
        let out = self.run_secret(args, value).await?;
        Ok(out.lines().last().unwrap_or_default().trim().to_string())
    }

    pub async fn secret_remove(&self, name: &str) -> EngineResult<()> {
        require(secrets_support(self.kind))?;
        self.run(vec!["secret".into(), "rm".into(), operand(name, "secret")?], ACTION_TIMEOUT).await.map(drop)
    }

    /// `run_input`, with the value scrubbed from everything Podman printed before it's recorded in
    /// the call log or returned.
    pub(crate) async fn run_secret(&self, args: Vec<String>, value: &str) -> EngineResult<String> {
        let argv = self.argv(args);
        let started = telemetry::start();
        let result = async {
            let mut command = cli::command(&self.exe, &argv);
            command.stdin(Stdio::piped());
            cli::finish(command.spawn()?, ACTION_TIMEOUT, Some(value.as_bytes())).await
        }
        .await;
        let kind = telemetry::CallKind::Command;
        match result {
            Ok(output) => {
                let stdout = scrub(&String::from_utf8_lossy(&output.stdout), value);
                let stderr = scrub(&String::from_utf8_lossy(&output.stderr), value);
                if output.status.success() {
                    telemetry::process(kind, &self.exe, &argv, started, Ok(output.status.code()));
                    Ok(stdout)
                } else {
                    telemetry::process_failed(kind, &self.exe, &argv, started, output.status.code(), &stderr, &stdout);
                    Err(cli::command_error(&stderr, &stdout))
                }
            }
            Err(e) => {
                let e = scrub_error(e, value);
                telemetry::process(kind, &self.exe, &argv, started, Err(&e));
                Err(e)
            }
        }
    }
}
