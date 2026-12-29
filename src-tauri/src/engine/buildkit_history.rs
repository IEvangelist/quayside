//! BuildKit's own record of the builds a builder ran (`docker buildx history`): builds from
//! Quayside, a terminal or an editor alike, with their steps, base images and attestations. Records
//! export to Docker Desktop's `.dockerbuild` bundles, which Docker Desktop imports.

use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;

use super::{
    Backend,
    builders::{Builder, Setting, is_context_builder},
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
};

/// Whether the engine's builds leave a BuildKit history Quayside can read.
pub fn history_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Docker => Support::Available,
        EngineKind::Wslc => Support::Unsupported { reason: "The Buildx in WSL Containers' session has no history command.".into() },
        EngineKind::Podman => Support::Unsupported { reason: "Podman builds with Buildah, which keeps no BuildKit history.".into() },
        EngineKind::Apple => Support::Unsupported { reason: "Apple's builder keeps no BuildKit history Quayside can read.".into() },
        EngineKind::WindowsContainers => Support::Unsupported { reason: super::windows::CLASSIC_BUILDER.into() },
    }
}

fn unsupported(kind: EngineKind) -> EngineResult<()> {
    match history_support(kind) {
        Support::Unsupported { reason } => Err(EngineError::Unsupported(reason)),
        Support::Available => Ok(()),
    }
}

/// The first BuildKit that lists its history safely. Before 0.29, a listing that meets a record
/// BuildKit is about to remove dereferences a nil pointer, and BuildKit stops; in the engine's own
/// builder that stops the engine (moby/moby#52257). Buildx lists that way for `ls`, `inspect` and
/// `export` alike.
const SAFE_BUILDKIT: (u32, u32) = (0, 29);

/// `v0.35.2`, `0.29.0-rc1` or `v0.20.2-desktop.1` as its major and minor version.
fn buildkit_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().trim_start_matches('v').split(['.', '-']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Why reading `builder`'s BuildKit history could stop it, or `None` when it can't. A builder
/// whose BuildKit version isn't known yet, such as one that hasn't started, is read as usual.
pub fn unsafe_history(builder: &Builder) -> Option<String> {
    let version = builder.buildkit.as_deref()?;
    if buildkit_version(version)? >= SAFE_BUILDKIT {
        return None;
    }
    Some(if is_context_builder(builder.driver.as_deref()) {
        format!(
            "The engine's own builder runs BuildKit {version}, which can stop the engine, and the containers running in it, when its history is read (moby/moby#52257). Docker Engine 29.4 and later fix it, in Docker Desktop too. Until you update, choose a builder of your own here, or create one under Builders."
        )
    } else {
        format!(
            "{} runs BuildKit {version}, which can stop when its history is read (moby/moby#52257). Make it again with BuildKit 0.29 or later.",
            builder.name
        )
    })
}

/// What this Buildx's `history` command can do; older ones have fewer subcommands.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAbility {
    pub list: bool,
    pub inspect: bool,
    pub export: bool,
    pub remove: bool,
    /// Import loads a bundle into Docker Desktop, so it needs Docker Desktop too.
    pub import: bool,
    /// Why there's no history here at all, or no import.
    pub reason: Option<String>,
    pub import_reason: Option<String>,
}

/// Reads `docker buildx history --help`. A Buildx without `history` prints its own help instead.
pub fn parse_history_help(out: &str, desktop: bool) -> HistoryAbility {
    if !out.contains("build records") {
        return HistoryAbility { reason: Some("This Buildx has no history command. Buildx 0.23 or later has it.".into()), ..Default::default() };
    }
    let has = |cmd: &str| out.lines().any(|l| l.split_whitespace().next() == Some(cmd));
    let import = has("import");
    HistoryAbility {
        list: has("ls"),
        inspect: has("inspect"),
        export: has("export"),
        remove: has("rm"),
        import: import && desktop,
        reason: None,
        import_reason: match (import, desktop) {
            (false, _) => Some("This Buildx can't import builds. Buildx 0.24 or later can.".into()),
            (true, false) => Some("Import loads a build into Docker Desktop's Builds view, and Docker Desktop isn't the engine here.".into()),
            (true, true) => None,
        },
    }
}

/// One build BuildKit recorded.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRecord {
    /// `builder/node/id`, as Buildx names it.
    pub reference: String,
    pub id: String,
    /// Usually the build context's folder name.
    pub name: Option<String>,
    /// `completed`, `running`, `error` or `canceled`.
    pub status: String,
    pub created_ms: Option<u64>,
    pub completed_ms: Option<u64>,
    pub total_steps: u32,
    pub completed_steps: u32,
    pub cached_steps: u32,
}

/// An RFC 3339 time as Unix milliseconds.
fn millis(text: Option<&str>) -> Option<u64> {
    let t = time::OffsetDateTime::parse(text?, &time::format_description::well_known::Rfc3339).ok()?;
    u64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok().filter(|ms| *ms > 0)
}

fn count(v: Option<&Value>) -> u32 {
    v.and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

/// Reads `docker buildx history ls --format json`, newest first, keeping at most `limit`.
pub fn parse_list(out: &str, limit: usize) -> Vec<HistoryRecord> {
    let mut records: Vec<HistoryRecord> = super::json_records(out)
        .iter()
        .filter_map(|r| {
            let reference = r.get("ref").and_then(Value::as_str)?.to_string();
            let id = reference.rsplit('/').next().unwrap_or(&reference).to_string();
            Some(HistoryRecord {
                id,
                name: r.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string),
                status: r.get("status").and_then(Value::as_str).unwrap_or("completed").to_lowercase(),
                created_ms: millis(r.get("created_at").and_then(Value::as_str)),
                completed_ms: millis(r.get("completed_at").and_then(Value::as_str)),
                total_steps: count(r.get("total_steps")),
                completed_steps: count(r.get("completed_steps")),
                cached_steps: count(r.get("cached_steps")),
                reference,
            })
        })
        .collect();
    records.sort_by_key(|r| std::cmp::Reverse(r.created_ms));
    records.truncate(limit);
    records
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Material {
    pub uri: String,
    pub digests: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Attachment {
    pub digest: String,
    pub platform: Option<String>,
    /// A media type, or a predicate type such as `https://slsa.dev/provenance/v1`.
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryError {
    pub message: String,
    /// The step that failed, as BuildKit names it.
    pub step: Option<String>,
    /// What the step printed last.
    pub logs: Vec<String>,
    /// The Dockerfile lines around the failure, with the failing one marked `>>>`.
    pub source: Option<String>,
}

/// One record in detail, from `docker buildx history inspect --format json`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDetail {
    pub id: String,
    pub name: Option<String>,
    pub context: Option<String>,
    pub dockerfile: Option<String>,
    /// The Dockerfile stage it built.
    pub target: Option<String>,
    pub platforms: Vec<String>,
    pub named_contexts: Vec<Setting>,
    pub build_args: Vec<Setting>,
    pub labels: Vec<Setting>,
    pub status: String,
    pub started_ms: Option<u64>,
    pub completed_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub total_steps: u32,
    pub completed_steps: u32,
    pub cached_steps: u32,
    pub image_resolve_mode: Option<String>,
    pub vcs_repository: Option<String>,
    pub vcs_revision: Option<String>,
    /// The images and files the build started from.
    pub materials: Vec<Material>,
    /// What it made besides layers: the image index, provenance, SBOMs.
    pub attachments: Vec<Attachment>,
    pub error: Option<HistoryError>,
}

fn str_of(o: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    o.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn pairs(v: Option<&Value>) -> Vec<Setting> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|p| Some(Setting { key: str_of(p, "Name")?, value: str_of(p, "Value").unwrap_or_default() }))
        .collect()
}

/// Reads `docker buildx history inspect --format json`.
pub fn parse_inspect(out: &str) -> EngineResult<HistoryDetail> {
    let doc: Value = serde_json::from_str(out.trim()).map_err(|e| EngineError::Io(format!("Quayside couldn't read the build record: {e}")))?;
    let o = doc.as_object().ok_or_else(|| EngineError::Io("Quayside couldn't read the build record.".into()))?;
    let error = o.get("Error").and_then(Value::as_object).map(|e| HistoryError {
        message: str_of(e, "Message").unwrap_or_else(|| "The build failed.".into()),
        step: str_of(e, "Name"),
        logs: e.get("Logs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        // Base64 of the Dockerfile excerpt; the stack trace beside it is for Buildx's developers.
        source: str_of(e, "Sources")
            .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
            .map(|b| String::from_utf8_lossy(&b).trim_end().replace("\r\n", "\n"))
            .filter(|s| !s.is_empty()),
    });
    Ok(HistoryDetail {
        id: str_of(o, "Ref").unwrap_or_default(),
        name: str_of(o, "Name"),
        context: str_of(o, "Context"),
        dockerfile: str_of(o, "Dockerfile"),
        target: str_of(o, "Target"),
        platforms: o.get("Platform").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
        named_contexts: pairs(o.get("NamedContexts")),
        build_args: pairs(o.get("BuildArgs")),
        labels: pairs(o.get("Labels")),
        status: str_of(o, "Status").unwrap_or_else(|| "completed".into()).to_lowercase(),
        started_ms: millis(o.get("StartedAt").and_then(Value::as_str)),
        completed_ms: millis(o.get("CompletedAt").and_then(Value::as_str)),
        // Nanoseconds, as Go's time.Duration marshals.
        duration_ms: o.get("Duration").and_then(Value::as_u64).map(|ns| ns / 1_000_000),
        total_steps: count(o.get("NumTotalSteps")),
        completed_steps: count(o.get("NumCompletedSteps")),
        cached_steps: count(o.get("NumCachedSteps")),
        image_resolve_mode: o.get("Config").and_then(Value::as_object).and_then(|c| str_of(c, "ImageResolveMode")),
        vcs_repository: str_of(o, "VCSRepository"),
        vcs_revision: str_of(o, "VCSRevision"),
        materials: o
            .get("Materials")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter_map(|m| {
                Some(Material {
                    uri: str_of(m, "URI")?,
                    digests: m.get("Digests").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                })
            })
            .collect(),
        attachments: o
            .get("Attachments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter_map(|a| Some(Attachment { digest: str_of(a, "Digest")?, platform: str_of(a, "Platform"), kind: str_of(a, "Type").unwrap_or_default() }))
            .collect(),
        error,
    })
}

/// A record's id: the last part of its reference, in BuildKit's lowercase base-36.
pub fn checked_id(id: &str) -> EngineResult<String> {
    let id = id.trim().rsplit('/').next().unwrap_or_default();
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
        return Err(EngineError::InvalidInput("That isn't a BuildKit build record.".into()));
    }
    Ok(id.to_string())
}

impl Backend {
    fn history_args(&self, verb: &[&str], builder: Option<&str>) -> EngineResult<Vec<String>> {
        unsupported(self.kind)?;
        let mut args: Vec<String> = ["buildx", "history"].iter().chain(verb).map(|s| s.to_string()).collect();
        if let Some(builder) = builder.map(str::trim).filter(|b| !b.is_empty()) {
            args.extend(["--builder".into(), super::builders::checked_name(builder)?]);
        }
        Ok(args)
    }

    pub fn args_history_help(&self) -> EngineResult<Vec<String>> {
        unsupported(self.kind)?;
        Ok(["buildx", "history", "--help"].map(String::from).to_vec())
    }

    pub fn args_history_list(&self, builder: Option<&str>) -> EngineResult<Vec<String>> {
        Ok([self.history_args(&["ls"], builder)?, vec!["--format".into(), "json".into()]].concat())
    }

    pub fn args_history_inspect(&self, builder: Option<&str>, id: &str) -> EngineResult<Vec<String>> {
        Ok([self.history_args(&["inspect"], builder)?, vec!["--format".into(), "json".into(), checked_id(id)?]].concat())
    }

    pub fn args_history_remove(&self, builder: Option<&str>, id: &str) -> EngineResult<Vec<String>> {
        Ok([self.history_args(&["rm"], builder)?, vec![checked_id(id)?]].concat())
    }

    /// Writes the records with `ids` (or all of them) to one `.dockerbuild` file at `path`.
    pub fn args_history_export(&self, builder: Option<&str>, ids: &[String], path: &str) -> EngineResult<Vec<String>> {
        let out = export_path(path)?;
        let mut args = self.history_args(&["export"], builder)?;
        args.extend(["--output".into(), self.engine_path(out)?]);
        if ids.is_empty() {
            args.push("--all".into());
        } else {
            for id in ids {
                args.push(checked_id(id)?);
            }
        }
        Ok(args)
    }

    /// Loads a `.dockerbuild` file into Docker Desktop.
    pub fn args_history_import(&self, path: &str) -> EngineResult<Vec<String>> {
        let file = super::cli::operand(path, "file")?;
        if !std::path::Path::new(&file).is_file() || !file.to_ascii_lowercase().ends_with(".dockerbuild") {
            return Err(EngineError::InvalidInput("Choose a .dockerbuild file to import.".into()));
        }
        Ok([self.history_args(&["import"], None)?, vec!["--file".into(), self.engine_path(file)?]].concat())
    }
}

/// Where an export goes: a `.dockerbuild` file in a folder that exists.
fn export_path(path: &str) -> EngineResult<String> {
    let path = super::cli::operand(path, "file")?;
    let p = std::path::Path::new(&path);
    if !p.is_absolute() || !path.to_ascii_lowercase().ends_with(".dockerbuild") {
        return Err(EngineError::InvalidInput("Save the export as a .dockerbuild file.".into()));
    }
    if !p.parent().is_some_and(std::path::Path::is_dir) {
        return Err(EngineError::InvalidInput("The folder for the export doesn't exist.".into()));
    }
    Ok(path)
}

/// What `history import` printed: Docker Desktop's link to the record.
pub fn imported_link(out: &str) -> Option<String> {
    out.lines().map(str::trim).find(|l| l.starts_with("docker-desktop://")).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_read_only_from_a_buildkit_that_lists_it_safely() {
        let builder = |name: &str, driver: &str, buildkit: Option<&str>| Builder {
            name: name.into(),
            driver: Some(driver.into()),
            current: true,
            status: "running".into(),
            buildkit: buildkit.map(Into::into),
            platforms: Vec::new(),
            nodes: 1,
            error: None,
            last_activity: None,
            details: Vec::new(),
        };
        // The engine's own BuildKit from before the fix. Docker Engine 28.0.4 on GitHub's Ubuntu
        // runner stopped this way when the live suite read its history.
        let engine = unsafe_history(&builder("default", "docker", Some("v0.20.2"))).unwrap();
        assert!(engine.contains("BuildKit v0.20.2") && engine.contains("moby/moby#52257") && engine.contains("Docker Engine 29.4"), "{engine}");
        let own = unsafe_history(&builder("ci", "docker-container", Some("v0.28.1"))).unwrap();
        assert!(own.starts_with("ci runs BuildKit v0.28.1") && own.contains("BuildKit 0.29 or later"), "{own}");
        assert!(unsafe_history(&builder("desktop-linux", "docker", Some("v0.25.2-desktop.1"))).is_some());
        for safe in ["v0.29.0-rc1", "v0.29.0", "v0.35.2", "0.30.1", "v1.0.0"] {
            assert_eq!(unsafe_history(&builder("default", "docker", Some(safe))), None, "{safe}");
        }
        assert_eq!(unsafe_history(&builder("ci", "docker-container", None)), None, "not started yet, so no version");
    }

    #[test]
    fn reads_the_history_list() {
        // Docker Desktop 29.10.2, Buildx 0.39.0.
        let out = r#"{"cached_steps":1,"completed_at":"2026-12-28T13:47:15.957958114Z","completed_steps":5,"created_at":"2026-12-28T13:47:11.561083947Z","name":"api","ref":"desktop-linux/desktop-linux/egkm58ezgytu2q64teiq3ocfa","status":"Error","total_steps":5}
{"cached_steps":0,"completed_at":"2026-12-28T12:05:47.222523533Z","completed_steps":6,"created_at":"2026-12-28T12:05:35.391697167Z","name":"","ref":"desktop-linux/desktop-linux/3d60r36x6sfgx38qultwl37v8","status":"Completed","total_steps":6}
{"cached_steps":2,"completed_at":"2026-12-28T13:47:35.111360465Z","completed_steps":8,"created_at":"2026-12-28T13:47:27.700679615Z","name":"qs-bake-probe","ref":"desktop-linux/desktop-linux/dz6arto36xff9835mn9qt9icl","status":"Completed","total_steps":8}"#;
        let list = parse_list(out, 10);
        assert_eq!(
            list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["dz6arto36xff9835mn9qt9icl", "egkm58ezgytu2q64teiq3ocfa", "3d60r36x6sfgx38qultwl37v8"],
            "newest first"
        );
        let failed = &list[1];
        assert_eq!((failed.name.as_deref(), failed.status.as_str(), failed.total_steps, failed.cached_steps), (Some("api"), "error", 5, 1));
        assert_eq!(failed.created_ms, Some(1_798_465_631_561));
        assert_eq!(failed.completed_ms.zip(failed.created_ms).map(|(c, s)| c - s), Some(4_396));
        assert_eq!(list[2].name, None, "an empty name is none");
        assert_eq!(parse_list(out, 1).len(), 1);
        assert!(parse_list("", 10).is_empty());
    }

    #[test]
    fn reads_a_record_in_detail() {
        let out = r#"{"Name":"qs-bake-probe","Ref":"dz6arto36xff9835mn9qt9icl","Context":"C:\\Users\\dev\\qs-bake-probe","Dockerfile":"Dockerfile","Platform":["linux/amd64"],"NamedContexts":[{"Name":"base","Value":"input:0-base"}],"StartedAt":"2026-12-28T07:47:27.700679615-06:00","CompletedAt":"2026-12-28T07:47:35.111360465-06:00","Duration":7410680850,"Status":"completed","NumCompletedSteps":8,"NumTotalSteps":8,"NumCachedSteps":2,"BuildArgs":[{"Name":"MODE","Value":"debug"}],"Config":{"ImageResolveMode":"local"},"Materials":[{"URI":"pkg:docker/alpine@3.21?platform=linux%2Famd64","Digests":["sha256:bc21"]}],"Attachments":[{"Digest":"sha256:0773","Type":"application/vnd.oci.image.index.v1+json"},{"Digest":"sha256:b722","Platform":"linux/amd64","Type":"application/vnd.oci.image.manifest.v1+json"}]}"#;
        let d = parse_inspect(out).unwrap();
        assert_eq!((d.id.as_str(), d.name.as_deref(), d.status.as_str()), ("dz6arto36xff9835mn9qt9icl", Some("qs-bake-probe"), "completed"));
        assert_eq!(d.duration_ms, Some(7410));
        assert_eq!(d.started_ms, Some(1_798_465_647_700), "the offset is read");
        assert_eq!(d.build_args, [Setting { key: "MODE".into(), value: "debug".into() }]);
        assert_eq!(d.named_contexts[0].key, "base");
        assert_eq!(d.platforms, ["linux/amd64"]);
        assert_eq!(d.materials[0].digests, ["sha256:bc21"]);
        assert_eq!((d.attachments[1].platform.as_deref(), d.attachments[1].kind.as_str()), (Some("linux/amd64"), "application/vnd.oci.image.manifest.v1+json"));
        assert_eq!((d.image_resolve_mode.as_deref(), d.error.as_ref()), (Some("local"), None));

        // A failure carries the Dockerfile lines around it, base64-encoded, and a stack trace that's left out.
        let failed = r#"{"Name":"api","Ref":"egkm58ezgytu2q64teiq3ocfa","Status":"failed","Error":{"Code":2,"Message":"process \"/bin/sh -c echo api \u0026\u0026 exit 3\" did not complete successfully: exit code: 3","Name":"[2/2] RUN echo api \u0026\u0026 exit 3","Logs":["api"],"Sources":"RG9ja2VyZmlsZToyCi0tLS0tLS0tLS0tLS0tLS0tLS0tCiAgIDEgfCAgICAgRlJPTSBhbHBpbmU6My4yMQogICAyIHwgPj4+IFJVTiBlY2hvIGFwaSAmJiBleGl0IDMNCiAgIDMgfCAgICAgCi0tLS0tLS0tLS0tLS0tLS0tLS0tCgo=","Stack":"cHJvY2Vzcw=="}}"#;
        let e = parse_inspect(failed).unwrap().error.unwrap();
        assert_eq!(e.step.as_deref(), Some("[2/2] RUN echo api && exit 3"));
        assert_eq!(e.logs, ["api"]);
        assert!(e.source.as_deref().is_some_and(|s| s.starts_with("Dockerfile:2") && s.contains(">>> RUN echo api && exit 3") && !s.contains('\r')), "{e:?}");
        assert!(parse_inspect("[]").is_err() && parse_inspect("").is_err());
    }

    #[test]
    fn knows_what_this_buildx_can_do() {
        let help = "Usage:  docker buildx history [OPTIONS] COMMAND\n\nCommands to work on build records\n\nManagement Commands:\n  inspect     Inspect a build record\n\nCommands:\n  export      Export build records into Docker Desktop bundle\n  import      Import build records into Docker Desktop\n  logs        Print the logs of a build record\n  ls          List build records\n  open        Open a build record in Docker Desktop\n  rm          Remove build records\n  trace       Show the OpenTelemetry trace of a build record\n";
        let desktop = parse_history_help(help, true);
        assert!(desktop.list && desktop.inspect && desktop.export && desktop.remove && desktop.import && desktop.reason.is_none());
        let engine = parse_history_help(help, false);
        assert!(!engine.import && engine.import_reason.as_deref().is_some_and(|r| r.contains("Docker Desktop")));
        // WSL Containers' session: an unknown command prints Buildx's own help.
        let none = parse_history_help(
            "Extended build capabilities with BuildKit\n\nCommands:\n  bake        Build from a file\n  ls          List builder instances\n",
            true,
        );
        assert!(!none.list && none.reason.is_some());
        let older =
            parse_history_help("Commands to work on build records\n\nCommands:\n  ls          List build records\n  rm          Remove build records\n", true);
        assert!(older.list && !older.export && !older.import && older.import_reason.as_deref().is_some_and(|r| r.contains("0.24")));
    }

    #[test]
    fn history_arguments() {
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        assert_eq!(docker.args_history_list(Some("multiarch")).unwrap(), ["buildx", "history", "ls", "--builder", "multiarch", "--format", "json"]);
        assert_eq!(
            docker.args_history_inspect(None, "desktop-linux/desktop-linux/egkm58ezgytu2q64teiq3ocfa").unwrap(),
            ["buildx", "history", "inspect", "--format", "json", "egkm58ezgytu2q64teiq3ocfa"]
        );
        assert_eq!(docker.args_history_remove(None, "egkm58ezgytu2q64teiq3ocfa").unwrap(), ["buildx", "history", "rm", "egkm58ezgytu2q64teiq3ocfa"]);
        assert!(docker.args_history_inspect(None, "--all").is_err() && docker.args_history_inspect(None, "ABC").is_err());
        let dir = std::env::temp_dir();
        let out = dir.join("shop.dockerbuild").display().to_string();
        assert_eq!(docker.args_history_export(None, &[], &out).unwrap()[3..], ["--output", &out, "--all"]);
        assert_eq!(
            docker.args_history_export(None, &["egkm58ezgytu2q64teiq3ocfa".into()], &out).unwrap().last().map(String::as_str),
            Some("egkm58ezgytu2q64teiq3ocfa")
        );
        assert!(docker.args_history_export(None, &[], &dir.join("shop.zip").display().to_string()).is_err());
        assert!(docker.args_history_export(None, &[], &dir.join("missing").join("x.dockerbuild").display().to_string()).is_err());
        assert!(docker.args_history_import(&dir.join("never-made.dockerbuild").display().to_string()).is_err());
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        assert!(matches!(wslc.args_history_list(None), Err(EngineError::Unsupported(_))));
        assert_eq!(
            imported_link("docker-desktop://dashboard/build/.imported/_/k1snr5bc6q4aebo32ydct36pz\n").as_deref(),
            Some("docker-desktop://dashboard/build/.imported/_/k1snr5bc6q4aebo32ydct36pz")
        );
    }
}
