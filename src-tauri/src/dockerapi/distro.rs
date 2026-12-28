//! Bind mounts from a Docker client in a WSL distro, which reaches Quayside through the distro's
//! relay and `quayside wsl-bridge` (`proxy::Conn::origin`). Its folders are paths in that distro,
//! which the engine can't see as they are:
//!
//! - WSL Containers mounts them through Windows, as `\\wsl.localhost\<distro>\<path>`.
//! - An engine in WSL's own VM sees them once the distro shares each one under `/mnt/wsl`, which
//!   every WSL 2 distro shares (`distros::folders`): Docker Engine in another distro at that path,
//!   Docker Desktop at `/run/desktop/mnt/host/wsl`.
//! - Docker Engine in the client's own distro sees them already.
//!
//! Folders on a Windows drive (`/mnt/c/…`) become Windows paths, which every engine mounts, and the
//! relay's socket becomes the engine's, for containers that drive Docker, like Testcontainers' Ryuk.

use std::sync::Mutex;

use http::{Method, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Handler, Target,
    proxy::{self, Body, Conn},
    translate::split_bind,
};
use crate::{
    distros::folders::{self, Folder},
    engine::model::EngineKind,
    locks::LockExt,
};

/// On a container created with shared folders, so a start shares them again after WSL restarted,
/// which ends every share.
pub const LABEL: &str = "dev.quayside.wsl-folders";

/// The relay's socket in a distro, which a container that drives Docker mounts.
const RELAY_SOCKET: &str = "/.quayside/docker.sock";
/// The engine's own socket, as containers mount it.
const ENGINE_SOCKETS: [&str; 2] = ["/var/run/docker.sock", "/run/docker.sock"];
/// Where shared folders are, as Docker Desktop's engine sees `/mnt/wsl`.
const IN_DOCKER_DESKTOP: &str = "/run/desktop/mnt/host/wsl/quayside/mounts";

/// How an engine reaches a distro's folders.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// The distro is the engine's own.
    Same,
    /// Through Windows, as `\\wsl.localhost\<distro>\<path>`.
    Windows,
    /// Shared under `distros::folders::ROOT`, which the engine sees at this folder.
    Shared(&'static str),
    /// It can't, and why.
    Unreachable(String),
}

/// The container's shared folders, in `LABEL`.
#[derive(Debug, Serialize, Deserialize)]
struct Shares {
    distro: String,
    folders: Vec<Folder>,
}

/// `/mnt/c/src` as `C:\src`: a folder on a Windows drive, as WSL mounts them.
fn windows_drive(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/mnt/")?;
    let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let letter = drive.chars().next().filter(|c| c.is_ascii_alphabetic() && drive.len() == 1)?;
    Some(format!(r"{}:\{}", letter.to_ascii_uppercase(), tail.replace('/', r"\")))
}

/// One bind source from the distro, as the engine mounts it; `None` leaves it as it is.
fn map(source: &str, create: bool, distro: &str, reach: &Reach, shares: &mut Vec<Folder>) -> Result<Option<String>, String> {
    if !source.starts_with('/') {
        return Ok(None);
    }
    if source.ends_with(RELAY_SOCKET) {
        return Ok(Some(ENGINE_SOCKETS[0].to_string()));
    }
    if ENGINE_SOCKETS.contains(&source) || *reach == Reach::Same {
        return Ok(None);
    }
    if let Some(windows) = windows_drive(source) {
        return Ok(Some(windows));
    }
    match reach {
        Reach::Same => Ok(None),
        Reach::Windows => Ok(Some(format!(r"\\wsl.localhost\{distro}{}", source.replace('/', r"\")))),
        Reach::Shared(at) => {
            let folder = Folder::new(source, create);
            let path = format!("{at}/{}/{}", folders::dir_name(distro), folder.id);
            match shares.iter_mut().find(|f| f.id == folder.id) {
                // A `-v`, which makes a missing folder, wins over a `--mount` of the same one.
                Some(known) => known.create |= create,
                None => shares.push(folder),
            }
            Ok(Some(path))
        }
        Reach::Unreachable(why) => Err(why.clone()),
    }
}

/// Rewrites a create's bind sources from a client in `distro` for an engine that reaches the
/// distro's folders as `reach` says, and returns the folders to share first, which the container
/// also lists in `LABEL`.
pub fn translate(body: &mut Value, distro: &str, reach: &Reach) -> Result<Vec<Folder>, String> {
    let mut shares = Vec::new();
    if let Some(binds) = body.pointer_mut("/HostConfig/Binds").and_then(Value::as_array_mut) {
        for bind in binds.iter_mut() {
            let Some((src, dst, opts)) = bind.as_str().and_then(split_bind) else { continue };
            if let Some(to) = map(&src, true, distro, reach, &mut shares)? {
                let opts = if opts.is_empty() { String::new() } else { format!(":{opts}") };
                *bind = Value::String(format!("{to}:{dst}{opts}"));
            }
        }
    }
    if let Some(mounts) = body.pointer_mut("/HostConfig/Mounts").and_then(Value::as_array_mut) {
        for mount in mounts.iter_mut().filter(|m| m.get("Type").and_then(Value::as_str) == Some("bind")) {
            let Some(src) = mount.get("Source").and_then(Value::as_str).map(str::to_string) else { continue };
            let create = mount.pointer("/BindOptions/CreateMountpoint").and_then(Value::as_bool).unwrap_or(false);
            if let Some(to) = map(&src, create, distro, reach, &mut shares)? {
                mount["Source"] = Value::String(to);
            }
        }
    }
    if !shares.is_empty() {
        let label = serde_json::to_string(&Shares { distro: distro.to_string(), folders: shares.clone() }).unwrap_or_default();
        match body.get_mut("Labels").and_then(Value::as_object_mut) {
            Some(labels) => {
                labels.insert(LABEL.into(), Value::String(label));
            }
            None => body["Labels"] = json!({ LABEL: label }),
        }
    }
    Ok(shares)
}

/// Whether the engine is Docker Desktop's, asked once for each engine selection.
static DESKTOP: Mutex<Option<(u64, bool)>> = Mutex::new(None);

async fn docker_desktop(conn: &Conn, target: &Target) -> bool {
    if let Some((generation, desktop)) = *DESKTOP.lock_safe()
        && generation == target.generation
    {
        return desktop;
    }
    let info = conn.call(Method::GET, "/info", None).await.ok().filter(|(status, _)| status.is_success()).map(|(_, info)| info);
    let desktop = info.is_some_and(|info| info["OperatingSystem"].as_str().is_some_and(|os| os.contains("Docker Desktop")));
    *DESKTOP.lock_safe() = Some((target.generation, desktop));
    desktop
}

async fn reach(conn: &Conn, target: &Target, distro: &str) -> Reach {
    match target.handler {
        Handler::Wslc => Reach::Windows,
        Handler::DockerInWsl if target.cli.wsl_distro().is_some_and(|own| own.eq_ignore_ascii_case(distro)) => Reach::Same,
        Handler::DockerInWsl => Reach::Shared(folders::ROOT),
        Handler::Pass if target.kind == EngineKind::Docker && docker_desktop(conn, target).await => Reach::Shared(IN_DOCKER_DESKTOP),
        _ => Reach::Unreachable(format!(
            "Quayside can't mount folders from {distro} into containers on {}. Use a named volume, or a folder on a Windows drive, such as one under /mnt/c.",
            target.kind.display_name()
        )),
    }
}

/// Makes a create from a client in a WSL distro mount the distro's folders, sharing them with the
/// engine first where it needs that. `Err` is the answer to send back.
pub async fn apply(conn: &Conn, body: &mut Value) -> Result<(), Response<Body>> {
    let (Some(distro), Ok(target)) = (conn.origin.as_deref(), conn.target.as_ref()) else { return Ok(()) };
    let reach = reach(conn, target, distro).await;
    let shares = translate(body, distro, &reach).map_err(|message| proxy::error(StatusCode::BAD_REQUEST, message))?;
    if !shares.is_empty() {
        folders::share(distro, &shares).await.map_err(|message| proxy::error(StatusCode::BAD_REQUEST, message))?;
    }
    Ok(())
}

/// Shares a container's folders again before it starts. Containers without any are left alone.
pub async fn reshare(conn: &Conn, id: &str) {
    let Ok((status, info)) = conn.call(Method::GET, &format!("/containers/{id}/json"), None).await else { return };
    let Some(shares) = status.is_success().then(|| info.pointer("/Config/Labels").and_then(|l| l.get(LABEL)).and_then(Value::as_str)).flatten() else { return };
    let Ok(shares) = serde_json::from_str::<Shares>(shares) else { return };
    if let Err(message) = folders::share(&shares.distro, &shares.folders).await {
        crate::telemetry::warn("Docker API · WSL folders", &shares.distro, &message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create() -> Value {
        json!({
            "Image": "nginx",
            "Labels": {"com.docker.compose.project": "shop"},
            "HostConfig": {
                "Binds": [
                    "/home/dev/shop/web:/usr/share/nginx/html:ro",
                    "/mnt/c/Users/dev/notes:/notes",
                    "cache:/cache",
                    "/var/run/docker.sock:/var/run/docker.sock",
                    "/home/dev/.quayside/docker.sock:/sock"
                ],
                "Mounts": [
                    {"Type": "bind", "Source": "/home/dev/shop/conf", "Target": "/etc/nginx/conf.d"},
                    {"Type": "volume", "Source": "data", "Target": "/data"}
                ]
            }
        })
    }

    #[test]
    fn wsl_containers_mounts_the_distros_folders_through_windows() {
        let mut body = create();
        let shares = translate(&mut body, "Ubuntu-24.04", &Reach::Windows).unwrap();
        assert!(shares.is_empty(), "nothing to share");
        assert_eq!(
            body["HostConfig"]["Binds"],
            json!([
                r"\\wsl.localhost\Ubuntu-24.04\home\dev\shop\web:/usr/share/nginx/html:ro",
                r"C:\Users\dev\notes:/notes",
                "cache:/cache",
                "/var/run/docker.sock:/var/run/docker.sock",
                "/var/run/docker.sock:/sock"
            ])
        );
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], r"\\wsl.localhost\Ubuntu-24.04\home\dev\shop\conf");
        assert_eq!(body["HostConfig"]["Mounts"][1]["Source"], "data");
        assert_eq!(body["Labels"], json!({"com.docker.compose.project": "shop"}));
    }

    #[test]
    fn engines_in_wsls_vm_mount_folders_the_distro_shares() {
        let mut body = create();
        let shares = translate(&mut body, "Ubuntu-24.04", &Reach::Shared(IN_DOCKER_DESKTOP)).unwrap();
        let (web, conf) = (Folder::new("/home/dev/shop/web", true), Folder::new("/home/dev/shop/conf", false));
        assert_eq!(shares, [web.clone(), conf.clone()]);
        let binds = body["HostConfig"]["Binds"].as_array().unwrap();
        assert_eq!(binds[0], format!("/run/desktop/mnt/host/wsl/quayside/mounts/Ubuntu-24.04/{}:/usr/share/nginx/html:ro", web.id));
        assert_eq!(binds[1], r"C:\Users\dev\notes:/notes", "Windows drives stay the engine's own");
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], format!("/run/desktop/mnt/host/wsl/quayside/mounts/Ubuntu-24.04/{}", conf.id));
        let label: Shares = serde_json::from_str(body["Labels"][LABEL].as_str().unwrap()).unwrap();
        assert_eq!((label.distro.as_str(), label.folders), ("Ubuntu-24.04", vec![web, conf]));
        assert_eq!(body["Labels"]["com.docker.compose.project"], "shop");

        let mut other = json!({"HostConfig": {"Binds": ["/srv/app:/app"]}});
        translate(&mut other, "Debian", &Reach::Shared(folders::ROOT)).unwrap();
        assert_eq!(other["HostConfig"]["Binds"][0], format!("/mnt/wsl/quayside/mounts/Debian/{}:/app", Folder::new("/srv/app", true).id));
        assert!(other["Labels"][LABEL].is_string(), "a create without labels gets them");
    }

    #[test]
    fn the_engines_own_distro_keeps_its_paths() {
        let mut body = create();
        assert!(translate(&mut body, "Ubuntu-24.04", &Reach::Same).unwrap().is_empty());
        let binds = body["HostConfig"]["Binds"].as_array().unwrap();
        assert_eq!(binds[0], "/home/dev/shop/web:/usr/share/nginx/html:ro");
        assert_eq!(binds[1], "/mnt/c/Users/dev/notes:/notes");
        assert_eq!(binds[4], "/var/run/docker.sock:/sock", "the relay's socket is still the engine's");
    }

    #[test]
    fn an_engine_that_cant_reach_the_distro_says_so_rather_than_mount_an_empty_folder() {
        let why = "Quayside can't mount folders from Ubuntu-24.04 into containers on Podman.";
        assert_eq!(translate(&mut create(), "Ubuntu-24.04", &Reach::Unreachable(why.into())), Err(why.to_string()));
        let mut windows_only = json!({"HostConfig": {"Binds": ["/mnt/d/data:/data", "cache:/cache"]}});
        assert!(translate(&mut windows_only, "Ubuntu-24.04", &Reach::Unreachable(why.into())).is_ok());
        assert_eq!(windows_only["HostConfig"]["Binds"], json!([r"D:\data:/data", "cache:/cache"]));
    }

    #[test]
    fn reads_windows_drives() {
        assert_eq!(windows_drive("/mnt/c").as_deref(), Some(r"C:\"));
        assert_eq!(windows_drive("/mnt/e/src/app").as_deref(), Some(r"E:\src\app"));
        assert_eq!(windows_drive("/mnt/wsl/x"), None);
        assert_eq!(windows_drive("/home/dev"), None);
    }
}
