//! Names for programs other than browsers. Browsers and curl send every `.localhost` name to this
//! computer on their own; other programs ask the system's resolver, which may not know them. The
//! hosts file teaches it, and changing that file needs administrator rights, so Quayside shows the
//! lines and the command to add them and never edits the file. It only reads it, to say which
//! names are there already.

use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::features::Os;

/// Every line Quayside offers ends with this, so they can be found and taken out again.
pub const MARK: &str = "# Quayside local domains";
/// The most of the hosts file Quayside reads; ad blockers' lists run to a few megabytes.
const MAX_READ: u64 = 8 << 20;

/// What the hosts file has, and what to run to add the rest.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hosts {
    pub path: String,
    /// Names already sent to this computer by the hosts file.
    pub present: Vec<String>,
    /// Names it doesn't have yet.
    pub missing: Vec<String>,
    /// Wildcard names, which a hosts file can't hold.
    pub wildcards: Vec<String>,
    /// The lines that would add the missing names.
    pub lines: Vec<String>,
    /// The command that adds them, for a terminal opened as an administrator (or with sudo).
    pub command: Option<String>,
    /// The command that takes every line Quayside offered out again.
    pub remove_command: String,
    /// Why the file couldn't be read, when it couldn't.
    pub problem: Option<String>,
}

pub fn path() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\drivers\etc\hosts")
    } else {
        PathBuf::from("/etc/hosts")
    }
}

/// The names `text`, a hosts file, sends to a loopback address.
pub fn loopback_names(text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let mut words = line.split_whitespace();
        let Some(address) = words.next() else { continue };
        let loopback = address.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if loopback {
            names.extend(words.map(|w| w.trim_end_matches('.').to_ascii_lowercase()));
        }
    }
    names
}

fn line(name: &str) -> String {
    format!("127.0.0.1 {name} {MARK}")
}

/// A word for PowerShell, in double quotes: names and the mark hold nothing PowerShell expands.
fn ps(text: &str) -> String {
    format!("\"{}\"", text.replace(['"', '`', '$'], ""))
}

/// A word for a POSIX shell.
fn sh(text: &str) -> String {
    format!("'{}'", text.replace('\'', ""))
}

/// The command that appends `lines` to the hosts file at `file` on `os`. A blank line goes first,
/// so the first name can't land on the end of a line without a line break.
pub fn add_command(os: Os, file: &Path, lines: &[String]) -> Option<String> {
    if lines.is_empty() {
        return None;
    }
    Some(match os {
        Os::Windows => {
            let values: Vec<String> = std::iter::once(ps("")).chain(lines.iter().map(|l| ps(l))).collect();
            format!("Add-Content -Path {} -Value {}", ps(&file.display().to_string()), values.join(", "))
        }
        Os::Macos | Os::Linux => {
            let values: Vec<String> = std::iter::once(sh("")).chain(lines.iter().map(|l| sh(l))).collect();
            let flush = if os == Os::Macos { " && sudo killall -HUP mDNSResponder" } else { "" };
            format!("printf '%s\\n' {} | sudo tee -a {} > /dev/null{flush}", values.join(" "), sh(&file.display().to_string()))
        }
    })
}

/// The command that takes every line Quayside offered out of the hosts file again.
pub fn remove_command(os: Os, file: &Path) -> String {
    match os {
        Os::Windows => {
            let file = ps(&file.display().to_string());
            format!("(Get-Content -Path {file}) | Where-Object {{ $_ -notlike '*{MARK}' }} | Set-Content -Path {file}")
        }
        // BSD sed on macOS wants the backup suffix as its own word.
        Os::Macos => format!("sudo sed -i '' '/{MARK}/d' {}", sh(&file.display().to_string())),
        Os::Linux => format!("sudo sed -i '/{MARK}/d' {}", sh(&file.display().to_string())),
    }
}

/// Reads at most `MAX_READ` bytes of the file.
fn read(file: &Path) -> std::io::Result<String> {
    let mut text = String::new();
    std::fs::File::open(file)?.take(MAX_READ).read_to_string(&mut text)?;
    Ok(text)
}

/// What the hosts file at `file` has of `names`, and the command for the rest.
pub fn check_file(os: Os, file: &Path, names: &[String]) -> Hosts {
    let (text, problem) = match read(file) {
        Ok(text) => (text, None),
        Err(e) => (String::new(), Some(format!("Quayside couldn't read {}: {e}", file.display()))),
    };
    let there = loopback_names(&text);
    let (wildcards, plain): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|n| n.starts_with("*."));
    let (present, missing): (Vec<String>, Vec<String>) = plain.into_iter().partition(|n| there.contains(n));
    let lines: Vec<String> = missing.iter().map(|n| line(n)).collect();
    Hosts {
        path: file.display().to_string(),
        command: add_command(os, file, &lines),
        remove_command: remove_command(os, file),
        present,
        missing,
        wildcards,
        lines,
        problem,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_which_names_go_to_loopback() {
        let text = "# comment\n127.0.0.1 localhost\n::1 localhost web.shop.localhost\n192.168.1.20 api.shop.localhost\n127.0.0.1\tDocs.localhost. # Quayside local domains\n";
        let names = loopback_names(text);
        assert!(names.contains("web.shop.localhost") && names.contains("docs.localhost"), "{names:?}");
        assert!(!names.contains("api.shop.localhost"), "another address isn't this computer");
    }

    #[test]
    fn it_offers_lines_for_the_missing_names_and_leaves_wildcards_out() {
        let dir = std::env::temp_dir().join(format!("quayside-hosts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hosts");
        std::fs::write(&file, "127.0.0.1 web.shop.localhost").unwrap();
        let names = vec!["web.shop.localhost".to_string(), "api.shop.localhost".to_string(), "*.docs.localhost".to_string()];
        let hosts = check_file(Os::Linux, &file, &names);
        assert_eq!(
            (hosts.present, hosts.missing.clone(), hosts.wildcards),
            (vec!["web.shop.localhost".to_string()], vec!["api.shop.localhost".to_string()], vec!["*.docs.localhost".to_string()])
        );
        assert_eq!(hosts.lines, ["127.0.0.1 api.shop.localhost # Quayside local domains"]);
        let command = hosts.command.unwrap();
        assert_eq!(
            command,
            format!("printf '%s\\n' '' '127.0.0.1 api.shop.localhost # Quayside local domains' | sudo tee -a '{}' > /dev/null", file.display())
        );
        assert!(hosts.problem.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_suit_each_system_and_nothing_is_offered_when_nothing_is_missing() {
        let lines = vec![line("web.shop.localhost")];
        let windows = add_command(Os::Windows, Path::new(r"C:\Windows\System32\drivers\etc\hosts"), &lines).unwrap();
        assert_eq!(windows, r#"Add-Content -Path "C:\Windows\System32\drivers\etc\hosts" -Value "", "127.0.0.1 web.shop.localhost # Quayside local domains""#);
        let mac = add_command(Os::Macos, Path::new("/etc/hosts"), &lines).unwrap();
        assert!(mac.ends_with("sudo tee -a '/etc/hosts' > /dev/null && sudo killall -HUP mDNSResponder"), "{mac}");
        assert!(add_command(Os::Linux, Path::new("/etc/hosts"), &[]).is_none());
        assert!(remove_command(Os::Windows, Path::new(r"C:\hosts")).contains("-notlike '*# Quayside local domains'"));
        assert_eq!(remove_command(Os::Macos, Path::new("/etc/hosts")), "sudo sed -i '' '/# Quayside local domains/d' '/etc/hosts'");
    }

    #[test]
    fn a_file_it_cant_read_says_so_and_offers_every_name() {
        let hosts = check_file(Os::Linux, Path::new("/nonexistent/quayside/hosts"), &["web.localhost".to_string()]);
        assert!(hosts.problem.unwrap().contains("couldn't read"));
        assert_eq!(hosts.missing, ["web.localhost"]);
    }
}
