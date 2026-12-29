//! Dev mode: an extension installed from a folder is served from that folder, and Quayside reads it
//! again when it changes. Its frames load the new files. A manifest that now asks for more than the
//! extension was granted waits for the user's review, and one with problems lists them, while the
//! extension keeps what it had. Folders are watched only while the flag is on.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::Duration,
};

use notify::Watcher;
use serde_json::json;
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc::UnboundedSender;

use super::{
    EVENT_RELOAD, install,
    manifest::Problem,
    now_ms,
    registry::{self, Source},
};

/// Saves come in bursts (an editor's temporary files, a build writing many); one read follows them.
const SETTLE: Duration = Duration::from_millis(150);

/// Folders to watch now: enabled extensions installed from a folder, while the flag is on.
fn wanted(data_dir: &Path) -> BTreeMap<String, PathBuf> {
    if !super::enabled() {
        return BTreeMap::new();
    }
    registry::read(data_dir)
        .extensions
        .iter()
        .filter(|e| e.enabled)
        .filter_map(|e| match &e.source {
            Source::Folder { path } => Some((e.id().to_string(), PathBuf::from(path))),
            Source::Image { .. } => None,
        })
        .collect()
}

/// A path a dev folder's tools write to all the time, which isn't the extension's own.
fn ignored(path: &Path) -> bool {
    path.components().any(|c| matches!(c.as_os_str().to_str(), Some(".git" | "node_modules")))
}

fn watch(id: &str, folder: &Path, tx: UnboundedSender<String>) -> notify::Result<notify::RecommendedWatcher> {
    let id = id.to_string();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        if let Ok(event) = result
            && !matches!(event.kind, notify::EventKind::Access(_))
            && event.paths.iter().any(|p| !ignored(p))
        {
            let _ = tx.send(id.clone());
        }
    })?;
    watcher.watch(folder, notify::RecursiveMode::Recursive)?;
    Ok(watcher)
}

pub fn init(app: &AppHandle, data_dir: &Path) {
    let app = app.clone();
    let data_dir = data_dir.to_path_buf();
    let mut flags = crate::features::subscribe();
    let mut installs = registry::subscribe();
    tauri::async_runtime::spawn(async move {
        let mut watchers: HashMap<String, (PathBuf, notify::RecommendedWatcher)> = HashMap::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        loop {
            let folders = wanted(&data_dir);
            watchers.retain(|id, (path, _)| folders.get(id) == Some(path));
            for (id, path) in folders {
                if watchers.contains_key(&id) {
                    continue;
                }
                match watch(&id, &path, tx.clone()) {
                    Ok(watcher) => {
                        watchers.insert(id, (path, watcher));
                    }
                    Err(e) => crate::telemetry::warn("extension.watch", path.display(), &format!("Quayside can't watch {}: {e}", path.display())),
                }
            }
            tokio::select! {
                changed = flags.changed() => if changed.is_err() { return },
                changed = installs.changed() => if changed.is_err() { return },
                Some(first) = rx.recv() => {
                    let mut ids = BTreeSet::from([first]);
                    let settle = tokio::time::sleep(SETTLE);
                    tokio::pin!(settle);
                    loop {
                        tokio::select! {
                            () = &mut settle => break,
                            Some(more) = rx.recv() => { ids.insert(more); }
                        }
                    }
                    for id in ids {
                        let (dir, read) = (data_dir.clone(), id.clone());
                        let _ = tokio::task::spawn_blocking(move || reread(&dir, &read)).await;
                        reloaded(&app, &id);
                    }
                }
            }
        }
    });
}

/// Tells the window a dev folder changed: its frames load the files again.
pub fn reloaded(app: &AppHandle, id: &str) {
    let _ = app.emit(EVENT_RELOAD, json!({ "id": id }));
    super::tell(app);
}

/// Reads a dev folder's manifest again. Problems are kept for the window to show. A manifest within
/// what the extension was granted applies at once, and one that drops a permission drops it from
/// the grant too; one that asks for more waits for review.
pub fn reread(data_dir: &Path, id: &str) {
    let Some(ext) = registry::find(data_dir, id) else { return };
    let Source::Folder { path } = &ext.source else { return };
    let manifest = match install::read_folder(Path::new(path)) {
        Ok(m) if m.id != id => Err(vec![Problem {
            path: "id".into(),
            message: format!("The folder's id is now {}, but Quayside installed it as {id}. Change it back, or install the folder again.", m.id),
        }]),
        other => other,
    };
    let manifest = match manifest {
        Ok(m) => m,
        Err(problems) => {
            if registry::set_problems(id, problems) {
                registry::changed();
            }
            return;
        }
    };
    let cleared = registry::set_problems(id, Vec::new());
    let more = ext.more(&manifest);
    let (apply, pending) = if more.is_empty() { (ext.manifest != manifest, None) } else { (false, Some(manifest.clone())) };
    if !apply && ext.pending == pending {
        if cleared {
            registry::changed();
        }
        return;
    }
    let result = registry::change(data_dir, |r| {
        if let Some(e) = r.get_mut(id) {
            if apply {
                e.granted.retain(|g| manifest.permissions.contains(g));
                e.manifest = manifest;
                e.updated_ms = now_ms();
            }
            e.pending = pending;
        }
        Ok(())
    });
    if let Err(e) = result {
        crate::telemetry::warn("extension.reload", id, &e.to_string());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::extensions::quayside::registry::Installed;

    fn manifest(id: &str, version: &str, permissions: &[&str]) -> Value {
        json!({ "manifestVersion": 1, "id": id, "name": "Dev", "version": version, "publisher": "Quayside tests", "ui": { "entry": "index.html" }, "permissions": permissions })
    }

    /// A data folder with an extension installed from a folder. Each test uses its own id, since
    /// problems are kept by id.
    fn setup(name: &str, id: &str) -> (PathBuf, PathBuf) {
        let data = std::env::temp_dir().join(format!("quayside-qext-dev-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let folder = data.join("dev");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("index.html"), "x").unwrap();
        std::fs::write(folder.join(super::super::manifest::FILE), manifest(id, "1.0.0", &["containers:read", "logs:read"]).to_string()).unwrap();
        let installed = Installed {
            manifest: install::read_folder(&folder).unwrap(),
            source: Source::Folder { path: folder.display().to_string() },
            granted: vec!["containers:read".into(), "logs:read".into()],
            enabled: true,
            installed_ms: 1,
            updated_ms: 1,
            pending: None,
        };
        registry::put(&data, installed);
        (data, folder)
    }

    fn write(folder: &Path, value: Value) {
        std::fs::write(folder.join(super::super::manifest::FILE), value.to_string()).unwrap();
    }

    #[test]
    fn a_change_within_the_grant_applies_and_one_asking_for_more_waits() {
        let id = "dev-grant";
        let (data, folder) = setup("grant", id);
        write(&folder, manifest(id, "1.0.1", &["containers:read"]));
        reread(&data, id);
        let e = registry::find(&data, id).unwrap();
        assert_eq!((e.manifest.version.as_str(), e.granted.clone()), ("1.0.1", vec!["containers:read".to_string()]), "a dropped permission leaves the grant");

        write(&folder, manifest(id, "1.1.0", &["containers:read", "containers:act"]));
        reread(&data, id);
        let e = registry::find(&data, id).unwrap();
        assert_eq!(e.manifest.version, "1.0.1", "it keeps what it had");
        assert_eq!(e.pending.as_ref().map(|p| p.version.as_str()), Some("1.1.0"));
        assert_eq!(e.more(e.pending.as_ref().unwrap()), ["containers:act"]);

        write(&folder, manifest(id, "1.0.2", &["containers:read"]));
        reread(&data, id);
        let e = registry::find(&data, id).unwrap();
        assert!(e.pending.is_none() && e.manifest.version == "1.0.2", "taking the ask back clears the review");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn problems_are_listed_and_the_extension_keeps_what_it_had() {
        let id = "dev-problems";
        let (data, folder) = setup("problems", id);
        std::fs::write(folder.join(super::super::manifest::FILE), "{ \"id\": ").unwrap();
        reread(&data, id);
        assert!(registry::problems(id)[0].message.contains("isn't valid JSON"));
        assert_eq!(registry::find(&data, id).unwrap().manifest.version, "1.0.0");
        write(&folder, manifest("other-id", "1.0.0", &["containers:read"]));
        reread(&data, id);
        assert!(registry::problems(id)[0].message.contains("installed it as dev-problems"));
        write(&folder, manifest(id, "1.0.0", &["containers:read", "logs:read"]));
        reread(&data, id);
        assert!(registry::problems(id).is_empty(), "fixing it clears them");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn editor_and_package_folders_are_ignored() {
        assert!(ignored(Path::new("/src/hello/node_modules/x/index.js")));
        assert!(ignored(Path::new("/src/hello/.git/index")));
        assert!(!ignored(Path::new("/src/hello/index.html")));
    }
}
