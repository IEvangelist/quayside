//! Backup passphrases. Each lives in the credential store as `Quayside/backups/<id>`; the state
//! file lists only which ids exist and which volume each was made for. A backup's manifest names its
//! id, so restoring on the same PC needs no typing, and a backup taken elsewhere asks for it.

#[cfg(test)]
use std::{collections::HashMap, sync::Mutex};
use std::{io, path::Path};

use age::secrecy::SecretString;

use super::{
    now_ms,
    store::{self, Key},
};
use crate::engine::error::{EngineError, EngineResult};
#[cfg(test)]
use crate::locks::LockExt;

/// The shortest passphrase Quayside takes.
pub const MIN_LEN: usize = 8;

/// Where passphrases are kept.
pub trait Vault: Send + Sync {
    fn get(&self, id: &str) -> io::Result<Option<String>>;
    fn set(&self, id: &str, value: &str) -> io::Result<()>;
    fn delete(&self, id: &str) -> io::Result<()>;
}

/// The OS credential store: Windows Credential Manager, the macOS Keychain or the Secret Service.
pub struct Keyring;

fn entry(id: &str) -> String {
    format!("backups/{id}")
}

impl Vault for Keyring {
    fn get(&self, id: &str) -> io::Result<Option<String>> {
        crate::ai::secrets::get_named(&entry(id))
    }
    fn set(&self, id: &str, value: &str) -> io::Result<()> {
        crate::ai::secrets::set_named(&entry(id), value)
    }
    fn delete(&self, id: &str) -> io::Result<()> {
        crate::ai::secrets::delete_named(&entry(id))
    }
}

/// Passphrases kept in memory, for tests and CI runners without a credential store.
#[cfg(test)]
#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, String>>);

#[cfg(test)]
impl Vault for Memory {
    fn get(&self, id: &str) -> io::Result<Option<String>> {
        Ok(self.0.lock_safe().get(id).cloned())
    }
    fn set(&self, id: &str, value: &str) -> io::Result<()> {
        self.0.lock_safe().insert(id.into(), value.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> io::Result<()> {
        self.0.lock_safe().remove(id);
        Ok(())
    }
}

fn store_error(e: io::Error) -> EngineError {
    EngineError::Io(format!("Quayside couldn't use the credential store: {e}"))
}

/// A key id: 16 lowercase hex digits.
pub fn valid_id(id: &str) -> bool {
    id.len() == 16 && id.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn new_id() -> String {
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    super::pipeline::hex(&bytes)
}

pub fn check(passphrase: &str) -> EngineResult<()> {
    if passphrase.chars().count() < MIN_LEN {
        return Err(EngineError::InvalidInput(format!("Use a passphrase of at least {MIN_LEN} characters.")));
    }
    Ok(())
}

/// Keeps a new passphrase for `volume` and returns its id.
pub fn remember(data_dir: &Path, vault: &dyn Vault, volume: &str, passphrase: &str) -> EngineResult<String> {
    check(passphrase)?;
    let id = new_id();
    vault.set(&id, passphrase).map_err(store_error)?;
    store::update(data_dir, |s| s.keys.push(Key { id: id.clone(), volume: volume.to_string(), created_ms: now_ms() }))?;
    Ok(id)
}

/// The passphrase kept as `id`, if the credential store has it.
pub fn passphrase(vault: &dyn Vault, id: &str) -> EngineResult<Option<SecretString>> {
    if !valid_id(id) {
        return Ok(None);
    }
    Ok(vault.get(id).map_err(store_error)?.map(SecretString::from))
}

/// The newest passphrase kept for `volume`, if any.
pub fn latest_for(data_dir: &Path, volume: &str) -> Option<String> {
    store::load(data_dir).keys.into_iter().filter(|k| k.volume == volume).max_by_key(|k| k.created_ms).map(|k| k.id)
}

/// Forgets a passphrase. Backups made with it then ask for it when they're restored.
pub fn forget(data_dir: &Path, vault: &dyn Vault, id: &str) -> EngineResult<()> {
    if let Some(schedule) = store::load(data_dir).schedules.into_iter().find(|s| s.key.as_deref() == Some(id)) {
        return Err(EngineError::InvalidInput(format!(
            "The schedule backing up {} uses this passphrase. Remove the schedule or turn off its encryption first.",
            schedule.volume
        )));
    }
    vault.delete(id).map_err(store_error)?;
    store::update(data_dir, |s| s.keys.retain(|k| k.id != id))
}

/// A typed passphrase as a secret, checked.
pub fn secret(passphrase: &str) -> EngineResult<SecretString> {
    check(passphrase)?;
    Ok(SecretString::from(passphrase.to_string()))
}
