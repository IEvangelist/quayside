//! Pinned image repositories. Quayside won't delete an image whose repository is pinned: removing
//! it, cleaning up unused images and the agent's `remove_image` tool all leave it alone. A pin
//! covers every tag of a repository, so a newer pull of the same image stays pinned.
//!
//! The user pins repositories from the Images page. Quayside also pins the images it runs itself
//! (`APP_PINS`); the user can unpin those too, which is remembered as a release.
//!
//! An update holds the image it replaced by ID for a week (`hold`), so Roll Back can return to it:
//! that image has usually lost its tag, and cleanups would otherwise take it first. Unpinning it
//! ends the hold early.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

const FILE: &str = "pins.json";

/// Images Quayside runs itself, pinned until the user unpins them: the Aspire dashboard, the local
/// viewer for Quayside's own traces, logs and metrics (`crate::dashboard`).
const APP_PINS: &[&str] = &[crate::dashboard::REPOSITORY];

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
    /// Images an update replaced, by ID (`sha256:` and 64 hex digits), kept for roll back.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub held: BTreeMap<String, Hold>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PinOwner {
    User,
    App,
    /// The version an update replaced, kept so the update can be rolled back.
    Rollback,
}

/// Why an image is held by ID, and until when.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hold {
    /// The reference the image had before the update replaced it, like `postgres:17`.
    pub reference: String,
    /// When the hold ends, in milliseconds since 1970.
    pub until_ms: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// An image ID as holds key it: `sha256:` and 64 lowercase hex digits. Podman lists IDs without
/// the prefix. `None` for anything else, short IDs included, so a hold always names one image.
pub fn full_id(id: &str) -> Option<String> {
    let hex = id.trim().trim_start_matches("sha256:").to_ascii_lowercase();
    (hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("sha256:{hex}"))
}

/// The holds still in effect at `now_ms`.
fn live(store: &Store, now_ms: u64) -> BTreeMap<String, Hold> {
    store.held.iter().filter(|(_, h)| h.until_ms > now_ms).map(|(id, h)| (id.clone(), h.clone())).collect()
}

/// Every hold in effect, by image ID.
pub fn holds() -> BTreeMap<String, Hold> {
    live(&store(), now_ms())
}

/// The hold on an image, if it's still in effect.
pub fn held(id: &str) -> Option<Hold> {
    let id = full_id(id)?;
    holds().remove(&id)
}

/// Keeps an image until `until_ms` so an update can be rolled back to it.
pub fn hold(id: &str, reference: &str, until_ms: u64) -> EngineResult<()> {
    let id = full_id(id).ok_or_else(|| EngineError::InvalidInput(format!("“{}” isn't an image ID Quayside can keep.", id.trim())))?;
    let _guard = WRITE.lock_safe();
    let mut store = store();
    store.held = live(&store, now_ms());
    store.held.insert(id, Hold { reference: reference.to_string(), until_ms });
    save(store)
}

/// Ends a hold, if there is one.
pub fn release(id: &str) -> EngineResult<()> {
    let Some(id) = full_id(id) else { return Ok(()) };
    let _guard = WRITE.lock_safe();
    let mut store = store();
    if store.held.remove(&id).is_none() {
        return Ok(());
    }
    store.held = live(&store, now_ms());
    save(store)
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
        PinOwner::Rollback => {
            format!("Quayside is keeping this image so the update to {repository} can be rolled back. Unpin it on the Images page to remove it.")
        }
    }
}

/// Serializes read-modify-write so two changes at once can't lose one.
static WRITE: Mutex<()> = Mutex::new(());

fn change(reference: &str, pinned: bool) -> EngineResult<()> {
    // Unpinning a held image by its ID ends the hold; nothing else pins by ID.
    if !pinned && let Some(id) = full_id(reference).filter(|id| held(id).is_some()) {
        return release(&id);
    }
    let repository = repository_arg(reference)?;
    let _guard = WRITE.lock_safe();
    let mut store = store();
    set(&mut store, &repository, pinned);
    save(store)
}

/// Pins the repository `reference` names, on every engine.
#[crate::telemetry::command]
pub fn image_pin(reference: String) -> EngineResult<()> {
    change(&reference, true)
}

#[crate::telemetry::command]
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
        let dashboard = crate::dashboard::REPOSITORY;
        assert_eq!(owner_in(&store, &canonical(crate::dashboard::IMAGE).unwrap()), Some(PinOwner::App));
        assert_eq!(owner_in(&store, "mcr.microsoft.com/dotnet/aspire-dashboard"), None, "the dashboard's old repository is no longer Quayside's");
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
        assert!(
            refusal("mcr.microsoft.com/aspire/nightly/dashboard:latest", PinOwner::App).starts_with("Quayside uses mcr.microsoft.com/aspire/nightly/dashboard")
        );
    }

    #[test]
    fn the_shipped_pins_file_still_reads() {
        let store: Store = crate::persist::fixtures::load("v0.8.0/pins.json");
        assert_eq!(store.pinned.iter().collect::<Vec<_>>(), ["postgres", "redis"]);
        assert!(store.released.contains("mcr.microsoft.com/dotnet/aspire-dashboard"));
        assert_eq!(owner_in(&store, "mcr.microsoft.com/dotnet/aspire-dashboard"), None);
        assert_eq!(owner_in(&store, "redis"), Some(PinOwner::User));
        assert!(store.held.is_empty(), "files from before holds have none");
    }

    #[test]
    fn holds_keep_an_image_by_its_full_id_until_they_end() {
        let id = format!("sha256:{}", "ab".repeat(32));
        assert_eq!(full_id(&"AB".repeat(32)).as_deref(), Some(id.as_str()), "Podman's bare, any case");
        for not_one in ["sha256:abcd", "abcd1234abcd", "", "sha256:", &format!("sha256:{}", "z".repeat(64))] {
            assert_eq!(full_id(not_one), None, "{not_one}");
        }
        let store: Store = crate::persist::fixtures::load("v0.12.0/pins.json");
        let hold = &store.held[&id];
        assert_eq!((hold.reference.as_str(), hold.until_ms), ("postgres:17-alpine", 1_798_300_800_000));
        assert_eq!(live(&store, hold.until_ms - 1).len(), 2, "both holds run until their end");
        assert_eq!(live(&store, hold.until_ms).keys().collect::<Vec<_>>(), [&format!("sha256:{}", "cd".repeat(32))], "an ended hold is gone");
        assert_eq!(store.pinned.iter().collect::<Vec<_>>(), ["redis"], "pins sit beside holds");
    }

    #[test]
    fn a_held_image_refuses_removal_by_naming_the_update() {
        assert_eq!(
            refusal("postgres:17-alpine", PinOwner::Rollback),
            "Quayside is keeping this image so the update to postgres can be rolled back. Unpin it on the Images page to remove it."
        );
    }
}
