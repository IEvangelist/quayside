//! Where an app's data lives: every mount of a container or an app (binds, named and anonymous
//! volumes, tmpfs) as source → path in the container, with who else mounts the same source and
//! whether a host folder is really there.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use crate::{
    engine::{
        Backend, QUERY_TIMEOUT,
        compose::{self, LABEL_PROJECT, LABEL_SERVICE, MountKind},
        error::EngineResult,
        model::EngineKind,
        volumes::is_helper,
    },
    preflight::{PathFacts, is_windows_path},
    state::AppState,
};

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MountScope {
    Container { id: String },
    /// An app's containers, plus services in its compose file that haven't been created yet.
    App { name: String, file: Option<String> },
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Bind,
    Volume,
    Anonymous,
    Tmpfs,
}

/// One container (or not-yet-created service) mounting a source.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MountUser {
    pub container_id: Option<String>,
    pub container: Option<String>,
    pub project: Option<String>,
    pub service: Option<String>,
    pub running: bool,
    pub target: String,
    pub read_only: bool,
    /// Belongs to the container or app being looked at.
    pub in_scope: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HostPath {
    pub exists: bool,
    pub is_dir: bool,
    pub empty: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MountSource {
    /// Stable across refreshes.
    pub key: String,
    pub kind: SourceKind,
    /// The host path or the volume's name; none for tmpfs.
    pub source: Option<String>,
    /// For bind sources on this PC, what's there.
    pub host: Option<HostPath>,
    pub users: Vec<MountUser>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MountsView {
    pub sources: Vec<MountSource>,
}

/// A mount as one container has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mounted {
    pub kind: SourceKind,
    pub source: Option<String>,
    pub user: MountUser,
}

fn is_anonymous(name: &str) -> bool {
    name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// Every mount of every container in a multi-container inspect, in Docker's, Podman's or WSL
/// Containers' shape. Tmpfs mounts come from `Mounts` or `HostConfig.Tmpfs`, whichever has them.
pub fn from_inspect(json: &str) -> Vec<Mounted> {
    let items = match serde_json::from_str::<Value>(json.trim()) {
        Ok(Value::Array(items)) => items,
        Ok(other) => vec![other],
        Err(_) => Vec::new(),
    };
    let mut out = Vec::new();
    for c in &items {
        let name = c.get("Name").and_then(Value::as_str).unwrap_or_default().trim_start_matches('/').to_string();
        if is_helper(&name) {
            continue;
        }
        let label = |key: &str| c.pointer("/Config/Labels").and_then(|l| l.get(key)).and_then(Value::as_str).map(str::to_string);
        let user = |target: &str, read_only: bool| MountUser {
            container_id: c.get("Id").and_then(Value::as_str).map(str::to_string),
            container: Some(name.clone()),
            project: label(LABEL_PROJECT),
            service: label(LABEL_SERVICE),
            running: c.pointer("/State/Running").and_then(Value::as_bool).unwrap_or(false),
            target: target.to_string(),
            read_only,
            in_scope: false,
        };
        let start = out.len();
        for m in c.get("Mounts").and_then(Value::as_array).into_iter().flatten() {
            let text = |key: &str| m.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            let Some(target) = text("Destination") else { continue };
            let read_only = m.get("RW").or_else(|| m.get("ReadWrite")).and_then(Value::as_bool) == Some(false);
            let (kind, source) = match text("Type").as_deref() {
                Some("bind") => (SourceKind::Bind, text("Source")),
                Some("tmpfs") => (SourceKind::Tmpfs, None),
                _ => match text("Name") {
                    Some(n) if is_anonymous(&n) => (SourceKind::Anonymous, Some(n)),
                    Some(n) => (SourceKind::Volume, Some(n)),
                    None => (SourceKind::Anonymous, None),
                },
            };
            out.push(Mounted { kind, source, user: user(&target, read_only) });
        }
        for (target, options) in c.pointer("/HostConfig/Tmpfs").and_then(Value::as_object).into_iter().flatten() {
            if !out[start..].iter().any(|m| m.user.target == *target) {
                let read_only = options.as_str().is_some_and(|o| o.split(',').any(|x| x == "ro"));
                out.push(Mounted { kind: SourceKind::Tmpfs, source: None, user: user(target, read_only) });
            }
        }
    }
    out
}

/// The identity two mounts share when they're the same data: a host path (case-insensitive on
/// Windows) or a volume name. Tmpfs and anonymous volumes belong to one container each.
fn source_key(m: &Mounted) -> String {
    let owner = m.user.container.as_deref().or(m.user.service.as_deref()).unwrap_or_default();
    match (m.kind, &m.source) {
        (SourceKind::Bind, Some(path)) => {
            let path = path.trim_end_matches(['\\', '/']);
            format!("bind:{}", if is_windows_path(path) { path.replace('/', "\\").to_lowercase() } else { path.to_string() })
        }
        (SourceKind::Volume | SourceKind::Anonymous, Some(name)) => format!("volume:{name}"),
        (kind, _) => format!("{kind:?}:{owner}:{}", m.user.target).to_lowercase(),
    }
}

/// Groups mounts by source: every source something in scope mounts, with every user of it
/// (in scope or not). Sources run bind, named volume, anonymous, tmpfs, then by name.
pub fn aggregate(all: &[Mounted], in_scope: impl Fn(&MountUser) -> bool, host: impl Fn(&str) -> Option<PathFacts>) -> Vec<MountSource> {
    let mut sources: Vec<MountSource> = Vec::new();
    for m in all.iter().filter(|m| in_scope(&m.user)) {
        let key = source_key(m);
        if sources.iter().any(|s| s.key == key) {
            continue;
        }
        let mut users: Vec<MountUser> = all
            .iter()
            .filter(|o| source_key(o) == key)
            .map(|o| MountUser { in_scope: in_scope(&o.user), ..o.user.clone() })
            .collect();
        users.sort_by(|a, b| b.in_scope.cmp(&a.in_scope).then(a.container.cmp(&b.container)).then(a.service.cmp(&b.service)));
        users.dedup();
        let host = match (m.kind, &m.source) {
            (SourceKind::Bind, Some(path)) => host(path).map(|f| HostPath { exists: f.exists, is_dir: f.is_dir, empty: f.empty }),
            _ => None,
        };
        sources.push(MountSource { key, kind: m.kind, source: m.source.clone(), host, users });
    }
    let rank = |k: SourceKind| match k {
        SourceKind::Bind => 0,
        SourceKind::Volume => 1,
        SourceKind::Anonymous => 2,
        SourceKind::Tmpfs => 3,
    };
    sources.sort_by(|a, b| rank(a.kind).cmp(&rank(b.kind)).then(a.source.cmp(&b.source)).then(a.key.cmp(&b.key)));
    sources
}

/// Mounts of services in a compose file that have no container yet, so a stopped app still shows
/// where its data will live.
pub fn declared(project: &compose::Project, created: &[String]) -> Vec<Mounted> {
    let mut out = Vec::new();
    for s in project.services.iter().filter(|s| !created.contains(&s.name)) {
        for m in &s.mounts {
            let (kind, source) = match (m.kind, &m.source) {
                (MountKind::Bind, source) => (SourceKind::Bind, source.clone()),
                (MountKind::Tmpfs, _) => (SourceKind::Tmpfs, None),
                (MountKind::Volume, Some(key)) => (SourceKind::Volume, Some(project.volume(key).map(|v| v.name.clone()).unwrap_or_else(|| key.clone()))),
                (MountKind::Volume, None) => (SourceKind::Anonymous, None),
            };
            out.push(Mounted {
                kind,
                source,
                user: MountUser {
                    container_id: None,
                    container: None,
                    project: Some(project.name.clone()),
                    service: Some(s.name.clone()),
                    running: false,
                    target: m.target.clone(),
                    read_only: m.read_only,
                    in_scope: false,
                },
            });
        }
    }
    out
}

/// Whether Quayside may open `path` on this PC. A network path (`\\host\share`, `//host/share`,
/// `\\?\UNC\…`) is never touched just because a compose file or container label names it: opening
/// one makes Windows sign in to that host, handing it the user's credentials. WSL's own shares and
/// `\\?\C:\`-style local paths are fine.
pub(crate) fn may_touch(path: &str) -> bool {
    let sep = |c: u8| c == b'\\' || c == b'/';
    let bytes = path.as_bytes();
    // `\??\…` is Windows' own namespace, where `\??\UNC\host\share` is a network path.
    if bytes.len() >= 3 && sep(bytes[0]) && bytes[1] == b'?' && bytes[2] == b'?' {
        return false;
    }
    if !(bytes.len() >= 2 && sep(bytes[0]) && sep(bytes[1])) {
        return true;
    }
    let rest = path[2..].to_ascii_lowercase();
    let under = |root: &str| rest.strip_prefix(root).is_some_and(|r| r.as_bytes().first().is_some_and(|&c| sep(c)));
    if under("wsl$") || under("wsl.localhost") {
        return true;
    }
    // `\\?\C:\…` and `\\.\C:\…`: a drive letter right after the prefix, with no `..` to climb out of
    // it (Windows reads `\\.\C:\..\UNC\host\share` as a network path).
    let local = rest.as_bytes();
    local.len() >= 5
        && (local[0] == b'?' || local[0] == b'.')
        && sep(local[1])
        && local[2].is_ascii_alphabetic()
        && local[3] == b':'
        && sep(local[4])
        && !rest.split(['\\', '/']).any(|part| part == "..")
}

fn host_facts(path: &str) -> Option<PathFacts> {
    if !Path::new(path).is_absolute() || !may_touch(path) {
        return None;
    }
    Some(match std::fs::metadata(path) {
        Ok(meta) => PathFacts { exists: true, is_dir: meta.is_dir(), empty: meta.is_dir() && std::fs::read_dir(path).map(|mut d| d.next().is_none()).unwrap_or(false) },
        Err(_) => PathFacts::default(),
    })
}

pub async fn view(backend: &Backend, scope: &MountScope) -> EngineResult<MountsView> {
    let containers = backend.containers().await?;
    let ids: Vec<String> = containers.iter().filter(|c| !is_helper(&c.name)).map(|c| c.id.clone()).collect();
    let mut all = if ids.is_empty() {
        Vec::new()
    } else {
        let mut args: Vec<String> = if backend.kind == EngineKind::Podman { vec!["container".into(), "inspect".into()] } else { vec!["inspect".into(), "--type".into(), "container".into()] };
        args.extend(ids);
        from_inspect(&backend.run(args, QUERY_TIMEOUT).await?)
    };
    for m in all.iter_mut().filter(|m| m.kind == SourceKind::Bind) {
        m.source = m.source.as_deref().map(|s| backend.host_path_of(s));
    }
    let sources = match scope {
        MountScope::Container { id } => aggregate(&all, |u| u.container_id.as_deref().is_some_and(|c| c == id || c.starts_with(id.as_str())), host_facts),
        MountScope::App { name, file } => {
            if let Some(project) = file.as_deref().filter(|f| may_touch(f)).and_then(|f| compose::load(Path::new(f)).ok()) {
                let created: Vec<String> = containers.iter().filter(|c| c.compose_project.as_deref() == Some(name)).filter_map(|c| c.compose_service.clone()).collect();
                all.extend(declared(&project, &created));
            }
            aggregate(&all, |u| u.project.as_deref() == Some(name), host_facts)
        }
    };
    Ok(MountsView { sources })
}

/// Every mount of a container or an app, grouped by source, with who else uses each.
#[crate::telemetry::command]
pub async fn mounts_view(state: State<'_, AppState>, engine: EngineKind, scope: MountScope) -> EngineResult<MountsView> {
    let backend = state.backend_for(engine)?;
    view(&backend, &scope).await
}

/// How much a named volume holds, counted on request because it means reading every file.
#[crate::telemetry::command]
pub async fn volume_size(state: State<'_, AppState>, engine: EngineKind, name: String) -> EngineResult<u64> {
    let backend = state.backend_for(engine)?;
    backend.volume_size(&name).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_paths_are_never_touched() {
        for path in [r"\\attacker\share\x.yml", "//attacker/share", r"\\?\UNC\attacker\share", r"\\.\UNC\host\s", r"\/host\s", r"\\wsl$evil\x"] {
            assert!(!may_touch(path), "{path}");
        }
        // Ways round the `\\` check that Windows still sends to a share.
        for path in
            [r"\??\UNC\attacker\share\x", "/??/UNC/attacker/share", r"\\.\C:\..\UNC\attacker\share", "//./c:/../UNC/attacker/s", r"\\?\C:\x\..\..\UNC\h\s"]
        {
            assert!(!may_touch(path), "{path}");
        }
        for path in [r"C:\shop\compose.yml", "/home/me/app", r"\\wsl$\Ubuntu\home", r"\\WSL.localhost\Ubuntu\x", r"\\?\C:\long\path", "relative/x"] {
            assert!(may_touch(path), "{path}");
        }
    }

    const INSPECT: &str = r#"[
      {"Id":"aaa","Name":"/shop-db-1","State":{"Running":true},"Config":{"Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"db"}},
       "Mounts":[{"Type":"volume","Name":"shop_pgdata","Destination":"/var/lib/postgresql/data","RW":true},
                 {"Type":"bind","Source":"C:\\shop\\init","Destination":"/docker-entrypoint-initdb.d","RW":false}]},
      {"Id":"bbb","Name":"/shop-backup-1","State":{"Running":false},"Config":{"Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"backup"}},
       "Mounts":[{"Type":"volume","Name":"shop_pgdata","Destination":"/data","ReadWrite":false},
                 {"Type":"volume","Name":"792a9e74d30ed4da0879e69aa10edfa16e910152df3d0d65df899d81de4468f4","Destination":"/cache","ReadWrite":true},
                 {"Type":"tmpfs","Destination":"/scratch","ReadWrite":true}]},
      {"Id":"ccc","Name":"/adhoc","State":{"Running":true},"Config":{"Labels":{}},
       "Mounts":[{"Type":"bind","Source":"c:/Shop/Init/","Destination":"/seed","RW":true},{"Type":"volume","Name":"shop_pgdata","Destination":"/peek","RW":false}],
       "HostConfig":{"Tmpfs":{"/run":"rw,size=64m","/tmp":"ro"}}},
      {"Id":"ddd","Name":"/quayside-helper-1","Mounts":[{"Type":"volume","Name":"shop_pgdata","Destination":"/volume"}]}
    ]"#;

    #[test]
    fn reads_every_kind_of_mount() {
        let all = from_inspect(INSPECT);
        assert_eq!(all.len(), 9);
        assert_eq!((all[2].kind, all[2].user.read_only), (SourceKind::Volume, true));
        assert_eq!(all[3].kind, SourceKind::Anonymous);
        assert_eq!(all[4].kind, SourceKind::Tmpfs);
        let tmpfs: Vec<(&str, bool)> = all.iter().filter(|m| m.user.container.as_deref() == Some("adhoc") && m.kind == SourceKind::Tmpfs).map(|m| (m.user.target.as_str(), m.user.read_only)).collect();
        assert_eq!(tmpfs, [("/run", false), ("/tmp", true)]);
        assert!(all.iter().all(|m| m.user.container.as_deref() != Some("quayside-helper-1")));
    }

    #[test]
    fn groups_by_source_and_finds_other_users() {
        let all = from_inspect(INSPECT);
        let host = |p: &str| (p == r"C:\shop\init").then_some(PathFacts { exists: true, is_dir: true, empty: true });
        let app = aggregate(&all, |u| u.project.as_deref() == Some("shop"), host);
        let kinds: Vec<SourceKind> = app.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [SourceKind::Bind, SourceKind::Volume, SourceKind::Anonymous, SourceKind::Tmpfs]);
        // The same folder written two ways is one source, and the ad hoc container shows up as an outside user.
        let bind = &app[0];
        assert_eq!(bind.users.iter().map(|u| (u.container.as_deref().unwrap(), u.in_scope)).collect::<Vec<_>>(), [("shop-db-1", true), ("adhoc", false)]);
        assert_eq!(bind.host, Some(HostPath { exists: true, is_dir: true, empty: true }));
        let volume = &app[1];
        assert_eq!(volume.source.as_deref(), Some("shop_pgdata"));
        assert_eq!(volume.users.len(), 3);
        assert_eq!(volume.users.iter().filter(|u| u.in_scope).count(), 2);

        let one = aggregate(&all, |u| u.container_id.as_deref() == Some("ccc"), |_| None);
        assert_eq!(one.len(), 4);
        assert_eq!(one.iter().find(|s| s.kind == SourceKind::Volume).unwrap().users.len(), 3);
    }

    #[test]
    fn services_not_created_yet_show_their_mounts() {
        let p = compose::parse(
            "name: shop\nservices:\n  db:\n    image: postgres\n    volumes: [\"pgdata:/var/lib/postgresql/data\"]\n  web:\n    image: nginx\n    volumes: [\"./site:/usr/share/nginx/html:ro\", \"/cache\"]\nvolumes:\n  pgdata: {}\n",
            Path::new(&crate::engine::native(r"C:\shop\compose.yaml")),
            Path::new(&crate::engine::native(r"C:\shop")),
            &Default::default(),
        )
        .unwrap();
        let mut all = from_inspect(INSPECT);
        all.extend(declared(&p, &["db".to_string()]));
        let app = aggregate(&all, |u| u.project.as_deref() == Some("shop"), |_| None);
        let site = app.iter().find(|s| s.source.as_deref() == Some(crate::engine::native(r"C:\shop\site").as_str())).unwrap();
        assert_eq!((site.users[0].service.as_deref(), site.users[0].container.as_deref(), site.users[0].read_only), (Some("web"), None, true));
        assert!(app.iter().any(|s| s.kind == SourceKind::Anonymous && s.users[0].target == "/cache"));
    }
}
