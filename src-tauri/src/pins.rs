//! Pinned image repositories. Quayside won't delete an image whose repository is pinned: removing
//! it, cleaning up unused images and the agent's `remove_image` tool all leave it alone. A pin
//! covers every tag of a repository, so a newer pull of the same image stays pinned.
//!
//! The user pins repositories from the Images page. Quayside also pins the images it runs itself
//! (`APP_PINS`); the user can unpin those too, which is remembered as a release.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

const FILE: &str = "pins.json";

/// Images Quayside runs itself, pinned until the user unpins them. The Aspire dashboard is the
/// local viewer for Quayside's own traces, logs and metrics: `dashboard::IMAGE` in dashboard.rs
/// (`mcr.microsoft.com/dotnet/aspire-dashboard:latest`). Pins cover a repository, so this entry
/// is that reference without its tag; switch it to the constant once dashboard.rs lands.
const APP_PINS: &[&str] = &["mcr.microsoft.com/dotnet/aspire-dashboard"];

/// What `pins.json` holds. Repositories are kept in `canonical` form.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    /// Repositories the user pinned.
    #[serde(default)]
    pub pinned: BTreeSet<String>,
    /// Repositories from `APP_PINS` the user unpinned.
    #[serde(default)]
    pub released: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PinOwner {
    User,
    App,
}

static PATH: OnceLock<PathBuf> = OnceLock::new();
static STORE: Mutex<Option<Store>> = Mutex::new(None);

pub fn init(config_dir: &Path) {
    let path = config_dir.join(FILE);
    let store = crate::persist::load_json::<Store>(&path).unwrap_or_default();
    *STORE.lock_safe() = Some(store);
    let _ = PATH.set(path);
}

fn store() -> Store {
    STORE.lock_safe().clone().unwrap_or_default()
}

fn save(store: Store) -> EngineResult<()> {
    if let Some(path) = PATH.get() {
        crate::persist::write_json(path, &store).map_err(|e| EngineError::Io(format!("Couldn't save the pinned images: {e}")))?;
    }
    *STORE.lock_safe() = Some(store);
    Ok(())
}

/// The repository a reference names, without its tag or digest, in the form pins compare:
/// lowercase, with Docker Hub's `docker.io/library/` and Podman's `localhost/` dropped, so
/// `docker.io/library/postgres:17` and `postgres` are the same repository. `None` for an image ID.
pub fn canonical(reference: &str) -> Option<String> {
    let reference = reference.trim();
    if reference.starts_with("sha256:") {
        return None;
    }
    let name = reference.split('@').next().unwrap_or_default();
    let last_slash = name.rfind('/').map_or(0, |i| i + 1);
    let name = match name[last_slash..].rfind(':') {
        Some(colon) => &name[..last_slash + colon],
        None => name,
    };
    let mut name = name.to_ascii_lowercase();
    for prefix in ["docker.io/", "index.docker.io/", "registry-1.docker.io/", "localhost/"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            name = rest.to_string();
            break;
        }
    }
    if let Some(rest) = name.strip_prefix("library/") {
        name = rest.to_string();
    }
    let valid = !name.is_empty()
        && name != "<none>"
        && !name.starts_with("sha256:")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c))
        && !name.starts_with(['-', '/', '.']);
    (valid && !looks_like_id(&name)).then_some(name)
}

/// A bare image ID (or its prefix), which a reference can't be told apart from by shape alone
/// past this length.
fn looks_like_id(text: &str) -> bool {
    let bare = text.trim_start_matches("sha256:");
    bare.len() >= 12 && bare.chars().all(|c| c.is_ascii_hexdigit())
}

fn app_pin(repository: &str) -> bool {
    APP_PINS.contains(&repository)
}

fn owner_in(store: &Store, repository: &str) -> Option<PinOwner> {
    if app_pin(repository) && !store.released.contains(repository) {
        Some(PinOwner::App)
    } else if store.pinned.contains(repository) {
        Some(PinOwner::User)
    } else {
        None
    }
}

/// Who pinned the repository `reference` names, if anyone did.
pub fn owner(reference: &str) -> Option<PinOwner> {
    owner_in(&store(), &canonical(reference)?)
}

fn repository_arg(reference: &str) -> EngineResult<String> {
    canonical(reference).ok_or_else(|| EngineError::InvalidInput(format!("“{}” isn't an image repository Quayside can pin.", reference.trim())))
}

fn set(store: &mut Store, repository: &str, pinned: bool) {
    if app_pin(repository) {
        if pinned {
            store.released.remove(repository);
        } else {
            store.released.insert(repository.to_string());
        }
    } else if pinned {
        store.pinned.insert(repository.to_string());
    } else {
        store.pinned.remove(repository);
    }
}

/// The message a refused removal shows.
pub fn refusal(reference: &str, owner: PinOwner) -> String {
    let repository = canonical(reference).unwrap_or_else(|| reference.to_string());
    match owner {
        PinOwner::App => format!("Quayside uses {repository}, so it's pinned. Unpin it on the Images page to remove it."),
        PinOwner::User => format!("{repository} is pinned. Unpin it on the Images page to remove it."),
    }
}

/// Serializes read-modify-write so two changes at once can't lose one.
static WRITE: Mutex<()> = Mutex::new(());

fn change(reference: &str, pinned: bool) -> EngineResult<()> {
    let repository = repository_arg(reference)?;
    let _guard = WRITE.lock_safe();
    let mut store = store();
    set(&mut store, &repository, pinned);
    save(store)
}

/// Pins the repository `reference` names, on every engine.
#[tauri::command]
pub fn image_pin(reference: String) -> EngineResult<()> {
    change(&reference, true)
}

#[tauri::command]
pub fn image_unpin(reference: String) -> EngineResult<()> {
    change(&reference, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_compare_by_repository_whatever_the_registry_spelling() {
        assert_eq!(canonical("mcr.microsoft.com/dotnet/aspire-dashboard:9.5").as_deref(), Some("mcr.microsoft.com/dotnet/aspire-dashboard"));
        assert_eq!(canonical("MCR.microsoft.com/dotnet/aspire-dashboard@sha256:abc").as_deref(), Some("mcr.microsoft.com/dotnet/aspire-dashboard"));
        for same in ["postgres", "postgres:17", "docker.io/library/postgres:17", "library/postgres", "index.docker.io/library/postgres"] {
            assert_eq!(canonical(same).as_deref(), Some("postgres"), "{same}");
        }
        assert_eq!(canonical("localhost/shop-api:dev").as_deref(), Some("shop-api"));
        assert_eq!(canonical("localhost:5000/shop-api:dev").as_deref(), Some("localhost:5000/shop-api"));
        for not_a_repository in ["", "<none>", "sha256:7d05ab3d2b0f", "7d05ab3d2b0f", "-rf", " "] {
            assert_eq!(canonical(not_a_repository), None, "{not_a_repository}");
        }
    }

    #[test]
    fn app_pins_hold_until_the_user_releases_them_and_user_pins_come_and_go() {
        let mut store = Store::default();
        let dashboard = "mcr.microsoft.com/dotnet/aspire-dashboard";
        assert_eq!(owner_in(&store, &canonical("mcr.microsoft.com/dotnet/aspire-dashboard:latest").unwrap()), Some(PinOwner::App));
        assert_eq!(owner_in(&store, dashboard), Some(PinOwner::App));
        set(&mut store, dashboard, false);
        assert_eq!(owner_in(&store, dashboard), None);
        assert!(store.released.contains(dashboard));
        set(&mut store, dashboard, true);
        assert_eq!(owner_in(&store, dashboard), Some(PinOwner::App));
        assert!(store.pinned.is_empty() && store.released.is_empty());

        assert_eq!(owner_in(&store, "postgres"), None);
        set(&mut store, "postgres", true);
        assert_eq!(owner_in(&store, "postgres"), Some(PinOwner::User));
        set(&mut store, "postgres", false);
        assert_eq!(owner_in(&store, "postgres"), None);
    }

    #[test]
    fn refusals_say_who_pinned_it_and_how_to_unpin() {
        assert_eq!(refusal("postgres:17", PinOwner::User), "postgres is pinned. Unpin it on the Images page to remove it.");
        assert!(refusal("mcr.microsoft.com/dotnet/aspire-dashboard:9.5", PinOwner::App).starts_with("Quayside uses mcr.microsoft.com/dotnet/aspire-dashboard"));
    }

    #[test]
    fn the_shipped_pins_file_still_reads() {
        let store: Store = crate::persist::fixtures::load("v0.8.0/pins.json");
        assert_eq!(store.pinned.iter().collect::<Vec<_>>(), ["postgres", "redis"]);
        assert!(store.released.contains("mcr.microsoft.com/dotnet/aspire-dashboard"));
        assert_eq!(owner_in(&store, "mcr.microsoft.com/dotnet/aspire-dashboard"), None);
        assert_eq!(owner_in(&store, "redis"), Some(PinOwner::User));
    }
}
