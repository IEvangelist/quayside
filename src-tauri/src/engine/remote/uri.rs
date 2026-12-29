//! Names, hosts and users for remote engines, checked before they reach `ssh`, and the forms they
//! take: `user@host` for `ssh`, `ssh://user@host:port/path` for a Docker context or a Podman
//! connection, and words quoted for the host's shell.

use crate::engine::error::{EngineError, EngineResult};

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::InvalidInput(message.into())
}

/// A remote engine's name, which also names its Docker context and Podman connection
/// (`quayside-<name>`): letters, digits, `-`, `_` and `.`, starting with a letter or digit.
pub fn name(raw: &str) -> EngineResult<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(invalid("Give the engine a name, like build-box."));
    }
    if name.len() > 40 {
        return Err(invalid("Keep the name to 40 characters."));
    }
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(invalid("Names use letters, digits, -, _ and ., and start with a letter or digit."));
    }
    Ok(name.to_string())
}

/// A host name, an IPv4 or IPv6 address (with or without brackets), or an alias from
/// `~/.ssh/config`. IPv6 comes back without brackets.
pub fn host(raw: &str) -> EngineResult<String> {
    let host = raw.trim();
    if host.is_empty() {
        return Err(invalid("Enter the host's name or address."));
    }
    if host.starts_with('-') {
        return Err(invalid("A host can't start with a hyphen."));
    }
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    if bare.len() > 253 || bare.is_empty() {
        return Err(invalid("That host name is too long."));
    }
    if bare.contains(':') {
        // IPv6, with an optional zone (`fe80::1%eth0`).
        let (address, zone) = bare.split_once('%').unwrap_or((bare, ""));
        let zone_ok = zone.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if address.parse::<std::net::Ipv6Addr>().is_err() || !zone_ok {
            return Err(invalid(format!("\"{host}\" isn't an IPv6 address.")));
        }
        return Ok(bare.to_string());
    }
    if !bare.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(invalid(format!("\"{host}\" isn't a host name. Use letters, digits, -, _ and dots, or an address.")));
    }
    Ok(bare.to_string())
}

/// A user name on the host, or none to let SSH decide (from `~/.ssh/config`, or your own name).
pub fn user(raw: Option<&str>) -> EngineResult<Option<String>> {
    let Some(user) = raw.map(str::trim).filter(|u| !u.is_empty()) else { return Ok(None) };
    if user.len() > 64 || user.starts_with('-') || !user.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(invalid("User names use letters, digits, -, _ and ., and can't start with a hyphen."));
    }
    Ok(Some(user.to_string()))
}

/// A port, where 0 or none is SSH's own choice (22, or the port in `~/.ssh/config`).
pub fn port(raw: Option<u32>) -> EngineResult<Option<u16>> {
    match raw {
        None | Some(0) => Ok(None),
        Some(p) => u16::try_from(p).map(Some).map_err(|_| invalid("Ports run from 1 to 65535.")),
    }
}

/// An absolute path on the host, like Podman's socket, typed as a path or pasted as `unix://…`.
pub fn remote_path(raw: &str) -> EngineResult<String> {
    let path = match crate::dockerapi::address::parse(raw) {
        Ok(crate::dockerapi::address::Address::Unix(path)) => path,
        _ => raw.trim().to_string(),
    };
    if !path.starts_with('/') || path.chars().any(|c| c.is_control() || c.is_whitespace()) || path.len() > 512 {
        return Err(invalid(format!("\"{path}\" isn't an absolute path on the host.")));
    }
    Ok(path)
}

/// The host as a URL writes it: IPv6 in brackets.
pub fn url_host(host: &str) -> String {
    if host.contains(':') { format!("[{host}]") } else { host.to_string() }
}

/// What `ssh` connects to: `user@host`, or the host alone.
pub fn destination(user: Option<&str>, host: &str) -> String {
    match user {
        Some(user) => format!("{user}@{host}"),
        None => host.to_string(),
    }
}

/// `ssh://user@host:port/path`, the form a Docker context's host and a Podman connection take.
pub fn ssh_url(user: Option<&str>, host: &str, port: Option<u16>, path: Option<&str>) -> String {
    let user = user.map(|u| format!("{u}@")).unwrap_or_default();
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    format!("ssh://{user}{}{port}{}", url_host(host), path.unwrap_or_default())
}

/// What someone typed or pasted into the host field: `build-box`, `dev@build-box`,
/// `ssh://dev@build-box:2222`, `[::1]:2222`. Each part is checked.
#[derive(Debug, PartialEq, Eq)]
pub struct Typed {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

pub fn parse(raw: &str) -> EngineResult<Typed> {
    let text = raw.trim();
    let text = text.strip_prefix("ssh://").unwrap_or(text);
    let text = text.split('/').next().unwrap_or_default();
    let (user_part, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, text),
    };
    let (host_part, port_part) = if let Some(inner) = rest.strip_prefix('[') {
        let (address, tail) = inner.split_once(']').ok_or_else(|| invalid("An IPv6 address needs its closing bracket."))?;
        (address, tail.strip_prefix(':'))
    } else if rest.matches(':').count() == 1 {
        let (h, p) = rest.split_once(':').unwrap_or((rest, ""));
        (h, Some(p))
    } else {
        (rest, None)
    };
    let port = match port_part.filter(|p| !p.is_empty()) {
        Some(p) => Some(p.parse::<u32>().map_err(|_| invalid(format!("\"{p}\" isn't a port.")))?),
        None => None,
    };
    Ok(Typed { user: self::user(user_part)?, host: host(host_part)?, port: self::port(port)? })
}

/// One word for the host's shell: as it is when it's plainly safe, otherwise in single quotes.
/// `ssh` joins its command into one line that the account's login shell reads, so every word
/// Quayside sends is quoted this way and reaches the program exactly as it was. A quote or a
/// backslash goes between quoted parts, escaped: fish reads `\'` and `\\` as escapes even inside
/// single quotes, so neither may appear in them.
pub fn quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:=@%+,".contains(c);
    if !word.is_empty() && word.chars().all(plain) && !word.starts_with(['=', '%']) {
        return word.to_string();
    }
    let mut quoted = String::with_capacity(word.len() + 2);
    quoted.push('\'');
    for c in word.chars() {
        match c {
            '\'' => quoted.push_str(r"'\''"),
            '\\' => quoted.push_str(r"'\\'"),
            c => quoted.push(c),
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hosts_and_users_are_checked() {
        assert_eq!(name(" build-box ").unwrap(), "build-box");
        for bad in ["", "-x", ".x", "a b", "a/b", &"x".repeat(41)] {
            assert!(name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(host("build-box.lan").unwrap(), "build-box.lan");
        assert_eq!(host("10.0.0.7").unwrap(), "10.0.0.7");
        assert_eq!(host("[fe80::1%eth0]").unwrap(), "fe80::1%eth0");
        assert_eq!(host("::1").unwrap(), "::1");
        for bad in ["", "-oProxyCommand=calc", "a b", "host;rm", "[::g]", "a$b"] {
            assert!(host(bad).is_err(), "{bad:?}");
        }
        assert_eq!(user(Some(" dev ")).unwrap().as_deref(), Some("dev"));
        assert_eq!(user(Some("")).unwrap(), None);
        assert_eq!(user(None).unwrap(), None);
        assert!(user(Some("-l")).is_err());
        assert!(user(Some("a b")).is_err());
        assert_eq!(port(Some(2222)).unwrap(), Some(2222));
        assert_eq!(port(Some(0)).unwrap(), None);
        assert!(port(Some(70000)).is_err());
        assert!(remote_path("/run/user/1000/podman/podman.sock").is_ok());
        assert_eq!(remote_path("unix:///run/user/1000/podman/podman.sock").unwrap(), "/run/user/1000/podman/podman.sock", "pasted as a DOCKER_HOST");
        assert!(remote_path("run/podman.sock").is_err());
        assert!(remote_path("/a b").is_err());
        assert!(remote_path("unix:///a b").is_err());
    }

    #[test]
    fn urls_and_destinations_bracket_ipv6() {
        assert_eq!(ssh_url(Some("dev"), "build-box", Some(2222), None), "ssh://dev@build-box:2222");
        assert_eq!(ssh_url(None, "build-box", None, None), "ssh://build-box");
        assert_eq!(ssh_url(Some("core"), "fd00::5", None, Some("/run/podman/podman.sock")), "ssh://core@[fd00::5]/run/podman/podman.sock");
        assert_eq!(destination(Some("dev"), "fd00::5"), "dev@fd00::5", "ssh takes IPv6 bare after @");
        assert_eq!(destination(None, "build-box"), "build-box");
    }

    #[test]
    fn pasted_addresses_fill_each_field() {
        let typed = |s: &str| parse(s).unwrap();
        assert_eq!(typed("build-box"), Typed { user: None, host: "build-box".into(), port: None });
        assert_eq!(typed("dev@build-box"), Typed { user: Some("dev".into()), host: "build-box".into(), port: None });
        assert_eq!(typed("ssh://dev@build-box:2222/"), Typed { user: Some("dev".into()), host: "build-box".into(), port: Some(2222) });
        assert_eq!(typed("build-box:2222"), Typed { user: None, host: "build-box".into(), port: Some(2222) });
        assert_eq!(typed("[::1]:2222"), Typed { user: None, host: "::1".into(), port: Some(2222) });
        assert_eq!(typed("fd00::5"), Typed { user: None, host: "fd00::5".into(), port: None });
        assert!(parse("build-box:ssh").is_err());
        assert!(parse("[::1:22").is_err());
        assert!(parse("dev@-oProxyCommand=x").is_err());
    }

    #[test]
    fn words_reach_the_hosts_shell_unchanged() {
        assert_eq!(quote("ps"), "ps");
        assert_eq!(quote("--format"), "--format");
        assert_eq!(quote("label=com.example/app"), "label=com.example/app");
        assert_eq!(quote("{{json .}}"), "'{{json .}}'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(quote("$(reboot)"), "'$(reboot)'");
        assert_eq!(quote("~/x"), "'~/x'");
        assert_eq!(quote("#x"), "'#x'");
        assert_eq!(quote("a;b"), "'a;b'");
        assert_eq!(quote("=x"), "'=x'");
        assert_eq!(quote(r"C:\x"), r"'C:'\\'x'");
        assert_eq!(quote(r"\';reboot;#"), r"''\\''\'';reboot;#'", "fish would end the quote at \\'");
    }

    #[cfg(unix)]
    #[test]
    fn quoted_words_round_trip_through_every_shell_here() {
        let words = ["plain", "two words", "it's", "$(echo nope)", "`x`", "a\"b", "\\", r"\'", r"a\\'b", "*", "", "{{json .}}", "~", "!x"];
        let line = words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ");
        let mut tried = 0;
        for shell in ["sh", "bash", "dash", "zsh", "fish"] {
            let Ok(out) = std::process::Command::new(shell).arg("-c").arg(format!("printf '%s\\n' {line}")).output() else { continue };
            tried += 1;
            let printed = String::from_utf8(out.stdout).unwrap();
            assert_eq!(printed.lines().collect::<Vec<_>>(), words, "{shell}");
        }
        assert!(tried > 0, "no shell to try");
    }
}
