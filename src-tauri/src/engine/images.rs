//! Image operations beyond listing: history, and (later) tag, push, save, load and import.

use serde::Serialize;
use serde_json::Value;

use super::{
    Backend, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    model::{EngineKind, Support},
    strings,
};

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
            Support::Unsupported { reason: "WSL Containers doesn't report image history, so Berth shows the image's layer digests instead.".into() }
        }
        EngineKind::Docker | EngineKind::Podman => Support::Available,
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

/// Builder steps often start with `/bin/sh -c #(nop) `, which is noise for people reading them.
fn tidy_step(step: &str) -> String {
    let s = step.trim();
    let s = s.strip_prefix("/bin/sh -c #(nop)").map(str::trim).unwrap_or(s);
    let s = s.strip_prefix("/bin/sh -c ").map(|rest| format!("RUN {}", rest.trim())).unwrap_or_else(|| s.to_string());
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn podman_history_array() {
        let out = r#"[{"id":"abc","created":"2026-04-16T23:53:26Z","CreatedBy":"/bin/sh -c apk add  curl","size":1024,"comment":""}]"#;
        let h = parse_history(out);
        assert_eq!(h[0].created_by, "RUN apk add curl");
        assert_eq!(h[0].size_bytes, Some(1024));
        assert_eq!(h[0].created_at.as_deref(), Some("2026-04-16T23:53:26Z"));
    }
}
