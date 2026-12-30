//! Cleanups: Remove Stopped Containers, Remove Untagged Images, Remove Unused Images, Remove Unused
//! Volumes and Networks, and Clear Build Cache.
//!
//! [`Backend::cleanup_plan`] works out what a cleanup takes, with each one's size where the engine
//! measures it, and what it leaves with the reason, without removing anything. The window lists
//! that, and [`Backend::cleanup`] removes exactly the items it listed, checking each against a fresh
//! plan first, so one that's been pinned, started or put to use since then stays. What went comes
//! back with the space it freed: what the removed items' sizes add up to, or for the build cache,
//! what the engine reports.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::Duration,
};

use serde::Serialize;
use serde_json::Value;

use super::{
    ACTION_TIMEOUT, Backend, ObjectType, PruneTarget, QUERY_TIMEOUT,
    cli::operand,
    disk::{uses_image, writable_size},
    error::{EngineError, EngineResult},
    field, field_value, json_records,
    model::{Container, ContainerState, EngineKind, Image, Network, PodOf, Volume},
    networks,
    parse::parse_size,
    strings, volumes,
};
use crate::{locks::LockExt, pins::PinOwner};

/// Why a cleanup leaves something alone, said in its row.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "reason", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Keep {
    /// Its repository is pinned.
    Pinned,
    /// The version an update replaced, kept so the update to `reference` can be rolled back.
    RollBack { reference: String },
    /// Containers use it, running or stopped: `by` names them, and `count` says how many when the
    /// engine counted more than it named.
    InUse { by: Vec<String>, count: usize },
    /// A part of Quayside's Kubernetes cluster, which can't start again without it.
    Cluster,
    /// A volume with a name, whose data stays until someone deletes it.
    Named,
    /// The container that holds a Podman pod's namespaces, which goes with its pod.
    Pod { pod: String },
}

/// One thing a cleanup takes or leaves.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CleanupItem {
    /// What the window sends back to remove it: a container's or an image's ID, or a volume's or a
    /// network's name.
    pub id: String,
    /// What the window shows: a container's name, an image's tags, the ID of an untagged image, or
    /// a volume's or a network's name.
    pub name: String,
    /// An untagged image's repository, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The space it takes, where the engine measures it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// Why it stays; none for one the cleanup takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep: Option<Keep>,
    /// An image's tags, which removing it names, so the last one deletes it. Empty when the ID does.
    #[serde(skip)]
    refs: Vec<String>,
}

impl CleanupItem {
    fn new(id: impl Into<String>, name: impl Into<String>, size_bytes: Option<u64>, keep: Option<Keep>) -> CleanupItem {
        CleanupItem { id: id.into(), name: name.into(), repository: None, size_bytes, keep, refs: Vec::new() }
    }

    pub fn goes(&self) -> bool {
        self.keep.is_none()
    }
}

/// What a cleanup takes, largest first, then what it leaves, by name.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPlan {
    pub items: Vec<CleanupItem>,
}

/// Something the engine refused to remove, with what it said.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Refused {
    pub name: String,
    pub message: String,
}

/// What a cleanup did.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CleanupResult {
    /// What went, by the names the plan showed.
    pub removed: Vec<String>,
    /// What the engine refused.
    pub failed: Vec<Refused>,
    /// What was listed to go but stays now, with why: something started using it, or it was
    /// pinned, since the plan was made.
    pub kept: Vec<CleanupItem>,
    /// The space freed: what the removed items' sizes add up to when the engine measured every one
    /// of them, or the build cache's own report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freed_bytes: Option<u64>,
}

/// The most items one cleanup takes at once, far more than any engine holds.
const MOST: usize = 10_000;
/// How long a plan waits for the engine to measure every volume before going on without sizes.
const MEASURE_TIMEOUT: Duration = Duration::from_secs(20);

/// What goes first, largest first, then what stays; each by name after that.
fn ordered(mut items: Vec<CleanupItem>) -> Vec<CleanupItem> {
    items.sort_by(|a, b| {
        b.goes()
            .cmp(&a.goes())
            .then_with(|| if a.goes() { b.size_bytes.unwrap_or(0).cmp(&a.size_bytes.unwrap_or(0)) } else { Ordering::Equal })
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

/// Containers using something, as a reason to keep it; none when nothing does.
fn in_use(by: Vec<String>, counted: usize) -> Option<Keep> {
    let count = counted.max(by.len());
    (count > 0).then_some(Keep::InUse { by, count })
}

/// Remove Stopped Containers: every container that's been created but not started, has exited or
/// is dead, as `container prune` takes them, apart from Quayside's short-lived helpers, which never
/// show. The parts of Quayside's Kubernetes cluster stay, so a stopped cluster can start again, and
/// so does the container that holds a Podman pod's namespaces, which goes with its pod.
pub fn containers_plan(containers: &[Container], pods: &HashMap<String, PodOf>, sizes: &HashMap<String, u64>, cluster: &str) -> Vec<CleanupItem> {
    let ours = format!("k3d-{cluster}-");
    let items = containers
        .iter()
        .filter(|c| matches!(c.state, ContainerState::Created | ContainerState::Exited | ContainerState::Dead))
        .filter(|c| !volumes::is_helper(&c.name))
        .map(|c| {
            let keep =
                if c.name.starts_with(&ours) { Some(Keep::Cluster) } else { pods.get(&c.id).filter(|p| p.infra).map(|p| Keep::Pod { pod: p.pod.clone() }) };
            CleanupItem::new(c.id.clone(), c.name.clone(), size_of(sizes, &c.id), keep)
        })
        .collect();
    ordered(items)
}

/// A container's size by its ID, which another listing may have shortened.
fn size_of(sizes: &HashMap<String, u64>, id: &str) -> Option<u64> {
    sizes
        .get(id)
        .copied()
        .or_else(|| sizes.iter().find(|(listed, _)| listed.len() >= 12 && (id.starts_with(listed.as_str()) || listed.starts_with(id))).map(|(_, size)| *size))
}

/// Each container's writable layer by its ID, from a listing made with `--size`: Docker's CLI
/// writes `76B (virtual 7.81MB)`, Podman an object with `rwSize`.
pub fn container_sizes(out: &str) -> HashMap<String, u64> {
    json_records(out)
        .into_iter()
        .filter_map(|r| {
            let id = field(&r, "ID")?;
            let size = match field_value(&r, "Size")? {
                Value::Object(o) => o.iter().find(|(k, _)| k.eq_ignore_ascii_case("rwSize")).and_then(|(_, v)| v.as_u64()),
                Value::String(s) => writable_size(s),
                Value::Number(n) => n.as_u64(),
                _ => None,
            }?;
            Some((id, size))
        })
        .collect()
}

/// `repository:tag`, for a row with both.
fn tagged(image: &Image) -> Option<String> {
    let named = |s: &Option<String>| s.clone().filter(|v| !v.is_empty() && v != "<none>");
    Some(format!("{}:{}", named(&image.repository)?, named(&image.tag)?))
}

/// One item per image, with every tag it's listed under. `untagged_only` leaves out images with a
/// tag, as `image prune` does without `--all`.
fn image_items(images: &[Image], containers: &[Container], untagged_only: bool) -> Vec<CleanupItem> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for image in images {
        if !seen.insert(image.id.as_str()) {
            continue;
        }
        let rows: Vec<&Image> = images.iter().filter(|i| i.id == image.id).collect();
        let mut refs: Vec<String> = rows.iter().filter_map(|i| tagged(i)).collect();
        refs.sort();
        refs.dedup();
        if untagged_only && !refs.is_empty() {
            continue;
        }
        let users: Vec<String> = containers
            .iter()
            .filter(|c| uses_image(&c.image, None, &image.id) || refs.iter().any(|r| uses_image(&c.image, Some(r), &image.id)))
            .map(|c| c.name.clone())
            .collect();
        let counted = rows.iter().filter_map(|i| i.containers).max().unwrap_or(0) as usize;
        let keep = match rows.iter().find_map(|i| i.held.as_ref()) {
            Some(hold) => Some(Keep::RollBack { reference: hold.reference.clone() }),
            None if rows.iter().any(|i| matches!(i.pin, Some(PinOwner::User | PinOwner::App))) => Some(Keep::Pinned),
            None => in_use(users, counted),
        };
        let name = if refs.is_empty() { image.id.clone() } else { refs.join(", ") };
        let repository = if refs.is_empty() { rows.iter().find_map(|i| i.repository.clone().filter(|r| !r.is_empty() && r != "<none>")) } else { None };
        items.push(CleanupItem { repository, refs, ..CleanupItem::new(image.id.clone(), name, rows.iter().find_map(|i| i.size_bytes), keep) });
    }
    ordered(items)
}

/// Remove Untagged Images: images with no tag on any of their rows, as `image prune` takes them.
/// One a container uses stays, and so does one an update keeps for Roll Back.
pub fn untagged_plan(images: &[Image], containers: &[Container]) -> Vec<CleanupItem> {
    image_items(images, containers, true)
}

/// Remove Unused Images: every image no container uses, tagged or not, as `image prune --all` takes
/// them. A pinned image stays, and so does one an update keeps for Roll Back.
pub fn unused_images_plan(images: &[Image], containers: &[Container]) -> Vec<CleanupItem> {
    image_items(images, containers, false)
}

/// Remove Unused Volumes: the anonymous volumes no container uses, as `volumes::unused` picks them.
/// A volume a container mounts stays, and so do the parts of Quayside's cluster and every named
/// volume, whose data stays until someone deletes it. Save points never show.
pub fn volumes_plan(list: &[Volume], users: &HashMap<String, Vec<String>>, sizes: &HashMap<String, u64>) -> Vec<CleanupItem> {
    let goes: HashSet<&str> = volumes::unused(list, users).into_iter().collect();
    let items = list
        .iter()
        .filter(|v| !crate::savepoints::is_save_point(&v.name))
        .map(|v| {
            let keep = if goes.contains(v.name.as_str()) {
                None
            } else {
                let by = users.get(&v.name).cloned().unwrap_or_default();
                in_use(by, 0).or(Some(if v.origin.cluster { Keep::Cluster } else { Keep::Named }))
            };
            CleanupItem::new(v.name.clone(), v.name.clone(), sizes.get(&v.name).copied(), keep)
        })
        .collect();
    ordered(items)
}

/// Remove Unused Networks: the networks `networks::unused` picks, no container on them, running or
/// stopped. A network a container is on stays, and so do the parts of Quayside's cluster. Built-in
/// networks never show.
pub fn networks_plan(list: &[Network], containers: &[Container]) -> Vec<CleanupItem> {
    let goes: HashSet<&str> = networks::unused(list, containers).into_iter().collect();
    let items = list
        .iter()
        .filter(|n| !n.builtin)
        .map(|n| {
            let keep = if goes.contains(n.name.as_str()) {
                None
            } else {
                let by = containers.iter().filter(|c| c.networks.contains(&n.name)).map(|c| c.name.clone()).collect();
                in_use(by, 0).or(Some(Keep::Cluster))
            };
            CleanupItem::new(n.name.clone(), n.name.clone(), None, keep)
        })
        .collect();
    ordered(items)
}

/// Each volume's size from `system df --verbose`'s JSON: `{"Volumes": [{"Name": …, "Size": "44MB"}]}`.
pub fn volume_sizes(out: &str) -> HashMap<String, u64> {
    let report: Value = serde_json::from_str(out.trim()).unwrap_or_default();
    report
        .get("Volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v.get("Name")?.as_str()?.to_string(), parse_size(v.get("Size")?.as_str()?)?)))
        .collect()
}

/// The space `builder prune` says it freed, from its last line: `Total: 1.131GB` from BuildKit, or
/// `Total reclaimed space: 1.131GB` from older engines.
pub fn build_cache_freed(out: &str) -> Option<u64> {
    out.lines()
        .rev()
        .map(str::trim)
        .find(|l| l.to_ascii_lowercase().starts_with("total"))
        .and_then(|l| l.split_once(':'))
        .and_then(|(_, size)| parse_size(size))
}

/// Volume sizes from the last plan on each engine, so the cleanup that follows can say what it freed
/// without reading every volume again.
static MEASURED: Mutex<Vec<(EngineKind, HashMap<String, u64>)>> = Mutex::new(Vec::new());

fn remember(kind: EngineKind, sizes: &HashMap<String, u64>) {
    let mut measured = MEASURED.lock_safe();
    measured.retain(|(k, _)| *k != kind);
    measured.push((kind, sizes.clone()));
}

fn measured(kind: EngineKind) -> HashMap<String, u64> {
    MEASURED.lock_safe().iter().find(|(k, _)| *k == kind).map(|(_, sizes)| sizes.clone()).unwrap_or_default()
}

impl Backend {
    /// What a cleanup would take and what it would leave, with sizes where the engine measures them.
    /// Nothing is removed.
    pub async fn cleanup_plan(&self, target: PruneTarget) -> EngineResult<CleanupPlan> {
        self.plan(target, true).await
    }

    /// `measure` reads every volume's size, which takes a while, so the check before removing skips
    /// it and uses what the plan the window showed measured.
    async fn plan(&self, target: PruneTarget, measure: bool) -> EngineResult<CleanupPlan> {
        let items = match target {
            PruneTarget::Containers => {
                let (listed, sizes) = tokio::join!(self.containers_in_pods(), self.container_sizes());
                let (list, pods) = listed?;
                containers_plan(&list, &pods, &sizes, &crate::kube::k3d::name())
            }
            PruneTarget::DanglingImages | PruneTarget::UnusedImages => {
                let (images, containers) = tokio::try_join!(self.images(), self.containers())?;
                if target == PruneTarget::DanglingImages { untagged_plan(&images, &containers) } else { unused_images_plan(&images, &containers) }
            }
            PruneTarget::Volumes => {
                let (list, users) = tokio::try_join!(self.volumes(), self.volumes_in_use())?;
                let sizes = if measure && !volumes::unused(&list, &users).is_empty() { self.volume_sizes().await } else { HashMap::new() };
                if measure {
                    remember(self.kind, &sizes);
                }
                volumes_plan(&list, &users, &sizes)
            }
            PruneTarget::Networks => {
                let (list, containers) = tokio::try_join!(self.networks(), self.containers())?;
                networks_plan(&list, &containers)
            }
            PruneTarget::BuildCache => return Err(EngineError::InvalidInput("Clear Build Cache clears all of it, so there's no list to read.".into())),
        };
        Ok(CleanupPlan { items })
    }

    /// Removes exactly `ids`, each one the window listed to go. One that a fresh plan keeps now (it
    /// was pinned, or something started using it) stays and comes back in `kept`; one that's gone
    /// already is passed over. Removal goes on past one the engine refuses.
    pub async fn cleanup(&self, target: PruneTarget, ids: &[String]) -> EngineResult<CleanupResult> {
        if target == PruneTarget::BuildCache {
            return self.clear_build_cache().await;
        }
        if ids.len() > MOST {
            return Err(EngineError::InvalidInput(format!("A cleanup takes at most {MOST} items at once.")));
        }
        if ids.is_empty() {
            return Ok(CleanupResult::default());
        }
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let fresh = self.plan(target, false).await?;
        let measured = if target == PruneTarget::Volumes { measured(self.kind) } else { HashMap::new() };
        let mut result = CleanupResult::default();
        let mut freed = Some(0u64);
        for item in fresh.items.into_iter().filter(|i| wanted.contains(i.id.as_str())) {
            if !item.goes() {
                result.kept.push(item);
                continue;
            }
            match self.remove_item(target, &item).await {
                Ok(()) => {
                    let size = item.size_bytes.or_else(|| measured.get(&item.id).copied());
                    freed = freed.zip(size).map(|(sum, size)| sum.saturating_add(size));
                    result.removed.push(item.name);
                }
                Err(e) => result.failed.push(Refused { name: item.name, message: e.to_string() }),
            }
        }
        let any = !result.removed.is_empty();
        result.freed_bytes = freed.filter(|_| any);
        Ok(result)
    }

    /// Clears the build cache, with the space the engine says it freed.
    pub async fn clear_build_cache(&self) -> EngineResult<CleanupResult> {
        let out = self.run(self.args_prune_build_cache(false)?, ACTION_TIMEOUT).await?;
        Ok(CleanupResult { freed_bytes: build_cache_freed(&out), ..CleanupResult::default() })
    }

    async fn remove_item(&self, target: PruneTarget, item: &CleanupItem) -> EngineResult<()> {
        match target {
            PruneTarget::Containers => self.remove(ObjectType::Container, &item.id, false).await,
            PruneTarget::DanglingImages | PruneTarget::UnusedImages => {
                // Every tag in one `rmi`: the last one deletes the image. An untagged image goes by its ID.
                let mut args = strings(&["rmi"]);
                if item.refs.is_empty() {
                    args.push(operand(&item.id, "image")?);
                }
                for reference in &item.refs {
                    args.push(operand(reference, "image reference")?);
                }
                self.run(args, ACTION_TIMEOUT).await.map(drop)
            }
            PruneTarget::Volumes => self.remove(ObjectType::Volume, &item.id, false).await,
            PruneTarget::Networks => self.remove(ObjectType::Network, &item.id, false).await,
            PruneTarget::BuildCache => Ok(()),
        }
    }

    /// Each stopped container's writable layer, best effort: Docker's CLI measures only the stopped
    /// ones, the others every container, and Apple's containers report none.
    async fn container_sizes(&self) -> HashMap<String, u64> {
        let args = match self.kind {
            EngineKind::Docker | EngineKind::WindowsContainers => strings(&[
                "ps",
                "--all",
                "--no-trunc",
                "--size",
                "--filter",
                "status=created",
                "--filter",
                "status=exited",
                "--filter",
                "status=dead",
                "--format",
                "{{json .}}",
            ]),
            EngineKind::Wslc => strings(&["ps", "--all", "--size", "--format", "json"]),
            EngineKind::Podman => strings(&["ps", "--all", "--size", "--format", "json"]),
            EngineKind::Apple => return HashMap::new(),
        };
        self.run(args, QUERY_TIMEOUT).await.map(|out| container_sizes(&out)).unwrap_or_default()
    }

    /// Each volume's size, best effort, from Docker's CLI, which Docker Engine, Windows containers and
    /// Apple's containers answer through. Podman's CLI can't write its verbose report as JSON, and WSL
    /// Containers doesn't measure volumes.
    async fn volume_sizes(&self) -> HashMap<String, u64> {
        if !matches!(self.kind, EngineKind::Docker | EngineKind::WindowsContainers | EngineKind::Apple) {
            return HashMap::new();
        }
        self.run(strings(&["system", "df", "--verbose", "--format", "{{json .}}"]), MEASURE_TIMEOUT).await.map(|out| volume_sizes(&out)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{podman, wslc};
    use crate::pins::Hold;

    fn container(name: &str, image: &str, state: ContainerState, networks: &[&str]) -> Container {
        Container {
            id: format!("{name}-id"),
            name: name.into(),
            image: image.into(),
            command: None,
            state,
            health: None,
            status: String::new(),
            created_at: None,
            ports: Vec::new(),
            compose_project: None,
            compose_service: None,
            compose_dir: None,
            compose_file: None,
            networks: networks.iter().map(|n| n.to_string()).collect(),
            devcontainer: None,
        }
    }

    fn image(id: &str, repository: Option<&str>, tag: Option<&str>, size: u64) -> Image {
        Image {
            id: id.into(),
            repository: repository.map(Into::into),
            tag: tag.map(Into::into),
            size_bytes: Some(size),
            created_at: None,
            containers: None,
            pin: None,
            held: None,
        }
    }

    fn shown(items: &[CleanupItem]) -> Vec<(&str, Option<&Keep>)> {
        items.iter().map(|i| (i.name.as_str(), i.keep.as_ref())).collect()
    }

    #[test]
    fn remove_stopped_keeps_the_cluster_and_a_pods_infra_container_and_never_shows_helpers() {
        use ContainerState::*;
        let containers = [
            container("web", "nginx", Running, &[]),
            container("old", "alpine", Exited, &[]),
            container("made", "alpine", Created, &[]),
            container("broken", "alpine", Dead, &[]),
            container("paused", "alpine", Paused, &[]),
            container("k3d-quayside-server-0", "rancher/k3s", Exited, &[]),
            container("k3d-other-server-0", "rancher/k3s", Exited, &[]),
            container("quayside-helper-3f9a", "busybox", Created, &[]),
            container("shop-infra", "k8s.gcr.io/pause", Exited, &[]),
        ];
        let pods = HashMap::from([("shop-infra-id".to_string(), PodOf { pod: "shop".into(), infra: true })]);
        let sizes = HashMap::from([
            ("old-id".to_string(), 4_096),
            ("made-id".to_string(), 0),
            ("broken-id".to_string(), 12_288),
            ("k3d-quayside-server-0-id".to_string(), 9_000),
        ]);
        let plan = containers_plan(&containers, &pods, &sizes, "quayside");
        assert_eq!(
            shown(&plan),
            [
                ("broken", None),
                ("old", None),
                ("k3d-other-server-0", None),
                ("made", None),
                ("k3d-quayside-server-0", Some(&Keep::Cluster)),
                ("shop-infra", Some(&Keep::Pod { pod: "shop".into() })),
            ],
            "what goes, largest first, then what stays: another k3d cluster isn't Quayside's"
        );
        assert_eq!(plan[0].id, "broken-id", "removed by its ID");
        assert_eq!((plan[0].size_bytes, plan[2].size_bytes), (Some(12_288), None));
    }

    #[test]
    fn container_sizes_come_from_each_engines_listing() {
        // Docker Engine 29: `ps --all --no-trunc --size --filter status=exited --format '{{json .}}'`.
        let docker = r#"{"Command":"\"/docker-entrypoint.…\"","CreatedAt":"2026-12-29 10:00:00 +0000 UTC","ID":"5fff471dbb7e5f8a","Image":"nginx","Labels":"","LocalVolumes":"0","Mounts":"","Names":"old","Networks":"bridge","Ports":"","RunningFor":"2 days ago","Size":"1.09kB (virtual 52.8MB)","State":"exited","Status":"Exited (0) 2 days ago"}"#;
        assert_eq!(container_sizes(docker), HashMap::from([("5fff471dbb7e5f8a".to_string(), 1_090)]));
        // Podman 5: `ps --all --size --format json`.
        let podman = r#"[{"Id":"9a0b537bbd25","Names":["cache"],"State":"exited","Size":{"rootFsSize":7800000,"rwSize":2048}},{"Id":"77aa","Names":["web"],"State":"running"}]"#;
        assert_eq!(container_sizes(podman), HashMap::from([("9a0b537bbd25".to_string(), 2_048)]));
        // WSL Containers 3.1: `ps --all --size --format json`, short IDs.
        let wslc = r#"{"ID":"9a0b537bbd25","Names":"cache","Size":"0B","State":"exited"}"#;
        assert_eq!(size_of(&container_sizes(wslc), "9a0b537bbd25cc0e0d1f"), Some(0), "a short ID finds the full one");
    }

    #[test]
    fn remove_unused_images_lists_each_image_once_with_its_tags_and_says_why_others_stay() {
        let mut pinned = image("sha256:bbbbbbbbbbbb2222", Some("postgres"), Some("17"), 400);
        pinned.pin = Some(PinOwner::User);
        let mut held = image("sha256:cccccccccccc3333", Some("postgres"), None, 390);
        held.pin = Some(PinOwner::Rollback);
        held.held = Some(Hold { reference: "postgres:17".into(), until_ms: 1 });
        let mut counted = image("sha256:eeeeeeeeeeee5555", Some("redis"), Some("8"), 100);
        counted.containers = Some(2);
        let mut dashboard = image("sha256:999999999999aaaa", Some("mcr.microsoft.com/dotnet/aspire-dashboard"), Some("9.5"), 300);
        dashboard.pin = Some(PinOwner::App);
        let images = [
            image("sha256:aaaaaaaaaaaa1111", Some("nginx"), Some("latest"), 200),
            pinned,
            held,
            image("sha256:dddddddddddd4444", Some("shop-api"), Some("dev"), 500),
            image("sha256:dddddddddddd4444", Some("shop-api"), Some("1.2"), 500),
            counted,
            image("sha256:ffffffffffff6666", None, None, 900),
            dashboard,
            image("sha256:999999999999aaaa", Some("dashboard-copy"), Some("1"), 300),
        ];
        let containers = [container("web", "nginx", ContainerState::Exited, &[])];
        let plan = unused_images_plan(&images, &containers);
        assert_eq!(
            shown(&plan),
            [
                ("sha256:ffffffffffff6666", None),
                ("shop-api:1.2, shop-api:dev", None),
                ("dashboard-copy:1, mcr.microsoft.com/dotnet/aspire-dashboard:9.5", Some(&Keep::Pinned)),
                ("nginx:latest", Some(&Keep::InUse { by: vec!["web".into()], count: 1 })),
                ("postgres:17", Some(&Keep::Pinned)),
                ("redis:8", Some(&Keep::InUse { by: Vec::new(), count: 2 })),
                ("sha256:cccccccccccc3333", Some(&Keep::RollBack { reference: "postgres:17".into() })),
            ],
            "a pin on one of an image's tags keeps all of it"
        );
        assert_eq!(plan[1].size_bytes, Some(500), "an image's size counts once, whatever its tags");
        assert_eq!(plan[1].refs, ["shop-api:1.2", "shop-api:dev"], "removed by its tags");
        assert!(plan[0].refs.is_empty(), "an untagged image goes by its ID");
        assert_eq!(plan[6].repository.as_deref(), Some("postgres"));
    }

    #[test]
    fn remove_untagged_images_takes_only_images_with_no_tag() {
        let mut held = image("sha256:aaaa", None, None, 10);
        held.held = Some(Hold { reference: "postgres:17".into(), until_ms: 1 });
        let images = [
            held,
            image("sha256:bbbb", Some("postgres"), None, 20),
            image("sha256:cccc", Some("postgres"), Some("17"), 30),
            image("sha256:dddd", Some("nginx"), None, 40),
            image("sha256:dddd", Some("nginx"), Some("1.29"), 40),
            image("sha256:eeee111122223333", None, None, 50),
        ];
        let containers = [container("old", "eeee11112222", ContainerState::Exited, &[])];
        assert_eq!(
            shown(&untagged_plan(&images, &containers)),
            [
                ("sha256:bbbb", None),
                ("sha256:aaaa", Some(&Keep::RollBack { reference: "postgres:17".into() })),
                ("sha256:eeee111122223333", Some(&Keep::InUse { by: vec!["old".into()], count: 1 })),
            ],
            "a tag on any row of an image keeps it out, and a container made from its ID uses it"
        );
    }

    #[test]
    fn remove_unused_volumes_says_why_each_other_volume_stays() {
        let (used, unused) = ("a".repeat(64), "b".repeat(64));
        let volumes = podman::volumes(&format!(
            r#"[{{"Name":"{used}","Driver":"local"}},{{"Name":"{unused}","Driver":"local"}},{{"Name":"notes","Driver":"local"}},{{"Name":"k3d-quayside-server-0-data","Driver":"local","Labels":{{"dev.quayside.cluster":"quayside"}}}},{{"Name":"quayside-sp-notes-20261228-151402","Driver":"local"}}]"#
        ));
        let users = HashMap::from([(used.clone(), vec!["registry".to_string()])]);
        let sizes = HashMap::from([(unused.clone(), 44_000_000), ("notes".to_string(), 5_400)]);
        let plan = volumes_plan(&volumes, &users, &sizes);
        assert_eq!(
            shown(&plan),
            [
                (unused.as_str(), None),
                (used.as_str(), Some(&Keep::InUse { by: vec!["registry".into()], count: 1 })),
                ("k3d-quayside-server-0-data", Some(&Keep::Cluster)),
                ("notes", Some(&Keep::Named)),
            ],
            "save points never show"
        );
        assert_eq!(plan[0].size_bytes, Some(44_000_000));
    }

    #[test]
    fn remove_unused_networks_leaves_out_built_in_ones() {
        let networks = wslc::networks(
            r#"{"Driver":"bridge","ID":"1","Labels":"","Name":"bridge"}
{"Driver":"bridge","ID":"2","Labels":"com.docker.compose.project=shop","Name":"shop_default"}
{"Driver":"bridge","ID":"3","Labels":"com.docker.compose.project=todo","Name":"todo_default"}
{"Driver":"bridge","ID":"4","Labels":"app=k3d","Name":"k3d-quayside"}"#,
        );
        let containers = [container("shop-web-1", "nginx", ContainerState::Exited, &["shop_default"])];
        assert_eq!(
            shown(&networks_plan(&networks, &containers)),
            [("todo_default", None), ("k3d-quayside", Some(&Keep::Cluster)), ("shop_default", Some(&Keep::InUse { by: vec!["shop-web-1".into()], count: 1 }))]
        );
    }

    #[test]
    fn volume_sizes_come_from_dockers_verbose_report() {
        // Docker Engine 29: `system df --verbose --format '{{json .}}'`, trimmed.
        let out = r#"{"BuildCache":[],"Containers":[],"Images":[],"Volumes":[{"Availability":"N/A","Driver":"local","Group":"N/A","Labels":"","Links":"0","Mountpoint":"/var/lib/docker/volumes/9f3c/_data","Name":"9f3c","Scope":"local","Size":"44MB","Status":"N/A"},{"Driver":"nfs","Links":"1","Name":"share","Size":"N/A"}]}"#;
        assert_eq!(volume_sizes(out), HashMap::from([("9f3c".to_string(), 44_000_000)]), "a driver that doesn't measure has no size");
        assert!(volume_sizes("TYPE  TOTAL").is_empty(), "an older CLI's table");
    }

    #[test]
    fn the_build_cache_says_what_it_freed() {
        // BuildKit, through Docker Engine 29.
        let buildkit = "ID\t\t\t\t\t\tRECLAIMABLE\tSIZE\t\tLAST ACCESSED\nlzjv1z7bt0rzx6shycp7fds38*\ttrue\t0B\t\t2 hours ago\nTotal:\t1.131GB\n";
        assert_eq!(build_cache_freed(buildkit), Some(1_131_000_000));
        // The classic builder's report.
        assert_eq!(build_cache_freed("Deleted build cache objects:\nabc\n\nTotal reclaimed space: 12.5MB\n"), Some(12_500_000));
        assert_eq!(build_cache_freed(""), None);
    }

    #[test]
    fn the_plan_and_the_result_read_as_the_window_expects() {
        let keep = |k: Keep| serde_json::to_value(CleanupItem::new("x", "x", None, Some(k))).unwrap()["keep"].clone();
        assert_eq!(keep(Keep::Pinned), serde_json::json!({ "reason": "pinned" }));
        assert_eq!(keep(Keep::RollBack { reference: "postgres:17".into() }), serde_json::json!({ "reason": "rollBack", "reference": "postgres:17" }));
        assert_eq!(keep(Keep::InUse { by: vec!["web".into()], count: 1 }), serde_json::json!({ "reason": "inUse", "by": ["web"], "count": 1 }));
        assert_eq!(keep(Keep::Pod { pod: "shop".into() }), serde_json::json!({ "reason": "pod", "pod": "shop" }));
        let item = serde_json::to_value(CleanupItem { refs: vec!["a:1".into()], ..CleanupItem::new("sha256:1", "a:1", Some(5), None) }).unwrap();
        assert_eq!(item, serde_json::json!({ "id": "sha256:1", "name": "a:1", "sizeBytes": 5 }), "tags stay in the backend");
        let result = serde_json::to_value(CleanupResult { removed: vec!["a:1".into()], freed_bytes: Some(5), ..CleanupResult::default() }).unwrap();
        assert_eq!(result, serde_json::json!({ "removed": ["a:1"], "failed": [], "kept": [], "freedBytes": 5 }));
    }

    #[tokio::test]
    async fn a_cleanup_with_nothing_listed_asks_the_engine_nothing() {
        let docker = Backend { kind: EngineKind::Docker, exe: "no-such-docker.exe".into(), prefix: Vec::new() };
        assert_eq!(docker.cleanup(PruneTarget::Containers, &[]).await.unwrap(), CleanupResult::default());
        let many = vec!["x".to_string(); MOST + 1];
        assert!(matches!(docker.cleanup(PruneTarget::Volumes, &many).await, Err(EngineError::InvalidInput(_))));
        assert!(matches!(docker.cleanup_plan(PruneTarget::BuildCache).await, Err(EngineError::InvalidInput(_))));
    }
}
