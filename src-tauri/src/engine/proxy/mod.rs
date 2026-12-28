//! Proxies and certificates inside engines and the containers they run
//! (docs/specs/w1-proxy-engines.md).
//!
//! Quayside's network settings (`crate::http`) choose the proxy its own connections take and the
//! certificates it trusts besides the system's. Engines pull images and containers make
//! connections of their own, so this module carries the same settings into them:
//!
//! - `engines`: each engine's own configuration, so its pulls go through the proxy and trust the
//!   added certificates. Quayside writes it where it runs the engine (Docker Engine in a WSL
//!   distro, a Podman machine, Podman on Linux) when someone presses Apply, and only reads it
//!   elsewhere (Docker Desktop, a Docker context, dockerd on Linux).
//! - `containers`: what new containers get while Settings > Network's switches are on: the proxy
//!   variables, and a bundle of the trusted certificates mounted read-only with the variables that
//!   point TLS clients at it.

pub mod commands;
pub mod containers;
pub mod engines;
#[cfg(test)]
mod live;

use reqwest::Url;

use crate::http::{
    Config,
    route::{self, Route},
    settings::Mode,
    tools,
};

/// What the proxy variables hold when nothing but this computer skips the proxy.
pub const LOOPBACK: &str = "localhost,127.0.0.1,::1";

/// The proxy for an engine or a container, as `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` take it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Proxies {
    pub http: Option<Url>,
    pub https: Option<Url>,
    /// Comma-separated, loopback first.
    pub no_proxy: String,
}

impl Proxies {
    /// The proxy Quayside's settings give engines and containers. The variables hold one proxy per
    /// scheme, so in System and PAC Script modes the one found for Docker Hub stands for every
    /// address, as it does for the tools Quayside runs (`http::tools`). That lookup can wait up to
    /// two seconds for the system's answer, so call this off the async runtime.
    pub fn from_config(config: &Config) -> Self {
        Self::from_config_with(config, &|name| std::env::var(name).ok())
    }

    pub fn from_config_with(config: &Config, env: &dyn Fn(&str) -> Option<String>) -> Self {
        match config.settings.mode {
            Mode::Off => Self::default(),
            Mode::Manual => {
                let probe = |scheme: &str| Url::parse(&format!("{scheme}://example.invalid/")).ok().and_then(|u| config.manual.route(&u).proxy().cloned());
                Self { http: probe("http"), https: probe("https"), no_proxy: tools::no_proxy(&config.settings.bypass) }
            }
            // Quayside follows HTTP_PROXY and friends here, and engines and containers don't
            // inherit Quayside's environment, so they get the same values written out.
            Mode::System if config.env.is_some() => {
                let var = |names: [&str; 2]| names.iter().find_map(|n| env(n)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                let parse = |value: String| {
                    let url = Url::parse(&if value.contains("://") { value } else { format!("http://{value}") }).ok()?;
                    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty())).then_some(url)
                };
                let all = var(["ALL_PROXY", "all_proxy"]).and_then(parse);
                let http = var(["HTTP_PROXY", "http_proxy"]).and_then(parse).or_else(|| all.clone());
                let https = var(["HTTPS_PROXY", "https_proxy"]).and_then(parse).or(all);
                let no_proxy = match var(["NO_PROXY", "no_proxy"]) {
                    Some(list) => tidy_list(&format!("{LOOPBACK},{list}")),
                    None => LOOPBACK.to_string(),
                };
                Self { http, https, no_proxy }
            }
            Mode::System | Mode::Pac => {
                let hub = crate::http::targets().into_iter().find(|(id, ..)| *id == "hub").map(|(.., url)| url);
                match hub.map(|url| route::route(config, &url)) {
                    Some(Route::Proxy(proxy)) => Self { http: Some(proxy.clone()), https: Some(proxy), no_proxy: LOOPBACK.into() },
                    _ => Self::default(),
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.http.is_none() && self.https.is_none()
    }

    /// `proxy.contoso.com:8080`, the HTTPS proxy first since registries are HTTPS.
    pub fn host(&self) -> Option<String> {
        self.https.as_ref().or(self.http.as_ref()).map(route::host_port)
    }

    /// Whether the proxy is an address on this computer, which isn't the same address from inside
    /// an engine's VM or a container.
    pub fn on_loopback(&self) -> bool {
        [&self.http, &self.https].into_iter().flatten().any(|u| u.host_str().is_some_and(crate::http::bypass::is_loopback))
    }

    /// The variables, upper case and then lower case, as Go reads the first and curl the second.
    /// `sign_in` goes into the proxies' addresses, the only place these variables carry one; a
    /// sign-in already in an address (from `HTTP_PROXY`) stays unless `sign_in` replaces it.
    /// `keep_sign_in` false leaves every sign-in out, for containers.
    pub fn vars(&self, sign_in: Option<(&str, &str)>, keep_sign_in: bool) -> Vec<(&'static str, String)> {
        let value = |url: &Url| address(url, sign_in, keep_sign_in);
        let mut vars = Vec::new();
        if let Some(http) = &self.http {
            vars.extend([("HTTP_PROXY", value(http)), ("http_proxy", value(http))]);
        }
        if let Some(https) = &self.https {
            vars.extend([("HTTPS_PROXY", value(https)), ("https_proxy", value(https))]);
        }
        if !self.is_empty() && !self.no_proxy.is_empty() {
            vars.extend([("NO_PROXY", self.no_proxy.clone()), ("no_proxy", self.no_proxy.clone())]);
        }
        vars
    }
}

/// A proxy's address for a variable: its scheme, host and port, and the sign-in when asked. Every
/// character of a sign-in outside letters, digits and `-._~` is percent-encoded, so the address is
/// safe in a systemd environment file, a TOML string and a shell word alike.
fn address(url: &Url, sign_in: Option<(&str, &str)>, keep_sign_in: bool) -> String {
    let host = match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_string(),
        _ => String::new(),
    };
    let existing = (!url.username().is_empty()).then(|| (percent_decode(url.username()), percent_decode(url.password().unwrap_or_default())));
    let user = match sign_in {
        Some((user, password)) if keep_sign_in => format!("{}:{}@", encode(user), encode(password)),
        _ if keep_sign_in => existing.map(|(user, password)| format!("{}:{}@", encode(&user), encode(&password))).unwrap_or_default(),
        _ => String::new(),
    };
    format!("{}://{user}{host}", url.scheme())
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A list of hosts as `NO_PROXY` takes it: entries separated by commas, without spaces or
/// repeats. Entries with characters a config file would have to quote are left out.
pub fn tidy_list(list: &str) -> String {
    let mut entries: Vec<&str> = Vec::new();
    for entry in list.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).map(str::trim).filter(|e| !e.is_empty()) {
        if safe(entry) && !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    entries.join(",")
}

/// Whether a value can go into a systemd environment file, a TOML basic string or a shell word as
/// it is: the characters of URLs with percent-encoded sign-ins, host lists and CIDR networks.
pub fn safe(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "-._~%:/@,[]*".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::settings::{Locks, NetworkSettings};

    fn config(settings: NetworkSettings, env: &dyn Fn(&str) -> Option<String>) -> Config {
        Config::new(settings, None, Locks::default(), Vec::new(), None, env)
    }

    #[test]
    fn manual_mode_gives_its_proxies_and_bypass_list() {
        let c = config(
            NetworkSettings {
                mode: Mode::Manual,
                http_proxy: "proxy.contoso.com:8080".into(),
                bypass: ".contoso.com, 10.*, <local>".into(),
                ..Default::default()
            },
            &|_| None,
        );
        let p = Proxies::from_config(&c);
        assert_eq!(p.host().as_deref(), Some("proxy.contoso.com:8080"), "an empty HTTPS proxy uses the HTTP one");
        assert_eq!(p.no_proxy, "localhost,127.0.0.1,::1,.contoso.com,10.0.0.0/8");
        let vars = p.vars(None, false);
        assert_eq!(vars.iter().map(|(k, _)| *k).collect::<Vec<_>>(), ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"]);
        assert_eq!(vars[2].1, "http://proxy.contoso.com:8080");
        assert!(!p.on_loopback());
    }

    #[test]
    fn sign_ins_go_to_engines_encoded_and_never_to_containers() {
        let c = config(NetworkSettings { mode: Mode::Manual, http_proxy: "http://proxy:3128".into(), ..Default::default() }, &|_| None);
        let p = Proxies::from_config(&c);
        let engine = p.vars(Some(("build agent", "p@ss:w'rd$(x)")), true);
        assert_eq!(engine[0].1, "http://build%20agent:p%40ss%3Aw%27rd%24%28x%29@proxy:3128");
        assert!(engine.iter().all(|(_, v)| safe(v)), "{engine:?}");
        assert!(p.vars(Some(("u", "secret")), false).iter().all(|(_, v)| !v.contains("secret")));
    }

    #[test]
    fn system_mode_writes_out_the_variables_quayside_follows() {
        let env = |name: &str| match name {
            "https_proxy" => Some("http://alice:s3cret@corp-proxy:8443/".to_string()),
            "NO_PROXY" => Some(" .corp.net , build01 ".to_string()),
            _ => None,
        };
        let c = config(NetworkSettings::default(), &env);
        let p = Proxies::from_config_with(&c, &env);
        assert_eq!(p.http, None);
        assert_eq!(p.host().as_deref(), Some("corp-proxy:8443"));
        assert_eq!(p.no_proxy, "localhost,127.0.0.1,::1,.corp.net,build01");
        assert_eq!(p.vars(None, true)[0].1, "http://alice:s3cret@corp-proxy:8443", "an engine keeps the sign-in the variable had");
        assert_eq!(p.vars(None, false)[0].1, "http://corp-proxy:8443");
    }

    #[test]
    fn off_and_a_direct_system_give_nothing() {
        let off = config(NetworkSettings { mode: Mode::Off, http_proxy: "proxy:1".into(), ..Default::default() }, &|_| None);
        assert!(Proxies::from_config(&off).is_empty());
        assert!(Proxies::from_config(&off).vars(None, true).is_empty());
        let mut system = config(NetworkSettings::default(), &|_| None);
        system.lookup = std::sync::Arc::new(|_: &crate::http::system::Source, _: &Url| crate::http::system::Lookup { route: Route::Direct, note: None });
        assert!(Proxies::from_config(&system).is_empty());
        // A config of its own: answers are cached per config.
        let mut relayed = config(NetworkSettings::default(), &|_| None);
        relayed.lookup = std::sync::Arc::new(|_: &crate::http::system::Source, _: &Url| crate::http::system::Lookup {
            route: Route::Proxy(Url::parse("http://127.0.0.1:3128").unwrap()),
            note: None,
        });
        let relay = Proxies::from_config(&relayed);
        assert_eq!((relay.host().as_deref(), relay.no_proxy.as_str()), (Some("127.0.0.1:3128"), LOOPBACK));
        assert!(relay.on_loopback());
    }

    #[test]
    fn lists_are_tidied_for_config_files() {
        assert_eq!(tidy_list("a, b;c\n a,\"$(x)\", 10.0.0.0/8"), "a,b,c,10.0.0.0/8");
        assert!(!safe("a b") && !safe("") && !safe("x\"y") && safe("[fd00::1]:3128"));
    }
}
