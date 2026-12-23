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
        if let Ok(meta) = std::fs::metadata(&file) && best.as_ref().is_none_or(|(_, size)| meta.len() > *size) {
            best = Some((file, meta.len()));
        }
    }
    best.map(|(path, size_bytes)| DiskFile { path: display(&path), size_bytes })
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The most images, stopped containers and volumes an overview lists.
const OVERVIEW_IMAGES: usize = 25;
const OVERVIEW_STOPPED: usize = 50;
const OVERVIEW_VOLUMES: usize = 100;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageUse {
    /// `repository:tag`, or the short ID for an unnamed image.
    pub reference: String,
    pub id: String,
    pub size_bytes: Option<u64>,
    /// Containers made from it, running or not.
    pub containers: Vec<String>,
    /// No name and no tag.
    pub dangling: bool,
    pub created_at: Option<i64>,
    /// Its repository is pinned, so Quayside won't remove it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoppedContainer {
    pub name: String,
    pub image: String,
    pub status: String,
    pub app: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeUse {
    pub name: String,
    /// Containers that mount it; empty means nothing uses it.
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiskOverview {
    pub usage: DiskUsage,
    /// Largest first.
    pub images: Vec<ImageUse>,
    pub image_count: usize,
    pub stopped: Vec<StoppedContainer>,
    /// Unused first.
    pub volumes: Vec<VolumeUse>,
}

fn short_id(id: &str) -> String {
    id.trim_start_matches("sha256:").chars().take(12).collect()
}

/// Whether a container's image field names this image: by reference, by `name` for `name:latest`, or by ID.
pub fn uses_image(container_image: &str, reference: Option<&str>, id: &str) -> bool {
    let wanted = container_image.trim();
    if let Some(r) = reference
        && (wanted == r || r.strip_suffix(":latest") == Some(wanted))
    {
        return true;
    }
    let bare = wanted.trim_start_matches("sha256:");
    bare.len() >= 12 && id.trim_start_matches("sha256:").starts_with(bare)
}

/// Puts an overview together from the engine's lists.
pub fn overview(usage: DiskUsage, images: &[super::model::Image], containers: &[super::model::Container], volumes: &[String], users: &std::collections::HashMap<String, Vec<String>>) -> DiskOverview {
    let named = |s: &Option<String>| s.as_deref().filter(|v| !v.is_empty() && *v != "<none>").map(str::to_string);
    let mut list: Vec<ImageUse> = images
        .iter()
        .map(|i| {
            let (repo, tag) = (named(&i.repository), named(&i.tag));
            let reference = match (&repo, &tag) {
                (Some(r), Some(t)) => Some(format!("{r}:{t}")),
                (Some(r), None) => Some(r.clone()),
                _ => None,
            };
            let using: Vec<String> = containers.iter().filter(|c| uses_image(&c.image, reference.as_deref(), &i.id)).map(|c| c.name.clone()).collect();
            ImageUse {
                reference: reference.unwrap_or_else(|| short_id(&i.id)),
                id: short_id(&i.id),
                size_bytes: i.size_bytes,
                containers: using,
                dangling: repo.is_none() && tag.is_none(),
                created_at: i.created_at,
                pinned: i.pin.is_some(),
            }
        })
        .collect();
    list.sort_by(|a, b| b.size_bytes.unwrap_or(0).cmp(&a.size_bytes.unwrap_or(0)).then_with(|| a.reference.cmp(&b.reference)));
    let image_count = list.len();
    list.truncate(OVERVIEW_IMAGES);
    let stopped: Vec<StoppedContainer> = containers
        .iter()
        .filter(|c| matches!(c.state, super::model::ContainerState::Exited | super::model::ContainerState::Created | super::model::ContainerState::Dead))
        .filter(|c| !super::volumes::is_helper(&c.name))
        .take(OVERVIEW_STOPPED)
        .map(|c| StoppedContainer { name: c.name.clone(), image: c.image.clone(), status: c.status.clone(), app: c.compose_project.clone() })
        .collect();
    let mut vols: Vec<VolumeUse> = volumes.iter().map(|v| VolumeUse { name: v.clone(), used_by: users.get(v).cloned().unwrap_or_default() }).collect();
    vols.sort_by(|a, b| (!a.used_by.is_empty()).cmp(&!b.used_by.is_empty()).then_with(|| a.name.cmp(&b.name)));
    vols.truncate(OVERVIEW_VOLUMES);
    DiskOverview { usage, images: list, image_count, stopped, volumes: vols }
}

impl Backend {
    /// Disk use with what makes it up: the largest images and whether anything uses them, stopped
    /// containers, and volumes with the containers that mount them. For deciding what to clean up.
    pub async fn disk_overview(&self) -> EngineResult<DiskOverview> {
        let (usage, images, containers) = tokio::try_join!(self.disk_usage(), self.images(), self.containers())?;
        let (volumes, users) = tokio::try_join!(self.volumes(), self.volumes_in_use())?;
        let names: Vec<String> = volumes.into_iter().map(|v| v.name).collect();
        Ok(overview(usage, &images, &containers, &names, &users))
    }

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

    #[test]
    fn overview_says_what_uses_each_image_and_volume() {
        use crate::engine::model::{Container, ContainerState, Image};
        let image = |id: &str, repo: Option<&str>, tag: Option<&str>, size: u64| Image {
            id: id.into(),
            repository: repo.map(Into::into),
            tag: tag.map(Into::into),
            size_bytes: Some(size),
            created_at: None,
            containers: None,
            pin: None,
        };
        let container = |name: &str, image: &str, state: ContainerState| Container {
            id: format!("{name}-id"),
            name: name.into(),
            image: image.into(),
            command: None,
            state,
            health: None,
            status: "Exited (0) 3 weeks ago".into(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: Vec::new(),
        };
        let images = [
            image("sha256:aaaaaaaaaaaa1111", Some("nginx"), Some("latest"), 200),
            image("sha256:bbbbbbbbbbbb2222", Some("<none>"), Some("<none>"), 900),
            image("sha256:cccccccccccc3333", Some("shop-api"), Some("1.2"), 500),
        ];
        let containers = [
            container("web", "nginx", ContainerState::Running),
            container("old", "cccccccccccc", ContainerState::Exited),
            container("quayside-helper-1", "busybox", ContainerState::Exited),
        ];
        let users = std::collections::HashMap::from([("pgdata".to_string(), vec!["db".to_string()])]);
        let usage = DiskUsage { categories: Vec::new(), disk_file: None };
        let o = overview(usage, &images, &containers, &["pgdata".into(), "cache".into()], &users);
        assert_eq!(o.images.iter().map(|i| i.reference.as_str()).collect::<Vec<_>>(), ["bbbbbbbbbbbb", "shop-api:1.2", "nginx:latest"], "largest first");
        assert!(o.images[0].dangling && o.images[0].containers.is_empty());
        assert_eq!(o.images[1].containers, ["old"], "matched by ID");
        assert_eq!(o.images[2].containers, ["web"], "nginx means nginx:latest");
        assert_eq!(o.stopped.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["old"], "helpers and running containers aren't listed");
        assert_eq!(o.volumes[0], VolumeUse { name: "cache".into(), used_by: Vec::new() }, "unused volumes first");
        assert_eq!(o.volumes[1].used_by, ["db"]);
    }

    #[test]
    fn mounts_are_grouped_by_volume() {
        let inspect = r#"[{"Name":"/db","Mounts":[{"Type":"volume","Name":"pgdata"},{"Type":"bind","Source":"C:\\x"}]},{"Name":"/backup","Mounts":[{"Type":"volume","Name":"pgdata"}]},{"Name":"/quayside-helper-9","Mounts":[{"Type":"volume","Name":"cache"}]}]"#;
        let m = crate::engine::volumes::mounts_by_volume(inspect);
        assert_eq!(m.get("pgdata").map(Vec::as_slice), Some(["db".to_string(), "backup".to_string()].as_slice()));
        assert!(!m.contains_key("cache"), "Quayside's own helpers don't count");
    }
}
