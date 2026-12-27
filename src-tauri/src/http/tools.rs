//! The tools Quayside runs that make connections of their own get the same proxy and
//! certificates, through the variables they read: `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` (in
//! both cases, since Go reads the upper and curl the lower) and `SSL_CERT_FILE`.

use std::path::Path;

use reqwest::Url;

use super::{
    Config,
    route::{self, Route},
    settings::Mode,
};

/// The programs that get the variables, by file name without `.exe`.
pub const TOOLS: [&str; 7] = ["docker", "kubectl", "helm", "trivy", "grype", "syft", "cosign"];

const PROXY_VARS: [&str; 8] = ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy"];
/// Always direct, whatever the bypass list says.
const LOOPBACK: &str = "localhost,127.0.0.1,::1";

pub fn is_tool(exe: &Path) -> bool {
    exe.file_stem().and_then(|s| s.to_str()).is_some_and(|stem| TOOLS.iter().any(|t| t.eq_ignore_ascii_case(stem)))
}

/// What to set (`Some`) or remove (`None`) in a tool's environment under `config`.
pub fn env(config: &Config) -> Vec<(&'static str, Option<String>)> {
    let mut vars: Vec<(&'static str, Option<String>)> = Vec::new();
    let mut set = |names: [&'static str; 2], value: Option<String>| {
        for name in names {
            vars.push((name, value.clone()));
        }
    };
    match config.settings.mode {
        // The tools inherit the same variables Quayside follows.
        Mode::System if config.env.is_some() => {}
        // The variables hold one proxy, so the one found for Docker Hub stands for every address.
        Mode::System | Mode::Pac => {
            if let Some(url) = super::targets().into_iter().find(|(id, ..)| *id == "hub").map(|(.., url)| url)
                && let Route::Proxy(proxy) = route::route(config, &url)
            {
                let proxy = with_credentials(&proxy, config);
                set(["HTTP_PROXY", "http_proxy"], Some(proxy.clone()));
                set(["HTTPS_PROXY", "https_proxy"], Some(proxy));
                set(["NO_PROXY", "no_proxy"], Some(LOOPBACK.into()));
            }
        }
        Mode::Manual => {
            let http = Url::parse("http://example.invalid/").ok().and_then(|u| config.manual.route(&u).proxy().cloned());
            let https = Url::parse("https://example.invalid/").ok().and_then(|u| config.manual.route(&u).proxy().cloned());
            set(["HTTP_PROXY", "http_proxy"], http.map(|p| with_credentials(&p, config)));
            set(["HTTPS_PROXY", "https_proxy"], https.map(|p| with_credentials(&p, config)));
            set(["ALL_PROXY", "all_proxy"], None);
            set(["NO_PROXY", "no_proxy"], Some(no_proxy(&config.settings.bypass)));
        }
        Mode::Off => {
            for name in PROXY_VARS {
                vars.push((name, None));
            }
        }
    }
    if let Some(bundle) = &config.bundle {
        vars.push(("SSL_CERT_FILE", Some(bundle.display().to_string())));
    }
    vars
}

/// Sets a tool's variables on `cmd`, when `exe` is one of `TOOLS`.
pub fn apply(cmd: &mut tokio::process::Command, exe: &Path) {
    if !is_tool(exe) {
        return;
    }
    for (name, value) in env(&super::config()) {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
}

/// The proxy with the sign-in in it, the only way these variables carry one.
fn with_credentials(proxy: &Url, config: &Config) -> String {
    let mut url = proxy.clone();
    if let Some((user, password)) = config.credentials() {
        let _ = url.set_username(user);
        let _ = url.set_password(Some(password));
    }
    url.as_str().trim_end_matches('/').to_string()
}

/// The bypass list as `NO_PROXY`, which Go and curl read: `10.*` becomes `10.0.0.0/8`, `*.x` becomes
/// `.x`, and entries they can't read (`<local>`, other wildcards) are left out. Loopback comes first.
pub fn no_proxy(bypass: &str) -> String {
    let mut entries: Vec<String> = LOOPBACK.split(',').map(str::to_string).collect();
    for entry in bypass.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).map(str::trim).filter(|e| !e.is_empty()) {
        let parts: Vec<&str> = entry.split('.').collect();
        let converted = if let Some(stars) = parts.iter().position(|p| *p == "*").filter(|&i| i > 0 && parts[i..].iter().all(|p| *p == "*") && parts.len() <= 4)
        {
            let mut octets: Vec<String> = parts[..stars].iter().map(|p| p.to_string()).collect();
            if octets.iter().any(|o| o.parse::<u8>().is_err()) {
                continue;
            }
            octets.resize(4, "0".into());
            format!("{}/{}", octets.join("."), stars * 8)
        } else if let Some(domain) = entry.strip_prefix("*.") {
            if domain.contains('*') {
                continue;
            }
            format!(".{domain}")
        } else if (entry.contains('*') && entry != "*") || entry.starts_with('<') {
            continue;
        } else {
            entry.to_string()
        };
        if !entries.contains(&converted) {
            entries.push(converted);
        }
    }
    entries.join(",")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::http::settings::{Locks, NetworkSettings};

    fn config(settings: NetworkSettings, password: Option<&str>, bundle: Option<&str>) -> Config {
        Config::new(settings, password.map(str::to_string), Locks::default(), Vec::new(), bundle.map(PathBuf::from), &|_| None)
    }

    fn value<'a>(vars: &'a [(&'static str, Option<String>)], name: &str) -> Option<Option<&'a str>> {
        vars.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v.as_deref())
    }

    #[test]
    fn only_the_listed_tools_get_the_variables() {
        let in_a_folder = Path::new("tools").join("Trivy.exe");
        for exe in [Path::new("docker"), in_a_folder.as_path(), Path::new("/usr/local/bin/kubectl"), Path::new("cosign"), Path::new("helm.exe")] {
            assert!(is_tool(exe), "{}", exe.display());
        }
        for exe in ["wsl.exe", "podman", "wslc", "gh", "dockerd"] {
            assert!(!is_tool(Path::new(exe)), "{exe}");
        }
    }

    #[test]
    fn manual_mode_passes_its_proxies_sign_in_and_bypass_list() {
        let settings = NetworkSettings {
            mode: Mode::Manual,
            http_proxy: "proxy.contoso.com:8080".into(),
            bypass: ".contoso.com, *.corp.net, 10.*, <local>, build-*.lab".into(),
            username: "build agent".into(),
            ..Default::default()
        };
        let vars = env(&config(settings, Some("p@ss:word"), Some("/data/ca-bundle.pem")));
        assert_eq!(value(&vars, "HTTPS_PROXY"), Some(Some("http://build%20agent:p%40ss%3Aword@proxy.contoso.com:8080")));
        assert_eq!(value(&vars, "http_proxy"), value(&vars, "HTTP_PROXY"));
        assert_eq!(value(&vars, "NO_PROXY"), Some(Some("localhost,127.0.0.1,::1,.contoso.com,.corp.net,10.0.0.0/8")));
        assert_eq!(value(&vars, "ALL_PROXY"), Some(None));
        assert_eq!(value(&vars, "SSL_CERT_FILE"), Some(Some("/data/ca-bundle.pem")));
    }

    #[test]
    fn off_removes_every_proxy_variable_and_system_leaves_the_environment_alone() {
        let off = env(&config(NetworkSettings { mode: Mode::Off, ..Default::default() }, None, None));
        assert_eq!(off.len(), PROXY_VARS.len());
        assert!(off.iter().all(|(_, v)| v.is_none()));
        let inherited = Config::new(NetworkSettings::default(), None, Locks::default(), Vec::new(), None, &|name| {
            (name == "HTTPS_PROXY").then(|| "http://proxy:3128".to_string())
        });
        assert!(env(&inherited).is_empty());
    }

    #[test]
    fn pac_mode_passes_the_proxy_found_for_docker_hub() {
        let mut config = config(NetworkSettings { mode: Mode::Pac, pac_url: "http://wpad/wpad.dat".into(), ..Default::default() }, None, None);
        config.lookup = std::sync::Arc::new(|_: &crate::http::system::Source, _: &Url| crate::http::system::Lookup {
            route: Route::Proxy(Url::parse("http://pac-proxy:3128").unwrap()),
            note: None,
        });
        let vars = env(&config);
        assert_eq!(value(&vars, "HTTPS_PROXY"), Some(Some("http://pac-proxy:3128")));
        assert_eq!(value(&vars, "NO_PROXY"), Some(Some(LOOPBACK)));
    }
}
