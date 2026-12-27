//! The OS credential store, for the keys and tokens AI providers need. Settings name which secret
//! exists; the value itself only ever lives here (Windows Credential Manager, the macOS Keychain or
//! the Linux Secret Service), never in Quayside's settings file, logs or the call log.

use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Secret {
    /// The API key for the OpenAI-compatible endpoint.
    ProviderKey,
    /// A GitHub token pasted for Copilot, when neither the Copilot CLI nor GitHub CLI is signed in.
    GitHubToken,
    /// Headers for the OpenTelemetry collector, such as its API key (`src/otel.rs`).
    OtlpHeaders,
    /// The sign-in token and OTLP API key of the Aspire dashboard Quayside runs (src/dashboard.rs).
    AspireDashboard,
}

impl Secret {
    fn target(self) -> &'static str {
        match self {
            Secret::ProviderKey => "Quayside/ai/provider-key",
            Secret::GitHubToken => "Quayside/ai/github-token",
            Secret::OtlpHeaders => "Quayside/otel/headers",
            Secret::AspireDashboard => "Quayside/otel/aspire-dashboard",
        }
    }
}

/// Whether this platform has a credential store Quayside can use.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos", target_os = "linux"));

pub fn get(secret: Secret) -> io::Result<Option<String>> {
    imp::get(secret.target())
}

pub fn set(secret: Secret, value: &str) -> io::Result<()> {
    imp::set(secret.target(), value)
}

pub fn delete(secret: Secret) -> io::Result<()> {
    imp::delete(secret.target())
}

pub fn exists(secret: Secret) -> bool {
    get(secret).ok().flatten().is_some()
}

/// A secret for something the user made, such as a cloud link's keys (`src/cloudnet`), stored as
/// `Quayside/<name>`.
pub fn get_named(name: &str) -> io::Result<Option<String>> {
    imp::get(&format!("Quayside/{name}"))
}

pub fn set_named(name: &str, value: &str) -> io::Result<()> {
    imp::set(&format!("Quayside/{name}"), value)
}

pub fn delete_named(name: &str) -> io::Result<()> {
    imp::delete(&format!("Quayside/{name}"))
}

#[cfg(windows)]
mod imp {
    use std::{io, ptr};

    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW},
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn get(target: &str) -> io::Result<Option<String>> {
        let name = wide(target);
        let mut cred: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and outlives the call; `cred` is freed with CredFree.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) } == 0 {
            // SAFETY: reads the calling thread's last error, set by CredReadW just above.
            return match unsafe { GetLastError() } {
                ERROR_NOT_FOUND => Ok(None),
                code => Err(io::Error::from_raw_os_error(code as i32)),
            };
        }
        // SAFETY: on success `cred` points at a valid CREDENTIALW whose blob holds `CredentialBlobSize` bytes.
        let value = unsafe {
            let c = &*cred;
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes(*p)).collect();
            let text = String::from_utf16_lossy(&units);
            CredFree(cred as *const _);
            text
        };
        Ok(Some(value))
    }

    pub fn set(target: &str, value: &str) -> io::Result<()> {
        let name = wide(target);
        let user = wide("Quayside");
        let blob: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        // SAFETY: a zeroed CREDENTIALW is a valid "nothing set" value; every pointer set below
        // outlives the CredWriteW call.
        let mut cred: CREDENTIALW = unsafe { std::mem::zeroed() };
        cred.Type = CRED_TYPE_GENERIC;
        cred.TargetName = name.as_ptr() as *mut u16;
        cred.UserName = user.as_ptr() as *mut u16;
        cred.CredentialBlobSize = blob.len() as u32;
        cred.CredentialBlob = blob.as_ptr() as *mut u8;
        cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
        // SAFETY: `cred` is fully initialized and its buffers live until the call returns.
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn delete(target: &str) -> io::Result<()> {
        let name = wide(target);
        // SAFETY: `name` is NUL-terminated and outlives the call.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            // SAFETY: reads the last error CredDeleteW set.
            let code = unsafe { GetLastError() };
            if code != ERROR_NOT_FOUND {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[ignore = "writes to Windows Credential Manager"]
        fn round_trips_through_credential_manager() {
            let target = format!("Quayside/test/{}", std::process::id());
            assert_eq!(get(&target).unwrap(), None);
            set(&target, "sk-test-ünïcode").unwrap();
            assert_eq!(get(&target).unwrap().as_deref(), Some("sk-test-ünïcode"));
            delete(&target).unwrap();
            assert_eq!(get(&target).unwrap(), None);
            delete(&target).unwrap();
        }
    }
}

/// Keychain on macOS, the Secret Service (GNOME Keyring, KWallet) on Linux.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod imp {
    use std::io;
    use std::sync::Arc;

    use keyring_core::{CredentialStore, Entry, Error};

    // Each call opens its own store, as keyring 3 did, so a Secret Service that restarts never
    // leaves a dead D-Bus connection behind. Both stores find entries by service and user alone,
    // so keys saved by keyring 3 still read back.
    #[cfg(target_os = "macos")]
    fn store() -> keyring_core::Result<Arc<CredentialStore>> {
        Ok(apple_native_keyring_store::keychain::Store::new()?)
    }

    #[cfg(target_os = "linux")]
    fn store() -> keyring_core::Result<Arc<CredentialStore>> {
        // A session bus that accepts the connection but never answers would otherwise hang the call.
        let config = std::collections::HashMap::from([("connect-timeout", "5")]);
        Ok(dbus_secret_service_keyring_store::Store::new_with_configuration(&config)?)
    }

    fn entry(target: &str) -> io::Result<Entry> {
        Entry::new_in_store(&store().map_err(other)?, target, "Quayside").map_err(other)
    }

    fn other(e: Error) -> io::Error {
        match e {
            Error::NoStorageAccess(_) | Error::PlatformFailure(_) => {
                io::Error::other(format!("{e}. On Linux this needs a Secret Service such as GNOME Keyring or KWallet, unlocked."))
            }
            e => io::Error::other(e),
        }
    }

    pub fn get(target: &str) -> io::Result<Option<String>> {
        match entry(target)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(other(e)),
        }
    }

    pub fn set(target: &str, value: &str) -> io::Result<()> {
        entry(target)?.set_password(value).map_err(other)
    }

    pub fn delete(target: &str) -> io::Result<()> {
        match entry(target)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(other(e)),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[ignore = "writes to the user's Keychain or Secret Service"]
        fn round_trips_through_the_keyring() {
            let target = format!("Quayside/test/{}", std::process::id());
            assert_eq!(get(&target).unwrap(), None);
            set(&target, "sk-test-ünïcode").unwrap();
            assert_eq!(get(&target).unwrap().as_deref(), Some("sk-test-ünïcode"));
            delete(&target).unwrap();
            assert_eq!(get(&target).unwrap(), None);
            delete(&target).unwrap();
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod imp {
    use std::io;

    fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "Quayside can't keep keys on this system yet.")
    }

    pub fn get(_target: &str) -> io::Result<Option<String>> {
        Ok(None)
    }

    pub fn set(_target: &str, _value: &str) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn delete(_target: &str) -> io::Result<()> {
        Ok(())
    }
}
