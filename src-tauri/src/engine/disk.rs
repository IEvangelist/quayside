//! Disk usage per category. Docker and Podman report it with `system df`; for WSL Containers it's
//! computed from image sizes, container writable layers and the session's virtual disk.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use super::{Backend, QUERY_TIMEOUT, error::EngineResult, model::EngineKind, parse::parse_size, strings};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UsageKind {
    Images,
    Containers,
    Volumes,
    BuildCache,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageCategory {
    pub kind: UsageKind,
    pub count: u64,
    pub active: u64,
    pub size_bytes: Option<u64>,
    pub reclaimable_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiskFile {
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    pub categories: Vec<UsageCategory>,
    /// The virtual disk that actually holds the data, when Quayside can see it.
    pub disk_file: Option<DiskFile>,
}

fn text(v: &Value, key: &str) -> String {
    v.as_object()
        .and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .map(|(_, v)| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

fn kind_of(label: &str) -> Option<UsageKind> {
    let l = label.to_lowercase();
    Some(if l.starts_with("image") {
        UsageKind::Images
    } else if l.starts_with("container") {
        UsageKind::Containers
    } else if l.contains("volume") {
        UsageKind::Volumes
    } else if l.contains("cache") {
        UsageKind::BuildCache
    } else {
        return None;
    })
}

/// Parses `system df` rows from Docker (NDJSON) or Podman (a JSON array).
pub fn parse_system_df(out: &str) -> Vec<UsageCategory> {
    let trimmed = out.trim();
    let rows: Vec<Value> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else {
        trimmed.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect()
    };
    rows.iter()
        .filter_map(|r| {
            Some(UsageCategory {
                kind: kind_of(&text(r, "Type"))?,
                count: text(r, "TotalCount").trim().parse().or_else(|_| text(r, "Total").trim().parse()).unwrap_or(0),
                active: text(r, "Active").trim().parse().unwrap_or(0),
                size_bytes: parse_size(&text(r, "Size")),
                // "1.2GB (40%)" → 1.2GB
                reclaimable_bytes: parse_size(text(r, "Reclaimable").split(" (").next().unwrap_or_default()),
            })
        })
        .collect()
}

/// `76B (virtual 7.81MB)` → 76 bytes written by the container itself.
pub fn writable_size(size: &str) -> Option<u64> {
    parse_size(size.split(" (").next().unwrap_or_default())
}

fn wslc_disk_file() -> Option<DiskFile> {
    let sessions: PathBuf = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join("wslc").join("sessions");
    let mut best: Option<(PathBuf, u64)> = None;
    for entry in std::fs::read_dir(&sessions).ok()?.flatten() {
        let file = entry.path().join("storage.vhdx");
        if let Ok(meta) = std::fs::metadata(&file) {
            if best.as_ref().is_none_or(|(_, size)| meta.len() > *size) {
                best = Some((file, meta.len()));
            }
        }
    }
    best.map(|(path, size_bytes)| DiskFile { path: display(&path), size_bytes })
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Backend {
    pub async fn disk_usage(&self) -> EngineResult<DiskUsage> {
        if self.kind != EngineKind::Wslc {
            let format = if self.kind == EngineKind::Podman { "json" } else { "{{json .}}" };
            let out = self.run(strings(&["system", "df", "--format", format]), QUERY_TIMEOUT).await?;
            return Ok(DiskUsage { categories: parse_system_df(&out), disk_file: None });
        }

        let (images, containers, volumes) =
            tokio::try_join!(self.images(), self.run(strings(&["ps", "--all", "--size", "--format", "json"]), QUERY_TIMEOUT), self.volumes())?;
        let used_images = images.iter().filter(|i| i.containers.unwrap_or(0) > 0).count() as u64;
        let image_size: u64 = images.iter().filter_map(|i| i.size_bytes).sum();
        let unused_image_size: u64 = images.iter().filter(|i| i.containers.unwrap_or(0) == 0).filter_map(|i| i.size_bytes).sum();

        let rows: Vec<Value> = containers.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect();
        let running = rows.iter().filter(|r| text(r, "State").eq_ignore_ascii_case("running")).count() as u64;
        let container_size: u64 = rows.iter().filter_map(|r| writable_size(&text(r, "Size"))).sum();
        let stopped_size: u64 = rows.iter().filter(|r| !text(r, "State").eq_ignore_ascii_case("running")).filter_map(|r| writable_size(&text(r, "Size"))).sum();

        Ok(DiskUsage {
            categories: vec![
                UsageCategory {
                    kind: UsageKind::Images,
                    count: images.len() as u64,
                    active: used_images,
                    size_bytes: Some(image_size),
                    reclaimable_bytes: Some(unused_image_size),
                },
                UsageCategory {
                    kind: UsageKind::Containers,
                    count: rows.len() as u64,
                    active: running,
                    size_bytes: Some(container_size),
                    reclaimable_bytes: Some(stopped_size),
                },
                // WSL Containers doesn't report volume sizes.
                UsageCategory { kind: UsageKind::Volumes, count: volumes.len() as u64, active: 0, size_bytes: None, reclaimable_bytes: None },
            ],
            disk_file: wslc_disk_file(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_system_df() {
        let out = r#"{"Active":"2","Reclaimable":"1.2GB (40%)","Size":"3GB","TotalCount":"5","Type":"Images"}
{"Active":"1","Reclaimable":"0B (0%)","Size":"12kB","TotalCount":"2","Type":"Containers"}
{"Active":"0","Reclaimable":"80MB","Size":"80MB","TotalCount":"1","Type":"Local Volumes"}
{"Active":"0","Reclaimable":"0B","Size":"0B","TotalCount":"0","Type":"Build Cache"}"#;
        let c = parse_system_df(out);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].kind, UsageKind::Images);
        assert_eq!(c[0].size_bytes, Some(3_000_000_000));
        assert_eq!(c[0].reclaimable_bytes, Some(1_200_000_000));
        assert_eq!(c[2].kind, UsageKind::Volumes);
        assert_eq!(c[3].kind, UsageKind::BuildCache);
    }

    #[test]
    fn podman_system_df() {
        let out = r#"[{"Type":"Images","Total":3,"Active":1,"Size":"1.5GB","Reclaimable":"900MB (60%)"}]"#;
        let c = parse_system_df(out);
        assert_eq!(c[0].count, 3);
        assert_eq!(c[0].reclaimable_bytes, Some(900_000_000));
    }

    #[test]
    fn container_writable_size() {
        assert_eq!(writable_size("76B (virtual 7.81MB)"), Some(76));
        assert_eq!(writable_size("0B"), Some(0));
    }
}
