//! WSL for the distros page: listing distros, running commands in one, and the read-only look at a
//! distro (`probe`) that decides what turning it on changes.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use serde::Serialize;

use crate::engine::{
    cli,
    error::{EngineError, EngineResult},
};

/// For commands that should answer at once; starting a stopped distro takes most of it.
pub const TIMEOUT: Duration = Duration::from_secs(60);

pub fn exe() -> Option<PathBuf> {
    cli::find_executable("wsl", &[r"C:\Windows\System32\wsl.exe"])
}

pub fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// A distro in `wsl --list --verbose`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub name: String,
    pub default: bool,
    pub version: u8,
}

/// Parses `wsl --list --verbose`. Only the name, the default's `*` and the version are read: the
/// header and the state column are in the PC's language.
pub fn parse_verbose(text: &str) -> Vec<Listed> {
    text.replace('\0', "")
        .lines()
        .filter_map(|line| {
            let line = line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\u{fffd}');
            let (default, rest) = match line.strip_prefix('*') {
                Some(rest) => (true, rest.trim_start()),
                None => (false, line),
            };
            let mut words = rest.split_whitespace();
            let name = words.next()?;
            let version = words.next_back()?.parse::<u8>().ok().filter(|v| matches!(v, 1 | 2))?;
            Some(Listed { name: name.to_string(), default, version })
        })
        .collect()
}

/// Distros other programs, and Quayside itself, run for their own use. Docker inside them isn't
/// something to turn on.
pub fn utility(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["docker-desktop", "docker-desktop-data", "rancher-desktop", "rancher-desktop-data", crate::kube::cluster::DISTRO].contains(&lower.as_str())
        || lower.starts_with("podman-machine")
}

/// A distro name as WSL prints them: no spaces, no control characters, never an option.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && !name.starts_with('-') && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Every distro with its default and version, and the names of those running.
pub async fn list(wsl: &Path) -> EngineResult<(Vec<Listed>, Vec<String>)> {
    let timeout = Duration::from_secs(15);
    let (verbose_args, running_args) = (strings(&["--list", "--verbose"]), strings(&["--list", "--running", "--quiet"]));
    let (verbose, running) = tokio::join!(cli::capture(wsl, &verbose_args, timeout), cli::capture(wsl, &running_args, timeout));
    let verbose = verbose?;
    // With no distros at all, WSL prints a sentence and fails.
    let listed = if verbose.success { parse_verbose(&verbose.stdout) } else { Vec::new() };
    let running = running.ok().filter(|r| r.success).map(|r| crate::engine::docker::parse_wsl_names(&r.stdout)).unwrap_or_default();
    Ok((listed, running))
}

/// What a command in a distro printed, and its exit code.
#[derive(Debug, Default)]
pub struct Ran {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
}

impl Ran {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// The most useful line of what went wrong.
    pub fn error(&self) -> String {
        cli::command_error(&self.stderr, &self.stdout).to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum As {
    /// The distro's default user, who owns the files Quayside writes in their home folder.
    User,
    Root,
}

/// Runs a program in `distro` (starting it when it's stopped), with `input` on its standard input.
pub async fn exec(wsl: &Path, distro: &str, user: As, argv: &[&str], input: Option<&[u8]>, timeout: Duration) -> EngineResult<Ran> {
    let mut args = strings(&["-d", distro]);
    if user == As::Root {
        args.extend(strings(&["-u", "root"]));
    }
    args.push("--exec".into());
    args.extend(strings(argv));
    let started = crate::telemetry::start();
    let mut cmd = cli::command(wsl, &args);
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let result = async { cli::finish(cmd.spawn()?, timeout, input).await }.await;
    let kind = crate::telemetry::CallKind::Command;
    match result {
        Ok(output) => {
            let ran = Ran {
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                code: output.status.code(),
            };
            if ran.ok() {
                crate::telemetry::process(kind, wsl, &args, started, Ok(ran.code));
            } else {
                crate::telemetry::process_failed(kind, wsl, &args, started, ran.code, &ran.stderr, &ran.stdout);
            }
            Ok(ran)
        }
        Err(e) => {
            crate::telemetry::process(kind, wsl, &args, started, Err(&e));
            Err(e)
        }
    }
}

/// Runs one of Quayside's own scripts with `sh`; values reach it as `$1`, `$2`…, never in its text.
pub async fn script(wsl: &Path, distro: &str, user: As, script: &str, values: &[&str], input: Option<&[u8]>) -> EngineResult<Ran> {
    let mut argv = vec!["sh", "-c", script, "sh"];
    argv.extend_from_slice(values);
    exec(wsl, distro, user, &argv, input, TIMEOUT).await
}

// ───────────── The look before any change ─────────────

/// Read-only: who the default user is, what their shell and init are, whether interop works, and
/// what's already there. `$1` is `quayside.exe`'s Windows path.
pub const PROBE: &str = r#"p() { printf '%s=%s\n' "$1" "$2"; }
u=$(id -un)
p user "$u"
p uid "$(id -u)"
p home "$HOME"
p shell "$( (getent passwd "$u" 2>/dev/null || grep "^$u:" /etc/passwd) | head -n1 | cut -d: -f7)"
p arch "$(uname -m)"
p init "$(cat /proc/1/comm 2>/dev/null)"
p binfmt "$(head -n1 /proc/sys/fs/binfmt_misc/WSLInterop 2>/dev/null)"
p docker "$(command -v docker 2>/dev/null)"
p systemctl "$(command -v systemctl 2>/dev/null)"
if [ -L /var/run/docker.sock ]; then p sock "link:$(readlink /var/run/docker.sock)"; elif [ -S /var/run/docker.sock ]; then p sock socket; elif [ -e /var/run/docker.sock ]; then p sock other; else p sock none; fi
p relay "$(sha256sum "$HOME/.quayside/bin/quayside-wsl-relay" 2>/dev/null | cut -d' ' -f1)"
p bridge "$(wslpath -u "$1" 2>/dev/null)"
p fastpath "$([ -S /mnt/wsl/quayside/docker.sock ] && echo yes)"
p os "$(sed -n 's/^ID=//p' /etc/os-release 2>/dev/null | tr -d '"' | head -n1)"
p like "$(sed -n 's/^ID_LIKE=//p' /etc/os-release 2>/dev/null | tr -d '"' | head -n1)"
for f in .bashrc .zshrc .profile .bash_profile .config/fish; do [ -e "$HOME/$f" ] && p rc "$f"; done
p context "$(sed -n 's/.*"currentContext"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$HOME/.docker/config.json" 2>/dev/null | head -n1)"
echo '--- wsl.conf'
cat /etc/wsl.conf 2>/dev/null
true
"#;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Sock {
    #[default]
    None,
    Socket,
    Link(String),
    Other,
}

/// What `/etc/wsl.conf` says about the parts that matter here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WslConf {
    pub interop: Option<bool>,
    pub boot_command: Option<String>,
    pub systemd: Option<bool>,
    pub text: String,
}

/// Reads the keys Quayside cares about from `wsl.conf`, an INI file.
pub fn parse_wsl_conf(text: &str) -> WslConf {
    let mut conf = WslConf { text: text.to_string(), ..Default::default() };
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') || line.starts_with(';') || line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.split('#').next().unwrap_or_default();
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().trim_matches('"'));
        let truth = || match value.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        };
        match (section.as_str(), key.as_str()) {
            ("interop", "enabled") => conf.interop = truth(),
            ("boot", "command") => conf.boot_command = Some(value.to_string()),
            ("boot", "systemd") => conf.systemd = truth(),
            _ => {}
        }
    }
    conf
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub user: String,
    pub uid: u32,
    pub home: String,
    pub shell: String,
    pub arch: String,
    pub systemd: bool,
    pub systemctl: bool,
    /// The interop handler's first line: "enabled", "disabled", or empty when it isn't registered.
    pub binfmt: String,
    pub docker: Option<String>,
    pub sock: Sock,
    /// The installed relay's SHA-256, when there is one.
    pub relay: Option<String>,
    /// `quayside.exe` as the distro sees it.
    pub bridge: Option<String>,
    pub fast_path: bool,
    pub os: String,
    pub like: String,
    /// Shell profiles that exist in the home folder.
    pub rc: Vec<String>,
    /// The Docker context `docker` uses now, from `~/.docker/config.json`.
    pub context: Option<String>,
    pub wsl_conf: WslConf,
}

impl Probe {
    /// Why Windows programs can't run here, or `None` when they can.
    pub fn interop_problem(&self) -> Option<String> {
        if self.wsl_conf.interop == Some(false) {
            return Some("Interop is off in this distro: /etc/wsl.conf has enabled=false in its [interop] section, so it can't start Quayside's bridge. Remove that line, then run wsl --shutdown in Windows.".into());
        }
        match self.binfmt.as_str() {
            "enabled" => None,
            "disabled" => Some("Interop is turned off in this distro until it restarts (something wrote 0 to /proc/sys/fs/binfmt_misc/WSLInterop), so it can't start Quayside's bridge. Run wsl --shutdown in Windows, then try again.".into()),
            _ => Some("This distro can't start Windows programs: WSL's interop handler isn't registered. Run wsl --shutdown in Windows, then try again.".into()),
        }
    }

    /// The distro family's package for the docker CLI, for the hint when it's missing.
    pub fn docker_cli_install(&self) -> &'static str {
        let family = format!("{} {}", self.os, self.like).to_ascii_lowercase();
        if family.contains("alpine") {
            "apk add docker-cli"
        } else if family.contains("debian") || family.contains("ubuntu") {
            "sudo apt install docker-cli"
        } else if family.contains("fedora") || family.contains("rhel") || family.contains("centos") {
            "sudo dnf install docker-cli"
        } else if family.contains("suse") {
            "sudo zypper install docker"
        } else if family.contains("arch") {
            "sudo pacman -S docker"
        } else {
            "your distro's docker CLI package"
        }
    }
}

pub fn parse_probe(text: &str) -> Probe {
    let (fields, wsl_conf) = text.split_once("--- wsl.conf").unwrap_or((text, ""));
    let mut p = Probe { wsl_conf: parse_wsl_conf(wsl_conf.trim_start_matches(['\r', '\n'])), ..Default::default() };
    for line in fields.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim_end_matches('\r').to_string();
        let some = |v: String| (!v.is_empty()).then_some(v);
        match key {
            "user" => p.user = value,
            "uid" => p.uid = value.parse().unwrap_or_default(),
            "home" => p.home = value,
            "shell" => p.shell = value,
            "arch" => p.arch = value,
            "init" => p.systemd = value == "systemd",
            "binfmt" => p.binfmt = value,
            // WSL adds Windows' PATH, which can hold Docker Desktop's docker; that one isn't the distro's.
            "docker" => p.docker = some(value).filter(|v| !v.starts_with("/mnt/")),
            "systemctl" => p.systemctl = !value.is_empty(),
            "sock" => {
                p.sock = match value.as_str() {
                    "none" | "" => Sock::None,
                    "socket" => Sock::Socket,
                    "other" => Sock::Other,
                    link => Sock::Link(link.strip_prefix("link:").unwrap_or(link).to_string()),
                }
            }
            "relay" => p.relay = some(value),
            "bridge" => p.bridge = some(value),
            "fastpath" => p.fast_path = value == "yes",
            "os" => p.os = value,
            "like" => p.like = value,
            "rc" => p.rc.push(value),
            "context" => p.context = some(value),
            _ => {}
        }
    }
    p
}

/// Looks at a distro without changing anything in it. Starts it when it's stopped.
pub async fn probe(wsl: &Path, distro: &str, quayside: &Path) -> EngineResult<Probe> {
    let ran = script(wsl, distro, As::User, PROBE, &[&quayside.display().to_string()], None).await?;
    if !ran.ok() {
        return Err(EngineError::Command { message: format!("Quayside couldn't look inside {distro}: {}", ran.error()), detail: None });
    }
    let probe = parse_probe(&ran.stdout);
    if probe.home.is_empty() || !probe.home.starts_with('/') || probe.home.chars().any(char::is_control) {
        return Err(EngineError::Command { message: format!("Quayside couldn't find the home folder of {distro}'s default user."), detail: None });
    }
    Ok(probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_verbose_list_in_any_language() {
        let english = "  NAME                 STATE           VERSION\n* Ubuntu-24.04         Running         2\n  Debian               Stopped         2\n  Legacy               Stopped         1\n";
        assert_eq!(
            parse_verbose(english),
            [
                Listed { name: "Ubuntu-24.04".into(), default: true, version: 2 },
                Listed { name: "Debian".into(), default: false, version: 2 },
                Listed { name: "Legacy".into(), default: false, version: 1 },
            ]
        );
        // German: a header that isn't English and a state with a space in it, written as UTF-16.
        let german: String =
            "\u{feff}  NAME            STATUS            VERSION\r\n* Ubuntu          Wird ausgeführt   2\r\n".chars().flat_map(|c| [c, '\0']).collect();
        assert_eq!(parse_verbose(&german), [Listed { name: "Ubuntu".into(), default: true, version: 2 }]);
        assert!(parse_verbose("Windows Subsystem for Linux has no installed distributions.\r\n").is_empty());
    }

    #[test]
    fn utility_distros_are_left_alone() {
        for name in ["docker-desktop", "Docker-Desktop-Data", "rancher-desktop", "podman-machine-default", "quayside-k3s"] {
            assert!(utility(name), "{name}");
        }
        for name in ["Ubuntu", "Debian", "quayside-live-wsl-1", "docker-tools"] {
            assert!(!utility(name), "{name}");
        }
        assert!(valid_name("Ubuntu-24.04") && !valid_name("-d") && !valid_name("two words") && !valid_name(""));
    }

    #[test]
    fn reads_a_probe() {
        let text = "user=dev\nuid=1000\nhome=/home/dev\nshell=/bin/bash\narch=x86_64\ninit=systemd\nbinfmt=enabled\ndocker=/usr/bin/docker\nsystemctl=/usr/bin/systemctl\nsock=link:/home/dev/.quayside/docker.sock\nrelay=\nbridge=/mnt/c/Program Files/Quayside/quayside.exe\nfastpath=\nos=ubuntu\nlike=debian\nrc=.bashrc\nrc=.profile\n--- wsl.conf\n[boot]\nsystemd=true\n\n[interop]\nenabled = false # no\n";
        let p = parse_probe(text);
        assert_eq!((p.user.as_str(), p.uid, p.home.as_str(), p.shell.as_str()), ("dev", 1000, "/home/dev", "/bin/bash"));
        assert!(p.systemd && p.systemctl && !p.fast_path);
        assert_eq!(p.sock, Sock::Link("/home/dev/.quayside/docker.sock".into()));
        assert_eq!((p.relay.as_deref(), p.bridge.as_deref()), (None, Some("/mnt/c/Program Files/Quayside/quayside.exe")));
        assert_eq!(p.rc, [".bashrc", ".profile"]);
        assert_eq!((p.wsl_conf.systemd, p.wsl_conf.interop), (Some(true), Some(false)));
        assert_eq!(p.docker_cli_install(), "sudo apt install docker-cli");
        let windows_docker = parse_probe("home=/root\ndocker=/mnt/c/Program Files/Docker/Docker/resources/bin/docker\n");
        assert_eq!(windows_docker.docker, None, "Docker Desktop's docker on Windows' PATH isn't the distro's");
    }

    #[test]
    fn interop_that_is_off_is_explained() {
        let on = Probe { binfmt: "enabled".into(), ..Default::default() };
        assert_eq!(on.interop_problem(), None);
        let configured_off = Probe { binfmt: "enabled".into(), wsl_conf: parse_wsl_conf("[interop]\nenabled=false\n"), ..Default::default() };
        assert!(configured_off.interop_problem().unwrap().contains("/etc/wsl.conf has enabled=false"));
        let switched_off = Probe { binfmt: "disabled".into(), ..Default::default() };
        assert!(switched_off.interop_problem().unwrap().contains("until it restarts"));
        assert!(Probe::default().interop_problem().unwrap().contains("isn't registered"));
    }

    #[test]
    fn reads_wsl_conf() {
        let conf = parse_wsl_conf("# comment\n[Boot]\ncommand = \"service ssh start\"\n[interop]\nenabled=true\nappendWindowsPath=false\n");
        assert_eq!(conf.boot_command.as_deref(), Some("service ssh start"));
        assert_eq!(conf.interop, Some(true));
        assert_eq!(parse_wsl_conf("").interop, None);
    }
}
