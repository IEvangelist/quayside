//! Network settings (`network.json` in the data folder): how Quayside finds a proxy, the user name
//! for a proxy that asks for one, and whether new containers get the proxy and the added
//! certificates (`engine::proxy::containers`). The password lives in the credential store. An
//! organization's policy can set and lock each value (`Managed`).

use std::path::Path;

use reqwest::Url;
use serde::{Deserialize, Deserializer, Serialize};

use super::bypass::{self, Bypass};

/// How Quayside finds the proxy for an address.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The system's proxy settings, or `HTTP_PROXY` and friends when they're set, as before
    /// these settings existed.
    #[default]
    System,
    /// Proxies and a bypass list entered here.
    Manual,
    /// A proxy auto-config script at an address entered here.
    Pac,
    /// No proxy, whatever the system or the environment says.
    Off,
}

impl<'de> Deserialize<'de> for Mode {
    /// A mode a newer Quayside wrote reads as System rather than losing the whole file.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Mode::parse(&String::deserialize(d)?))
    }
}

impl Mode {
    /// A mode by the name `network.json` and policies use; anything else is System.
    pub fn parse(name: &str) -> Self {
        match name {
            "manual" => Mode::Manual,
            "pac" => Mode::Pac,
            "off" => Mode::Off,
            _ => Mode::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::System => "System",
            Mode::Manual => "Manual",
            Mode::Pac => "Auto-config script",
            Mode::Off => "No proxy",
        }
    }
}

/// What `network.json` holds. Every field keeps its value when the mode changes, so switching to
/// System and back to Manual doesn't lose the proxies typed in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkSettings {
    pub mode: Mode,
    /// Manual: the proxy for `http://` addresses, such as `http://proxy.contoso.com:8080`.
    pub http_proxy: String,
    /// Manual: the proxy for `https://` addresses. Empty uses the HTTP proxy.
    pub https_proxy: String,
    /// Manual: hosts, domains and networks that connect directly.
    pub bypass: String,
    /// Pac: the script's address.
    pub pac_url: String,
    /// The proxy sign-in's user name, when a password is saved for it.
    pub username: String,
    /// New containers get `HTTP_PROXY` and friends, unless they set their own.
    pub container_proxy: bool,
    /// New containers get a bundle of the trusted certificates and the variables that point at it.
    pub container_certificates: bool,
}

const MAX_URL: usize = 2048;
const MAX_USERNAME: usize = 256;

impl NetworkSettings {
    pub fn load(data_dir: &Path) -> Option<Self> {
        crate::persist::load_json(&path(data_dir))
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        crate::persist::write_json(&path(data_dir), self)
    }

    /// Checks and tidies the settings before they're saved: the proxies and script parse, the
    /// bypass list reads, and the mode can work here. Returns the tidied copy.
    pub fn validated(&self) -> Result<Self, String> {
        let mut s = self.clone();
        s.http_proxy = s.http_proxy.trim().to_string();
        s.https_proxy = s.https_proxy.trim().to_string();
        s.pac_url = s.pac_url.trim().to_string();
        s.bypass = s.bypass.trim().to_string();
        s.username = s.username.trim().to_string();
        if [&s.http_proxy, &s.https_proxy, &s.pac_url].iter().any(|v| v.len() > MAX_URL) {
            return Err("That address is too long.".into());
        }
        if s.bypass.len() > bypass::MAX_LEN {
            return Err(format!("The list of addresses that skip the proxy is longer than {} characters.", bypass::MAX_LEN));
        }
        if s.username.len() > MAX_USERNAME || s.username.chars().any(char::is_control) {
            return Err("That user name can't be used.".into());
        }
        for (field, value) in [("HTTP proxy", &s.http_proxy), ("HTTPS proxy", &s.https_proxy)] {
            if !value.is_empty() {
                proxy_url(value).map_err(|e| format!("{field}: {e}"))?;
            }
        }
        if !s.pac_url.is_empty() {
            pac_url(&s.pac_url)?;
        }
        let invalid = Bypass::invalid(&s.bypass);
        if !invalid.is_empty() {
            return Err(format!(
                "These can't skip the proxy: {}. Use host names, domains such as .contoso.com, addresses or networks such as 10.0.0.0/8.",
                invalid.join(", ")
            ));
        }
        match s.mode {
            Mode::Manual if s.http_proxy.is_empty() && s.https_proxy.is_empty() => Err("Enter a proxy address, such as http://proxy.contoso.com:8080.".into()),
            Mode::Pac if s.pac_url.is_empty() => Err("Enter the address of the auto-config script, such as http://wpad.contoso.com/wpad.dat.".into()),
            Mode::Pac if !super::system::PAC_SUPPORTED => Err(super::system::PAC_UNSUPPORTED.into()),
            _ => Ok(s),
        }
    }
}

pub fn path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("network.json")
}

/// Reads a proxy address as people type it: `proxy:8080`, `http://proxy.contoso.com:8080` or
/// `https://proxy:443`. A user name and password belong in the proxy sign-in, not here.
pub fn proxy_url(text: &str) -> Result<Url, String> {
    let text = text.trim();
    let with_scheme = if text.contains("://") { text.to_string() } else { format!("http://{text}") };
    let url = Url::parse(&with_scheme).map_err(|_| format!("{text} isn't a proxy address. Use one like http://proxy.contoso.com:8080."))?;
    match url.scheme() {
        "http" | "https" => {}
        "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" => return Err("SOCKS proxies aren't supported. Use an HTTP proxy.".into()),
        other => return Err(format!("{other}:// proxies aren't supported. Use an http:// address.")),
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(format!("{text} has no host name."));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Put the user name and password in the proxy sign-in, not in the address.".into());
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(format!("{text} has a path. A proxy is a host and a port, such as proxy.contoso.com:8080."));
    }
    Ok(origin(&url))
}

/// The scheme, host and port of `url` and nothing else.
pub(crate) fn origin(url: &Url) -> Url {
    let mut clean = url.clone();
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    clean.set_path("/");
    clean.set_query(None);
    clean.set_fragment(None);
    clean
}

/// Reads an auto-config script's address: http, https, or a file on this computer.
pub fn pac_url(text: &str) -> Result<Url, String> {
    let url = Url::parse(text.trim()).map_err(|_| format!("{} isn't an address. Use one like http://wpad.contoso.com/wpad.dat.", text.trim()))?;
    match url.scheme() {
        "http" | "https" | "file" => Ok(url),
        other => Err(format!("{other}:// addresses can't serve an auto-config script. Use http://, https:// or file://.")),
    }
}

/// A value an organization's policy sets, and whether people can change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pinned<T> {
    pub value: T,
    pub locked: bool,
}

/// What managed settings set for the network. An unlocked value is the starting point until
/// someone saves their own; a locked one always wins and Settings shows it with a lock.
/// Certificates are always trusted, and Settings lists them with a lock.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Managed {
    pub mode: Option<Pinned<Mode>>,
    pub http_proxy: Option<Pinned<String>>,
    pub https_proxy: Option<Pinned<String>>,
    pub bypass: Option<Pinned<String>>,
    pub pac_url: Option<Pinned<String>>,
    /// PEM text, or full paths to PEM or DER files (`certs::from_policy` reads them).
    pub certificates: Vec<String>,
    pub container_proxy: Option<Pinned<bool>>,
    pub container_certificates: Option<Pinned<bool>>,
}

/// Which values policy locks, as Settings shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Locks {
    pub mode: bool,
    pub http_proxy: bool,
    pub https_proxy: bool,
    pub bypass: bool,
    pub pac_url: bool,
    pub container_proxy: bool,
    pub container_certificates: bool,
}

/// The network's managed settings, from the policy in effect (`policy.rs`).
pub fn managed() -> Managed {
    from_policy(&crate::policy::current())
}

/// What a policy's `network` keys set: `mode`, `httpProxy`, `httpsProxy`, `bypass`, `pacUrl`,
/// `containerProxy` and `containerCertificates`, each locked unless the policy gives it as
/// `{ "value": …, "locked": false }`, and `certificates`. `policy.rs` has already checked every value.
pub fn from_policy(policy: &crate::policy::Policy) -> Managed {
    let text = |key: &str| policy.pinned(key).and_then(|(value, locked, _)| value.as_str().map(|v| Pinned { value: v.to_string(), locked }));
    let switch = |key: &str| policy.pinned(key).and_then(|(value, locked, _)| value.as_bool().map(|v| Pinned { value: v, locked }));
    Managed {
        mode: text("network.mode").map(|p| Pinned { value: Mode::parse(&p.value), locked: p.locked }),
        http_proxy: text("network.httpProxy"),
        https_proxy: text("network.httpsProxy"),
        bypass: text("network.bypass"),
        pac_url: text("network.pacUrl"),
        certificates: policy.strings("network.certificates").map(|(items, _)| items).unwrap_or_default(),
        container_proxy: switch("network.containerProxy"),
        container_certificates: switch("network.containerCertificates"),
    }
}

impl Managed {
    pub fn locks(&self) -> Locks {
        let locked = |p: &Option<Pinned<String>>| p.as_ref().is_some_and(|p| p.locked);
        let switch = |p: &Option<Pinned<bool>>| p.as_ref().is_some_and(|p| p.locked);
        Locks {
            mode: self.mode.as_ref().is_some_and(|p| p.locked),
            http_proxy: locked(&self.http_proxy),
            https_proxy: locked(&self.https_proxy),
            bypass: locked(&self.bypass),
            pac_url: locked(&self.pac_url),
            container_proxy: switch(&self.container_proxy),
            container_certificates: switch(&self.container_certificates),
        }
    }

    /// The settings in effect: locked values from policy, then what was saved, then unlocked
    /// values from policy when nothing was saved yet.
    pub fn apply(&self, saved: Option<&NetworkSettings>) -> NetworkSettings {
        let mut s = saved.cloned().unwrap_or_default();
        let fresh = saved.is_none();
        fn pick<T: Clone>(pinned: &Option<Pinned<T>>, fresh: bool, value: &mut T) {
            if let Some(p) = pinned
                && (p.locked || fresh)
            {
                *value = p.value.clone();
            }
        }
        pick(&self.mode, fresh, &mut s.mode);
        pick(&self.http_proxy, fresh, &mut s.http_proxy);
        pick(&self.https_proxy, fresh, &mut s.https_proxy);
        pick(&self.bypass, fresh, &mut s.bypass);
        pick(&self.pac_url, fresh, &mut s.pac_url);
        pick(&self.container_proxy, fresh, &mut s.container_proxy);
        pick(&self.container_certificates, fresh, &mut s.container_certificates);
        s
    }

    /// Refuses a change to anything policy locks.
    pub fn check(&self, current: &NetworkSettings, next: &NetworkSettings) -> Result<(), String> {
        let locks = self.locks();
        let changed = [
            (locks.mode, current.mode != next.mode),
            (locks.http_proxy, current.http_proxy != next.http_proxy),
            (locks.https_proxy, current.https_proxy != next.https_proxy),
            (locks.bypass, current.bypass != next.bypass),
            (locks.pac_url, current.pac_url != next.pac_url),
            (locks.container_proxy, current.container_proxy != next.container_proxy),
            (locks.container_certificates, current.container_certificates != next.container_certificates),
        ];
        if changed.iter().any(|(locked, differs)| *locked && *differs) {
            return Err("Your organization sets this, so it can't be changed here.".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_addresses_read_the_way_people_type_them() {
        assert_eq!(proxy_url("proxy.contoso.com:8080").unwrap().as_str(), "http://proxy.contoso.com:8080/");
        assert_eq!(proxy_url(" https://proxy:443 ").unwrap().as_str(), "https://proxy/");
        assert_eq!(proxy_url("http://10.0.0.5:3128/").unwrap().as_str(), "http://10.0.0.5:3128/");
        assert!(proxy_url("socks5://proxy:1080").unwrap_err().contains("SOCKS"));
        assert!(proxy_url("http://alice:secret@proxy:8080").unwrap_err().contains("sign-in"));
        assert!(proxy_url("http://proxy:8080/path").unwrap_err().contains("path"));
        assert!(proxy_url("ftp://proxy").is_err());
        assert!(proxy_url("http://").is_err());
    }

    #[test]
    fn validation_checks_what_the_mode_needs() {
        let manual = NetworkSettings { mode: Mode::Manual, ..Default::default() };
        assert!(manual.validated().unwrap_err().contains("Enter a proxy"));
        let ok = NetworkSettings { mode: Mode::Manual, http_proxy: " proxy:8080 ".into(), bypass: "\n.contoso.com, 10.0.0.0/8 ".into(), ..Default::default() };
        let tidy = ok.validated().unwrap();
        assert_eq!((tidy.http_proxy.as_str(), tidy.bypass.as_str()), ("proxy:8080", ".contoso.com, 10.0.0.0/8"));
        let bad_bypass = NetworkSettings { bypass: "10.0.0.0/99".into(), ..ok.clone() };
        assert!(bad_bypass.validated().unwrap_err().contains("10.0.0.0/99"));
        let pac = NetworkSettings { mode: Mode::Pac, ..Default::default() };
        assert!(pac.validated().is_err());
        let pac = NetworkSettings { mode: Mode::Pac, pac_url: "http://wpad/wpad.dat".into(), ..Default::default() };
        assert_eq!(pac.validated().is_ok(), super::super::system::PAC_SUPPORTED);
        // Fields for other modes are kept but still have to read.
        let system = NetworkSettings { mode: Mode::System, https_proxy: "socks5://x".into(), ..Default::default() };
        assert!(system.validated().unwrap_err().starts_with("HTTPS proxy:"));
    }

    #[test]
    fn an_unknown_mode_reads_as_system() {
        let s: NetworkSettings = serde_json::from_str(r#"{"mode":"quantum","httpProxy":"p:1"}"#).unwrap();
        assert_eq!((s.mode, s.http_proxy.as_str()), (Mode::System, "p:1"));
    }

    #[test]
    fn locked_policy_wins_and_unlocked_policy_only_starts_things_off() {
        let managed = Managed {
            mode: Some(Pinned { value: Mode::Manual, locked: true }),
            http_proxy: Some(Pinned { value: "proxy.contoso.com:8080".into(), locked: false }),
            ..Default::default()
        };
        let fresh = managed.apply(None);
        assert_eq!((fresh.mode, fresh.http_proxy.as_str()), (Mode::Manual, "proxy.contoso.com:8080"));
        let saved = NetworkSettings { mode: Mode::Off, http_proxy: "mine:3128".into(), ..Default::default() };
        let applied = managed.apply(Some(&saved));
        assert_eq!((applied.mode, applied.http_proxy.as_str()), (Mode::Manual, "mine:3128"));
        assert!(managed.check(&applied, &NetworkSettings { mode: Mode::Off, ..applied.clone() }).is_err());
        assert!(managed.check(&applied, &NetworkSettings { http_proxy: "other:1".into(), ..applied.clone() }).is_ok());
        assert_eq!(managed.locks(), Locks { mode: true, ..Default::default() });
        assert_eq!(Managed::default().locks(), Locks::default());
    }

    #[test]
    fn the_shipped_file_still_reads() {
        let s: NetworkSettings = crate::persist::fixtures::load("v0.12.0/network.json");
        assert_eq!(s.mode, Mode::Manual);
        assert_eq!(s.http_proxy, "http://proxy.contoso.com:8080");
        assert_eq!(s.username, "build-agent");
        assert!(!s.container_proxy && !s.container_certificates, "files from before the container switches leave them off");
        assert!(s.validated().is_ok());
        let both: NetworkSettings = crate::persist::fixtures::load("v0.12.0/network-containers.json");
        assert!(both.container_proxy && both.container_certificates);
        assert_eq!(both.validated().unwrap(), both);
    }

    #[test]
    fn a_policy_can_lock_the_container_switches() {
        let managed = Managed {
            container_proxy: Some(Pinned { value: true, locked: true }),
            container_certificates: Some(Pinned { value: true, locked: false }),
            ..Default::default()
        };
        let fresh = managed.apply(None);
        assert!(fresh.container_proxy && fresh.container_certificates, "an unlocked value is where a new install starts");
        let saved = NetworkSettings { container_proxy: false, container_certificates: false, ..Default::default() };
        let applied = managed.apply(Some(&saved));
        assert!(applied.container_proxy, "a locked switch wins over what was saved");
        assert!(!applied.container_certificates, "an unlocked one doesn't");
        assert!(managed.check(&applied, &NetworkSettings { container_proxy: false, ..applied.clone() }).is_err());
        assert!(managed.check(&applied, &NetworkSettings { container_certificates: true, ..applied.clone() }).is_ok());
        assert_eq!(managed.locks(), Locks { container_proxy: true, ..Default::default() });
    }

    #[test]
    fn a_policy_sets_and_locks_the_network() {
        let value: serde_json::Value = crate::persist::fixtures::load("v0.12.0/policy.json");
        let managed = from_policy(&crate::policy::from_value("/etc/quayside/policy.json", value));
        assert_eq!(managed.mode, Some(Pinned { value: Mode::Manual, locked: true }));
        assert_eq!(managed.http_proxy, Some(Pinned { value: "http://proxy.contoso.com:8080".into(), locked: true }));
        assert_eq!(managed.https_proxy, None);
        assert_eq!(managed.pac_url, Some(Pinned { value: "http://wpad.contoso.com/wpad.dat".into(), locked: false }));
        assert_eq!(managed.certificates.len(), 1);
        assert_eq!(managed.locks(), Locks { mode: true, http_proxy: true, bypass: true, ..Default::default() });

        let saved = NetworkSettings { mode: Mode::Off, http_proxy: "mine:3128".into(), pac_url: "http://mine/wpad.dat".into(), ..Default::default() };
        let applied = managed.apply(Some(&saved));
        assert_eq!(
            (applied.mode, applied.http_proxy.as_str(), applied.bypass.as_str()),
            (Mode::Manual, "http://proxy.contoso.com:8080", ".contoso.com, 10.0.0.0/8, <local>")
        );
        assert_eq!(applied.pac_url, "http://mine/wpad.dat", "a starting value doesn't replace what was saved");
        assert_eq!(managed.apply(None).pac_url, "http://wpad.contoso.com/wpad.dat");
        assert!(applied.validated().is_ok(), "what policy sets is something Settings would save");
        assert!(managed.check(&applied, &NetworkSettings { bypass: String::new(), ..applied.clone() }).is_err());
        assert!(managed.check(&applied, &NetworkSettings { pac_url: "http://other/wpad.dat".into(), ..applied.clone() }).is_ok());
        assert_eq!(from_policy(&crate::policy::Policy::default()), Managed::default(), "no policy manages nothing");
    }
}
