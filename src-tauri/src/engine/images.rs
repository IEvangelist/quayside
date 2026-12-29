//! Image operations beyond listing: history, tag, push, save, load and import.

use serde::Serialize;
use serde_json::Value;

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
    parse::{is_loopback_registry, registry_host},
    strings,
};

/// Long-running image file operations, run as cancellable jobs that stream their output.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum ImageFileOp {
    Save { references: Vec<String>, path: String },
    Load { path: String },
    Import { path: String, reference: Option<String> },
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub created_by: String,
    pub size_bytes: Option<u64>,
    pub created_at: Option<String>,
    pub comment: String,
}

pub fn history_support(kind: EngineKind) -> Support {
    match kind {
        EngineKind::Wslc => {
            Support::Unsupported { reason: "WSL Containers doesn't report image history, so Quayside shows the image's layer digests instead.".into() }
        }
        EngineKind::Docker | EngineKind::Podman | EngineKind::Apple | EngineKind::WindowsContainers => Support::Available,
    }
}

fn field<'a>(v: &'a Value, names: &[&str]) -> Option<&'a Value> {
    let obj = v.as_object()?;
    names.iter().find_map(|n| obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v))
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn size(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Builder steps often start with `/bin/sh -c #(nop) `, or `cmd /S /C #(nop) ` in Windows images,
/// which is noise for people reading them.
fn tidy_step(step: &str) -> String {
    let s = step.trim();
    let shell = ["/bin/sh -c ", "cmd /S /C "].into_iter().find(|p| s.get(..p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p)));
    let s = match shell {
        Some(prefix) => {
            let rest = s[prefix.len()..].trim();
            match rest.strip_prefix("#(nop)") {
                Some(instruction) => instruction.trim().to_string(),
                None => format!("RUN {rest}"),
            }
        }
        None => s.to_string(),
    };
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses Docker NDJSON (`--format {{json .}}`) or Podman's JSON array, newest layer first.
pub fn parse_history(out: &str) -> Vec<HistoryEntry> {
    let trimmed = out.trim();
    let values: Vec<Value> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else {
        trimmed.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect()
    };
    values
        .iter()
        .map(|v| HistoryEntry {
            created_by: tidy_step(&text(field(v, &["CreatedBy"]))),
            size_bytes: size(field(v, &["Size"])),
            created_at: Some(text(field(v, &["CreatedAt", "Created"]))).filter(|s| !s.is_empty()),
            comment: text(field(v, &["Comment"])),
        })
        .collect()
}

impl Backend {
    fn host_path(&self, path: &str) -> EngineResult<String> {
        self.engine_path(operand(path, "file")?)
    }

    pub fn args_push(&self, reference: &str) -> EngineResult<Vec<String>> {
        let reference = operand(reference, "image")?;
        crate::org::allow::enforce(self.kind, &reference)?;
        let mut args = vec!["push".to_string()];
        args.extend(self.plain_http_flag(&reference));
        args.push(reference);
        Ok(self.argv(args))
    }

    /// Docker treats a registry on this computer as plain HTTP on its own; Podman needs the flag.
    pub(crate) fn plain_http_flag(&self, reference: &str) -> Option<String> {
        (self.kind == EngineKind::Podman && registry_host(reference).is_some_and(is_loopback_registry)).then(|| "--tls-verify=false".to_string())
    }

    pub async fn tag_image(&self, source: &str, target: &str) -> EngineResult<()> {
        let target = operand(target, "new name")?;
        if target.chars().any(char::is_whitespace) || target.starts_with(['.', '/', ':']) || target.ends_with([':', '/']) {
            return Err(EngineError::InvalidInput("Use a name like registry/name:tag, without spaces.".into()));
        }
        self.run(vec!["tag".into(), operand(source, "image")?, target], ACTION_TIMEOUT).await.map(drop)
    }

    /// Full argument list for a save, load or import job.
    pub fn args_file_op(&self, op: &ImageFileOp) -> EngineResult<Vec<String>> {
        let args = match op {
            ImageFileOp::Save { references, path } => {
                if references.is_empty() {
                    return Err(EngineError::InvalidInput("Choose at least one image to save.".into()));
                }
                let mut args = vec!["save".into(), "--output".into(), self.host_path(path)?];
                for r in references {
                    args.push(operand(r, "image")?);
                }
                args
            }
            ImageFileOp::Load { path } => vec!["load".into(), "--input".into(), self.host_path(path)?],
            ImageFileOp::Import { path, reference } => {
                let mut args = vec!["import".into(), self.host_path(path)?];
                if let Some(r) = reference.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                    args.push(operand(r, "image name")?);
                }
                args
            }
        };
        Ok(self.argv(args))
    }

    pub async fn image_history(&self, reference: &str) -> EngineResult<Vec<HistoryEntry>> {
        if let Support::Unsupported { reason } = history_support(self.kind) {
            return Err(EngineError::Unsupported(reason));
        }
        let reference = operand(reference, "image")?;
        let mut args = match self.kind {
            EngineKind::Podman => strings(&["image", "history", "--no-trunc", "--format", "json"]),
            _ => strings(&["image", "history", "--no-trunc", "--human=false", "--format", "{{json .}}"]),
        };
        args.push(reference);
        Ok(parse_history(&self.run(args, QUERY_TIMEOUT).await?))
    }

    /// `inspect` of several images in one call per 40, which every engine accepts: the details of
    /// each, as a list. Fails as a whole when any of them is gone.
    pub async fn inspect_images(&self, ids: &[String]) -> EngineResult<Vec<Value>> {
        let mut found = Vec::new();
        for chunk in ids.chunks(40) {
            let mut args = if super::docker_style(self.kind) { strings(&["inspect", "--type", "image"]) } else { strings(&["image", "inspect"]) };
            for id in chunk {
                args.push(operand(id, "image")?);
            }
            let out = self.run(args, QUERY_TIMEOUT).await?;
            match serde_json::from_str::<Value>(out.trim()) {
                Ok(Value::Array(items)) => found.extend(items),
                Ok(other) => found.push(other),
                Err(e) => return Err(EngineError::Command { message: "The engine returned unreadable image details.".into(), detail: Some(e.to_string()) }),
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podman_pushes_to_registries_on_this_pc_over_plain_http() {
        let podman = Backend { kind: EngineKind::Podman, exe: "podman.exe".into(), prefix: Vec::new() };
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        assert_eq!(podman.args_push("localhost:5000/team/app:1").unwrap(), ["push", "--tls-verify=false", "localhost:5000/team/app:1"]);
        assert_eq!(podman.args_pull("127.0.0.1:5000/app").unwrap(), ["pull", "--tls-verify=false", "127.0.0.1:5000/app"]);
        assert_eq!(podman.args_push("ghcr.io/team/app:1").unwrap(), ["push", "ghcr.io/team/app:1"]);
        assert_eq!(podman.args_push("localhost/app").unwrap(), ["push", "--tls-verify=false", "localhost/app"]);
        assert_eq!(podman.args_pull("library/alpine").unwrap(), ["pull", "library/alpine"], "a namespace isn't a registry");
        assert_eq!(docker.args_push("localhost:5000/app").unwrap(), ["push", "localhost:5000/app"], "Docker allows it already");
    }

    /// Every pull Quayside makes builds its arguments here: the Pull dialog, Compose apps, templates,
    /// extensions, debug toolboxes, image updates and agents.
    #[test]
    fn pulls_and_pushes_to_registries_the_policy_leaves_out_are_refused_with_the_reason() {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "allow": ["ghcr.io/team"] } }));
        let _windows = crate::org::allow::testing::set(None);
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        let pull = docker.args_pull("redis:7").unwrap_err();
        assert!(matches!(&pull, EngineError::Blocked(_)));
        assert_eq!(pull.to_string(), "Your organization doesn't allow images from docker.io (registries.allow).");
        let push = docker.args_push("ghcr.io/other/app:1").unwrap_err();
        assert_eq!(push.to_string(), "Your organization doesn't allow images from ghcr.io/other/app (registries.allow).");
        assert!(docker.args_pull("ghcr.io/team/app:1").is_ok());
        assert!(docker.args_push("ghcr.io/team/app:1").is_ok());
    }

    #[test]
    fn docker_history_ndjson() {
        let out = r#"{"Comment":"buildkit.dockerfile.v0","CreatedAt":"2026-04-16T23:53:26Z","CreatedBy":"CMD [\"/bin/sh\"]","ID":"<missing>","Size":"0"}
{"Comment":"","CreatedAt":"2026-04-16T23:53:26Z","CreatedBy":"/bin/sh -c #(nop) ADD file:abc in / ","ID":"<missing>","Size":"7807582"}"#;
        let h = parse_history(out);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].created_by, r#"CMD ["/bin/sh"]"#);
        assert_eq!(h[0].size_bytes, Some(0));
        assert_eq!(h[1].created_by, "ADD file:abc in /");
        assert_eq!(h[1].size_bytes, Some(7807582));
    }

    #[test]
    fn windows_history_reads_without_cmds_prefix() {
        let out = r#"{"CreatedBy":"cmd /S /C #(nop)  CMD [\"cmd\" \"/S\" \"/C\" \"ping -t localhost\"]","Size":"0"}
{"CreatedBy":"cmd /S /C powershell -Command   Install-WindowsFeature Web-Server","Size":"41943040"}
{"CreatedBy":"Apply image 10.0.26100.4652","Size":"296747008"}"#;
        let h = parse_history(out);
        assert_eq!(h[0].created_by, r#"CMD ["cmd" "/S" "/C" "ping -t localhost"]"#);
        assert_eq!(h[1].created_by, "RUN powershell -Command Install-WindowsFeature Web-Server");
        assert_eq!(h[2].created_by, "Apply image 10.0.26100.4652", "the base layer reads as Windows wrote it");
    }

    #[test]
    fn file_ops_build_safe_arguments() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let save = ImageFileOp::Save { references: vec!["alpine:3.20".into()], path: r"C:\out\alpine.tar".into() };
        assert_eq!(wslc.args_file_op(&save).unwrap(), ["save", "--output", r"C:\out\alpine.tar", "alpine:3.20"]);
        let docker_wsl = Backend { kind: EngineKind::Docker, exe: "wsl.exe".into(), prefix: strings(&["-d", "Ubuntu", "--exec", "docker"]) };
        let load = ImageFileOp::Load { path: r"C:\in\a.tar".into() };
        assert_eq!(docker_wsl.args_file_op(&load).unwrap()[4..], ["load", "--input", "/mnt/c/in/a.tar"]);
        assert!(wslc.args_file_op(&ImageFileOp::Save { references: vec![], path: "x".into() }).is_err());
        assert!(wslc.args_file_op(&ImageFileOp::Import { path: "--x".into(), reference: None }).is_err());
    }

    #[test]
    fn podman_history_array() {
        let out = r#"[{"id":"abc","created":"2026-04-16T23:53:26Z","CreatedBy":"/bin/sh -c apk add  curl","size":1024,"comment":""}]"#;
        let h = parse_history(out);
        assert_eq!(h[0].created_by, "RUN apk add curl");
        assert_eq!(h[0].size_bytes, Some(1024));
        assert_eq!(h[0].created_at.as_deref(), Some("2026-04-16T23:53:26Z"));
    }
}
