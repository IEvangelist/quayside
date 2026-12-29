//! An MCP server's secrets: its keys, headers and sign-in, each kept in the OS credential store under
//! `Quayside/mcp-gateway/<server>/…`, which only that server's sandbox or connection reads. Nothing
//! here is ever written to Quayside's files, a log or the call log.
//!
//! Windows' credential store holds about 1,280 characters per entry, less than some sign-in tokens,
//! so a long value is split across numbered entries.

use crate::{
    ai::secrets,
    engine::error::{EngineError, EngineResult},
};

/// The most characters one credential entry holds here; Windows allows 2,560 bytes of UTF-16.
const CHUNK: usize = 1_000;
/// The most entries one value spans.
const MAX_CHUNKS: usize = 16;

fn base(server: &str) -> String {
    format!("mcp-gateway/{server}/")
}

/// Where a server's environment keys are kept, as `sandbox::keys::values_in` reads them.
pub fn env_prefix(server: &str) -> String {
    format!("{}env/", base(server))
}

/// The credential name for one of a server's settings, from its key (`env:NAME`, `header:Name`,
/// `var:<of>:<name>`).
pub fn name_for(server: &str, key: &str) -> Option<String> {
    let ok = |s: &str| !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c));
    if let Some(env) = key.strip_prefix("env:") {
        return ok(env).then(|| format!("{}{env}", env_prefix(server)));
    }
    if let Some(header) = key.strip_prefix("header:") {
        return ok(header).then(|| format!("{}header/{header}", base(server)));
    }
    if let Some(var) = key.strip_prefix("var:") {
        return ok(var).then(|| format!("{}var/{}", base(server), var.replace(':', "/")));
    }
    None
}

fn server_ok(server: &str) -> bool {
    (1..=32).contains(&server.len()) && server.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Reads a value, joined back from its entries.
pub fn get(name: &str) -> Option<String> {
    if cfg!(test) {
        return test_store::get(name);
    }
    let first = secrets::get_named(name).ok().flatten()?;
    let Some((count, head)) = first.split_once(':').and_then(|(n, rest)| n.parse::<usize>().ok().map(|n| (n, rest))) else { return Some(first) };
    let mut value = head.to_string();
    for i in 1..count.min(MAX_CHUNKS) {
        value.push_str(&secrets::get_named(&format!("{name}#{i}")).ok().flatten()?);
    }
    Some(value).filter(|v| !v.is_empty())
}

/// Saves a value, split over entries when it's long: the first holds `<count>:` and its part.
pub fn put(name: &str, value: &str) -> EngineResult<()> {
    if cfg!(test) {
        test_store::put(name, value);
        return Ok(());
    }
    let chars: Vec<char> = value.chars().collect();
    let parts: Vec<String> = chars.chunks(CHUNK).map(|c| c.iter().collect()).collect();
    if parts.len() > MAX_CHUNKS {
        return Err(EngineError::InvalidInput("That value is longer than Quayside keeps in the credential store.".into()));
    }
    let save = |n: &str, v: &str| secrets::set_named(n, v).map_err(|e| EngineError::Io(format!("Couldn't save it in the credential store: {e}")));
    save(name, &format!("{}:{}", parts.len().max(1), parts.first().map(String::as_str).unwrap_or_default()))?;
    for (i, part) in parts.iter().enumerate().skip(1) {
        save(&format!("{name}#{i}"), part)?;
    }
    for i in parts.len().max(1)..MAX_CHUNKS {
        if secrets::get_named(&format!("{name}#{i}")).ok().flatten().is_none() {
            break;
        }
        let _ = secrets::delete_named(&format!("{name}#{i}"));
    }
    Ok(())
}

/// Removes a value and all its entries.
pub fn delete(name: &str) {
    if cfg!(test) {
        test_store::delete(name);
        return;
    }
    let _ = secrets::delete_named(name);
    for i in 1..MAX_CHUNKS {
        if secrets::get_named(&format!("{name}#{i}")).ok().flatten().is_none() {
            break;
        }
        let _ = secrets::delete_named(&format!("{name}#{i}"));
    }
}

/// Whether one of a server's secret settings has a value.
pub fn saved(server: &str, key: &str) -> bool {
    server_ok(server) && name_for(server, key).and_then(|n| get(&n)).is_some()
}

/// Whether a server's environment key has a value, for its sandbox's page.
pub fn env_saved(server: &str, name: &str) -> bool {
    saved(server, &format!("env:{name}"))
}

/// The value of one of a server's secret settings.
pub fn value(server: &str, key: &str) -> Option<String> {
    if !server_ok(server) {
        return None;
    }
    get(&name_for(server, key)?)
}

/// Saves one of a server's secret settings.
pub fn set(server: &str, key: &str, value: &str) -> EngineResult<()> {
    if !server_ok(server) {
        return Err(EngineError::InvalidInput("That isn't a server.".into()));
    }
    let name = name_for(server, key).ok_or_else(|| EngineError::InvalidInput("That setting isn't kept in the credential store.".into()))?;
    put(&name, value)
}

/// Forgets one of a server's secret settings.
pub fn clear(server: &str, key: &str) {
    if server_ok(server)
        && let Some(name) = name_for(server, key)
    {
        delete(&name);
    }
}

/// Where a server's sign-in is kept.
pub fn oauth_name(server: &str) -> String {
    format!("{}oauth", base(server))
}

/// Stands in for the credential store in tests, which never touch the real one.
#[cfg(test)]
pub(crate) mod test_store {
    use std::{collections::HashMap, sync::Mutex};

    use crate::locks::LockExt;

    static STORE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn get(name: &str) -> Option<String> {
        STORE.lock_safe().as_ref().and_then(|m| m.get(name).cloned())
    }

    pub fn put(name: &str, value: &str) {
        STORE.lock_safe().get_or_insert_with(HashMap::new).insert(name.to_string(), value.to_string());
    }

    pub fn delete(name: &str) {
        if let Some(m) = STORE.lock_safe().as_mut() {
            m.remove(name);
        }
    }

    /// Whether any entry holds this value.
    pub fn holds(value: &str) -> bool {
        STORE.lock_safe().as_ref().is_some_and(|m| m.values().any(|v| v == value))
    }
}

#[cfg(not(test))]
mod test_store {
    pub fn get(_name: &str) -> Option<String> {
        None
    }
    pub fn put(_name: &str, _value: &str) {}
    pub fn delete(_name: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_server_has_a_place_of_its_own() {
        assert_eq!(name_for("1a2b3c4d", "env:GITHUB_TOKEN").as_deref(), Some("mcp-gateway/1a2b3c4d/env/GITHUB_TOKEN"));
        assert_eq!(name_for("1a2b3c4d", "header:Authorization").as_deref(), Some("mcp-gateway/1a2b3c4d/header/Authorization"));
        assert_eq!(name_for("1a2b3c4d", "var:env:X:token").as_deref(), Some("mcp-gateway/1a2b3c4d/var/env/X/token"));
        assert_eq!(name_for("1a2b3c4d", "arg:0"), None, "arguments are never secrets");
        assert_eq!(name_for("1a2b3c4d", "env:../x"), None);
        assert_eq!(env_prefix("1a2b3c4d"), "mcp-gateway/1a2b3c4d/env/");
        set("1a2b3c4d", "env:API_KEY", "k1").unwrap();
        assert!(saved("1a2b3c4d", "env:API_KEY") && !saved("9f8e7d6c", "env:API_KEY"), "one server's key is no other's");
        assert!(set("../x", "env:API_KEY", "k").is_err());
        clear("1a2b3c4d", "env:API_KEY");
        assert!(!saved("1a2b3c4d", "env:API_KEY"));
    }
}
