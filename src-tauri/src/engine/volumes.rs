//! Volume tools. Engines can't read a volume directly, so Quayside mounts it into a short-lived helper
//! container (`busybox`, or `alpine` if that's already on the engine) and removes the helper after.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    ACTION_TIMEOUT, Backend, ObjectType, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    files::{FileEntry, LIST_SCRIPT, container_path, parse_listing},
    parse::image_key,
};

/// Images a volume helper uses when the engine already has one, in order.
pub(crate) const HELPER_CANDIDATES: [&str; 4] = ["busybox:1.37", "busybox:latest", "alpine:3.20", "alpine:latest"];
pub const HELPER_PULL: &str = "busybox:1.37";
pub const HELPER_PREFIX: &str = "quayside-helper-";

/// Whether a container is one of Quayside's short-lived volume helpers, which lists hide.
pub fn is_helper(name: &str) -> bool {
    name.starts_with(HELPER_PREFIX)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeUser {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub destination: String,
    pub read_only: bool,
}

/// Long-running volume operations, run as cancellable jobs.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum VolumeOp {
    Export { volume: String, path: String },
    Import { volume: String, path: String },
    Clone { volume: String, target: String },
}

/// Which containers mount `volume`, from one `inspect` of every container.
pub fn users_of(inspect: &str, volume: &str) -> Vec<VolumeUser> {
    mounts(inspect).into_iter().filter(|(v, _)| v == volume).map(|(_, user)| user).collect()
}

/// Each volume's users, from one `inspect` of every container.
pub fn users_by_volume(inspect: &str) -> std::collections::BTreeMap<String, Vec<VolumeUser>> {
    let mut out: std::collections::BTreeMap<String, Vec<VolumeUser>> = std::collections::BTreeMap::new();
    for (volume, user) in mounts(inspect) {
        out.entry(volume).or_default().push(user);
    }
    out
}

/// Every volume a container in an `inspect` mounts, with the container, leaving out Quayside's helpers.
fn mounts(inspect: &str) -> Vec<(String, VolumeUser)> {
    let value: Value = serde_json::from_str(inspect.trim()).unwrap_or_default();
    let items = match value {
        Value::Array(items) => items,
        other => vec![other],
    };
    items
        .iter()
        .flat_map(|c| {
            let name = c.get("Name").and_then(Value::as_str).unwrap_or_default().trim_start_matches('/').to_string();
            let id = c.get("Id").and_then(Value::as_str).unwrap_or_default().to_string();
            let running = c.pointer("/State/Running").and_then(Value::as_bool).unwrap_or(false);
            c.get("Mounts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|m| m.get("Type").and_then(Value::as_str) == Some("volume"))
                .filter_map(|m| {
                    let volume = m.get("Name").and_then(Value::as_str)?.to_string();
                    let user = VolumeUser {
                        id: id.clone(),
                        name: name.clone(),
                        running,
                        destination: m.get("Destination").and_then(Value::as_str).unwrap_or_default().to_string(),
                        read_only: m.get("RW").or_else(|| m.get("ReadWrite")).and_then(Value::as_bool) == Some(false),
                    };
                    Some((volume, user))
                })
                .collect::<Vec<_>>()
        })
        .filter(|(_, u)| !is_helper(&u.name))
        .collect()
}

/// What Remove Unused takes: anonymous volumes no container uses. A named volume holds data someone
/// chose to keep, even when nothing uses it, and the parts of Quayside's cluster stay too, so it can
/// start again. `in_use` maps each volume some container mounts to those containers.
pub fn unused<'a>(volumes: &'a [super::model::Volume], in_use: &std::collections::HashMap<String, Vec<String>>) -> Vec<&'a str> {
    volumes
        .iter()
        .filter(|v| super::origin::is_anonymous(&v.name) && !v.origin.cluster && !crate::savepoints::is_save_point(&v.name))
        .filter(|v| in_use.get(&v.name).is_none_or(Vec::is_empty))
        .map(|v| v.name.as_str())
        .collect()
}

/// Every volume some container mounts, with those containers' names, from one `inspect` of every container.
pub fn mounts_by_volume(inspect: &str) -> std::collections::HashMap<String, Vec<String>> {
    let value: Value = serde_json::from_str(inspect.trim()).unwrap_or_default();
    let items = match value {
        Value::Array(items) => items,
        other => vec![other],
    };
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for c in &items {
        let name = c.get("Name").and_then(Value::as_str).unwrap_or_default().trim_start_matches('/').to_string();
        if is_helper(&name) {
            continue;
        }
        for m in c.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
            if m.get("Type").and_then(Value::as_str) == Some("volume")
                && let Some(volume) = m.get("Name").and_then(Value::as_str)
            {
                let users = out.entry(volume.to_string()).or_default();
                if !users.contains(&name) {
                    users.push(name.clone());
                }
            }
        }
    }
    out
}

/// `du -sk` output, `1234\t/volume`, in bytes.
fn parse_du(out: &str) -> Option<u64> {
    out.lines().rev().find_map(|l| l.split_whitespace().next()?.parse::<u64>().ok()).map(|k| k * 1024)
}

/// Splits a Windows file path into its folder (mounted into the helper) and a safe file name.
fn split_host_file(path: &str) -> EngineResult<(String, String)> {
    let path = operand(path, "file")?;
    let cut = path.rfind(['\\', '/']).ok_or_else(|| EngineError::InvalidInput("Choose a file in a folder, like C:\\backups\\data.tar.".into()))?;
    let (dir, file) = (path[..cut].to_string(), path[cut + 1..].to_string());
    if file.is_empty() || file.contains(['\'', '"', '`', '$', '\\']) {
        return Err(EngineError::InvalidInput("Use a file name without quotes or $.".into()));
    }
    Ok((if dir.ends_with(':') { format!("{dir}\\") } else { dir }, file))
}

/// A volume's name, refusing anything the engine would read as a folder on the host instead
/// (`C:\Users\me`, `/etc`, `./data`), which would let a helper delete or copy host files.
pub(crate) fn volume_name(name: &str) -> EngineResult<String> {
    let name = operand(name, "volume")?;
    let mut chars = name.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric()) && chars.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if !ok {
        return Err(EngineError::InvalidInput(format!("“{name}” isn't a volume name. Volume names use letters, numbers, _ . and -.")));
    }
    Ok(name)
}

impl Backend {
    fn host_dir(&self, dir: &str) -> EngineResult<String> {
        self.engine_path(dir.to_string())
    }

    /// A small image to run helpers from, pulling one only when none is present.
    pub async fn helper_image(&self) -> EngineResult<String> {
        if let Some(found) = self.installed_helper_image().await? {
            return Ok(found);
        }
        self.run(vec!["pull".into(), HELPER_PULL.into()], ACTION_TIMEOUT).await?;
        Ok(HELPER_PULL.to_string())
    }

    /// The helper image already on the engine, if there is one. Windows containers run no Linux
    /// image, so they have none.
    pub async fn installed_helper_image(&self) -> EngineResult<Option<String>> {
        if self.kind == super::model::EngineKind::WindowsContainers {
            return Err(EngineError::Unsupported(super::windows::NO_LINUX_HELPER.into()));
        }
        Ok(installed_helper(&self.images().await?).map(str::to_string))
    }

    fn helper_run(&self, mounts: &[String], image: &str, command: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = vec!["run".into(), "--rm".into()];
        for m in mounts {
            args.extend(["--volume".into(), m.clone()]);
        }
        args.push(image.into());
        args.extend(command.iter().map(|s| s.to_string()));
        args
    }

    pub async fn volume_files(&self, volume: &str, path: &str) -> EngineResult<Vec<FileEntry>> {
        let volume = volume_name(volume)?;
        let inner = container_path(path)?;
        let image = self.helper_image().await?;
        let target = format!("/volume{}", if inner == "/" { String::new() } else { inner.clone() });
        let args = self.helper_run(&[format!("{volume}:/volume:ro")], &image, &["sh", "-c", LIST_SCRIPT, "sh", &target]);
        match self.run(args, QUERY_TIMEOUT).await {
            Ok(out) => Ok(parse_listing(&out)),
            Err(EngineError::Command { message, .. }) if message.to_lowercase().contains("can't cd") => {
                Err(EngineError::InvalidInput(format!("{inner} doesn't exist in this volume.")))
            }
            Err(e) => Err(e),
        }
    }

    /// Reads at most `limit` bytes from a file in a volume, through a read-only helper.
    pub async fn volume_read_file(&self, volume: &str, path: &str, limit: u64) -> EngineResult<Vec<u8>> {
        let volume = volume_name(volume)?;
        let inner = container_path(path)?;
        let image = self.helper_image().await?;
        let target = format!("/volume{inner}");
        let limit = super::files::preview_limit(limit);
        let count = limit.to_string();
        let args = self.helper_run(&[format!("{volume}:/volume:ro")], &image, &["head", "-c", &count, "--", &target]);
        super::files::read_preview(self, args, limit, &inner).await
    }

    /// Runs `work` against a created (never started) helper with the volume mounted, then removes it.
    async fn with_helper<F, Fut, T>(&self, volume: &str, read_only: bool, work: F) -> EngineResult<T>
    where
        F: FnOnce(String) -> Fut,
        Fut: std::future::Future<Output = EngineResult<T>>,
    {
        let image = self.helper_image().await?;
        let name = format!("{HELPER_PREFIX}{}", uuid_like());
        let mount = format!("{volume}:/volume{}", if read_only { ":ro" } else { "" });
        self.run(vec!["create".into(), "--name".into(), name.clone(), "--volume".into(), mount, image, "true".into()], ACTION_TIMEOUT).await?;
        let result = work(name.clone()).await;
        let _ = self.remove(ObjectType::Container, &name, true).await;
        result
    }

    pub async fn volume_copy_from(&self, volume: &str, path: &str, destination: &str, is_dir: bool) -> EngineResult<()> {
        let volume = volume_name(volume)?;
        let inner = container_path(path)?;
        self.with_helper(&volume, true, |helper| async move { self.copy_from(&helper, &format!("/volume{inner}"), destination, is_dir).await }).await
    }

    pub async fn volume_copy_to(&self, volume: &str, source: &str, directory: &str) -> EngineResult<()> {
        let volume = volume_name(volume)?;
        let inner = container_path(directory)?;
        self.with_helper(
            &volume,
            false,
            |helper| async move { self.copy_to(&helper, source, &format!("/volume{}", if inner == "/" { "" } else { &inner })).await },
        )
        .await
    }

    pub async fn volume_delete_file(&self, volume: &str, path: &str) -> EngineResult<()> {
        let volume = volume_name(volume)?;
        let inner = container_path(path)?;
        if inner == "/" {
            return Err(EngineError::InvalidInput("Quayside won't delete everything in a volume this way. Remove the volume instead.".into()));
        }
        let image = self.helper_image().await?;
        let target = format!("/volume{inner}");
        self.run(self.helper_run(&[format!("{volume}:/volume")], &image, &["rm", "-rf", "--", &target]), ACTION_TIMEOUT).await.map(drop)
    }

    /// The bytes a volume holds, counted with `du` through a read-only helper.
    pub async fn volume_size(&self, volume: &str) -> EngineResult<u64> {
        let volume = volume_name(volume)?;
        let image = self.helper_image().await?;
        let out = self.run(self.helper_run(&[format!("{volume}:/volume:ro")], &image, &["du", "-sk", "/volume"]), ACTION_TIMEOUT).await?;
        parse_du(&out).ok_or_else(|| EngineError::Command { message: "Quayside couldn't read the volume's size.".into(), detail: Some(out) })
    }

    pub async fn volume_users(&self, volume: &str) -> EngineResult<Vec<VolumeUser>> {
        let volume = volume_name(volume)?;
        Ok(self.inspect_all_containers().await?.map(|out| users_of(&out, &volume)).unwrap_or_default())
    }

    /// Which containers mount each volume, from one `inspect` of every container.
    pub async fn volumes_in_use(&self) -> EngineResult<std::collections::HashMap<String, Vec<String>>> {
        Ok(self.inspect_all_containers().await?.map(|out| mounts_by_volume(&out)).unwrap_or_default())
    }

    /// Each volume's users, as [`users_of`] reads them, from one listing and one `inspect` of every container.
    pub async fn volume_users_by_volume(&self) -> EngineResult<std::collections::BTreeMap<String, Vec<VolumeUser>>> {
        Ok(self.inspect_all_containers().await?.map(|out| users_by_volume(&out)).unwrap_or_default())
    }

    /// The containers that mount any of `volumes`, from one listing and one `inspect` of them all.
    pub(crate) async fn containers_using(&self, volumes: &[String]) -> EngineResult<Vec<super::model::Container>> {
        let all = self.containers().await?;
        let Some(out) = self.inspect_containers(all.iter().map(|c| c.id.clone()).collect()).await? else {
            return Ok(Vec::new());
        };
        let names: std::collections::BTreeSet<String> = volumes.iter().flat_map(|v| users_of(&out, v)).map(|u| u.name).collect();
        Ok(all.into_iter().filter(|c| names.contains(&c.name)).collect())
    }

    /// `inspect` of every container at once, or `None` when there are none.
    async fn inspect_all_containers(&self) -> EngineResult<Option<String>> {
        let ids: Vec<String> = self.containers().await?.into_iter().map(|c| c.id).collect();
        self.inspect_containers(ids).await
    }

    /// `inspect` of these containers at once, or `None` when there are none. A container removed
    /// between the listing and the inspect fails the whole call, so ids the engine says are gone
    /// are dropped and the rest asked again.
    async fn inspect_containers(&self, mut ids: Vec<String>) -> EngineResult<Option<String>> {
        for _ in 0..3 {
            if ids.is_empty() {
                return Ok(None);
            }
            let mut args: Vec<String> = if self.kind == super::model::EngineKind::Podman {
                vec!["container".into(), "inspect".into()]
            } else {
                vec!["inspect".into(), "--type".into(), "container".into()]
            };
            args.extend(ids.iter().cloned());
            match self.run(args, QUERY_TIMEOUT).await {
                Ok(out) => return Ok(Some(out)),
                Err(EngineError::Command { message, detail }) => {
                    let said = format!("{message}\n{}", detail.as_deref().unwrap_or_default());
                    let gone = |id: &String| said.contains(id.as_str()) && said.to_ascii_lowercase().contains("no such");
                    if !ids.iter().any(gone) {
                        return Err(EngineError::Command { message, detail });
                    }
                    ids.retain(|id| !gone(id));
                }
                Err(e) => return Err(e),
            }
        }
        Err(EngineError::Command { message: "Containers kept disappearing while Quayside read them. Try again.".into(), detail: None })
    }

    /// Full argument list for an export, import or clone job. Clone expects the target to exist.
    pub async fn args_volume_op(&self, op: &VolumeOp) -> EngineResult<Vec<String>> {
        match op {
            VolumeOp::Export { volume, .. } | VolumeOp::Import { volume, .. } => {
                volume_name(volume)?;
            }
            VolumeOp::Clone { volume, target } => {
                volume_name(volume)?;
                volume_name(target)?;
            }
        }
        let image = self.helper_image().await?;
        self.args_volume_op_with(op, &image)
    }

    /// [`Self::args_volume_op`] with the helper image already found.
    pub(crate) fn args_volume_op_with(&self, op: &VolumeOp, image: &str) -> EngineResult<Vec<String>> {
        let args = match op {
            VolumeOp::Export { volume, path } => {
                let volume = volume_name(volume)?;
                let (dir, file) = split_host_file(path)?;
                let archive = format!("/backup/{file}");
                self.helper_run(
                    &[format!("{volume}:/volume:ro"), format!("{}:/backup", self.host_dir(&dir)?)],
                    image,
                    &["tar", "-cvf", &archive, "-C", "/volume", "."],
                )
            }
            VolumeOp::Import { volume, path } => {
                let volume = volume_name(volume)?;
                let (dir, file) = split_host_file(path)?;
                let archive = format!("/backup/{file}");
                self.helper_run(
                    &[format!("{volume}:/volume"), format!("{}:/backup:ro", self.host_dir(&dir)?)],
                    image,
                    &["tar", "-xvf", &archive, "-C", "/volume"],
                )
            }
            VolumeOp::Clone { volume, target } => {
                let volume = volume_name(volume)?;
                let target = volume_name(target)?;
                self.helper_run(&[format!("{volume}:/from:ro"), format!("{target}:/to")], image, &["cp", "-av", "/from/.", "/to/"])
            }
        };
        Ok(self.argv(args))
    }
}

/// The first helper candidate the engine has under that tag. An untagged image (pulled by digest, or
/// left behind when its tag moved) can't be run by tag, so it doesn't count.
fn installed_helper(images: &[super::model::Image]) -> Option<&'static str> {
    let present = |r: &str| {
        images.iter().any(|i| match (i.repository.as_deref(), i.tag.as_deref()) {
            (Some(repo), Some(tag)) => image_key(&format!("{repo}:{tag}")) == image_key(r),
            _ => false,
        })
    };
    HELPER_CANDIDATES.into_iter().find(|c| present(c))
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}{:x}", nanos, std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_containers_that_mount_a_volume() {
        let inspect = r#"[{"Id":"a1","Name":"/web","State":{"Running":true},"Mounts":[{"Type":"volume","Name":"data","Destination":"/data","RW":true}]},
            {"Id":"b2","Name":"/job","State":{"Running":false},"Mounts":[{"Type":"bind","Source":"C:\\x","Destination":"/x"}]},
            {"Id":"c3","Name":"/quayside-helper-1","State":{"Running":false},"Mounts":[{"Type":"volume","Name":"data","Destination":"/volume"}]}]"#;
        let users = users_of(inspect, "data");
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].name, "web");
        assert!(users[0].running);
        assert_eq!(users[0].destination, "/data");
    }

    #[test]
    fn untagged_images_are_not_helpers() {
        let image = |repository: &str, tag: Option<&str>| super::super::model::Image {
            id: format!("sha256:{repository}"),
            repository: Some(repository.into()),
            tag: tag.map(str::to_string),
            size_bytes: None,
            created_at: None,
            containers: None,
            pin: None,
            held: None,
        };
        assert_eq!(installed_helper(&[image("busybox", None)]), None, "an untagged busybox isn't busybox:latest");
        assert_eq!(installed_helper(&[image("busybox", None), image("docker.io/library/alpine", Some("latest"))]), Some("alpine:latest"));
        assert_eq!(installed_helper(&[image("alpine", Some("3.20")), image("busybox", Some("1.37"))]), Some("busybox:1.37"));
    }

    #[test]
    fn reads_du_output() {
        assert_eq!(parse_du("2048\t/volume\n"), Some(2048 * 1024));
        assert_eq!(parse_du("du: can't open 'x'\n0\t/volume"), Some(0));
        assert_eq!(parse_du("nothing"), None);
    }

    #[test]
    fn host_files_split_safely() {
        assert_eq!(split_host_file(r"C:\backups\data.tar").unwrap(), (r"C:\backups".to_string(), "data.tar".to_string()));
        assert_eq!(split_host_file(r"D:\data.tar").unwrap(), (r"D:\".to_string(), "data.tar".to_string()));
        assert!(split_host_file(r"C:\x\a$b.tar").is_err());
        assert!(split_host_file("data.tar").is_err());
    }

    #[test]
    fn host_folders_are_not_volume_names() {
        assert_eq!(volume_name("shop_data-1.v2").unwrap(), "shop_data-1.v2");
        for bad in [r"C:\Users\me", "/etc", "./x", "../x", ".hidden", "_x", "a/b", "a:b"] {
            assert!(volume_name(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn volume_tools_refuse_host_folders() {
        let docker = Backend { kind: super::super::model::EngineKind::Docker, exe: "docker".into(), prefix: Vec::new() };
        assert!(matches!(docker.volume_delete_file("/etc", "/passwd").await, Err(EngineError::InvalidInput(_))));
        let clone = VolumeOp::Clone { volume: "data".into(), target: r"C:\Users\me".into() };
        assert!(matches!(docker.args_volume_op(&clone).await, Err(EngineError::InvalidInput(_))));
    }
}
