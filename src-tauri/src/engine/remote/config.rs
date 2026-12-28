//! Hosts from `~/.ssh/config`, for the Add Remote Engine host picker. Quayside only reads the file:
//! `ssh` applies it on every connection Quayside makes, so a picked alias brings its HostName, User,
//! Port, keys and jump hosts along. What's read here is only what the picker shows.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// One `Host` alias: a name without wildcards, with what its block sets.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// ssh follows at most this many nested Includes.
const MAX_DEPTH: u8 = 16;

/// The user's home folder, where `~/.ssh` lives.
pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// `~/.ssh`.
pub fn ssh_dir() -> Option<PathBuf> {
    home().map(|h| h.join(".ssh"))
}

/// The aliases in `~/.ssh/config` and the files it includes, in the order ssh reads them.
pub fn hosts() -> Vec<SshHost> {
    let Some(dir) = ssh_dir() else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(dir.join("config")) else { return Vec::new() };
    let mut out = Vec::new();
    parse_into(&text, &dir, &mut |path: &Path| std::fs::read_to_string(path).ok(), &mut |dir: &Path| list_dir(dir), 0, &mut Block::default(), &mut out);
    out
}

fn list_dir(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()
}

/// The block being read: the aliases its `Host` line named (none for patterns and `Match`).
#[derive(Default)]
struct Block {
    start: usize,
    len: usize,
}

/// Parses config text into `out`. `read` and `list` reach files, so tests can supply their own.
pub fn parse(text: &str, ssh_dir: &Path, read: &mut dyn FnMut(&Path) -> Option<String>, list: &mut dyn FnMut(&Path) -> Vec<PathBuf>) -> Vec<SshHost> {
    let mut out = Vec::new();
    parse_into(text, ssh_dir, read, list, 0, &mut Block::default(), &mut out);
    out
}

fn parse_into(
    text: &str,
    ssh_dir: &Path,
    read: &mut dyn FnMut(&Path) -> Option<String>,
    list: &mut dyn FnMut(&Path) -> Vec<PathBuf>,
    depth: u8,
    block: &mut Block,
    out: &mut Vec<SshHost>,
) {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (keyword, rest) = split_keyword(line);
        let args = words(rest);
        match keyword.to_ascii_lowercase().as_str() {
            "host" => {
                block.start = out.len();
                for pattern in &args {
                    let plain = !pattern.contains(['*', '?', '!']);
                    if plain && !out.iter().any(|h| h.alias == *pattern) {
                        out.push(SshHost { alias: pattern.clone(), ..Default::default() });
                    }
                }
                block.len = out.len() - block.start;
            }
            "match" => {
                block.start = out.len();
                block.len = 0;
            }
            "include" if depth < MAX_DEPTH => {
                for pattern in &args {
                    for file in expand_include(pattern, ssh_dir, list) {
                        if let Some(included) = read(&file) {
                            parse_into(&included, ssh_dir, read, list, depth + 1, block, out);
                        }
                    }
                }
            }
            key => {
                let Some(value) = args.first().cloned() else { continue };
                for host in out.iter_mut().skip(block.start).take(block.len) {
                    let slot = match key {
                        "hostname" => &mut host.host_name,
                        "user" => &mut host.user,
                        "identityfile" => &mut host.identity_file,
                        "proxyjump" => &mut host.proxy_jump,
                        "port" => {
                            if host.port.is_none() {
                                host.port = value.parse().ok();
                            }
                            continue;
                        }
                        _ => continue,
                    };
                    // ssh takes the first value it reads for each keyword.
                    if slot.is_none() {
                        *slot = Some(value.clone());
                    }
                }
            }
        }
    }
}

/// `Keyword value`, `Keyword=value` or `Keyword = value`.
fn split_keyword(line: &str) -> (&str, &str) {
    let end = line.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    (keyword, rest)
}

/// Arguments, honoring double quotes, as ssh splits them.
fn words(rest: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '#' if !quoted && !started => break,
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// The files an `Include` names: relative to `~/.ssh`, `~` for home, and `*` or `?` in the last
/// part matched against that folder, in name order as ssh reads them.
fn expand_include(pattern: &str, ssh_dir: &Path, list: &mut dyn FnMut(&Path) -> Vec<PathBuf>) -> Vec<PathBuf> {
    let path = if let Some(rest) = pattern.strip_prefix("~/").or_else(|| pattern.strip_prefix("~\\")) {
        ssh_dir.parent().map(|home| home.join(rest)).unwrap_or_else(|| PathBuf::from(pattern))
    } else if Path::new(pattern).is_absolute() || pattern.starts_with('/') {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![path];
    }
    let Some(dir) = path.parent() else { return Vec::new() };
    let mut matches: Vec<PathBuf> =
        list(dir).into_iter().filter(|p| p.file_name().is_some_and(|n| wildcard(&name, &n.to_string_lossy()))).collect();
    matches.sort();
    matches
}

/// `*` and `?` matching, as ssh's glob does for one path part.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn parse_files(main: &str, files: &[(&str, &str)]) -> Vec<SshHost> {
        let dir = PathBuf::from("/home/dev/.ssh");
        let files: HashMap<PathBuf, String> = files.iter().map(|(p, t)| (PathBuf::from(p), t.to_string())).collect();
        let listing: Vec<PathBuf> = files.keys().cloned().collect();
        parse(main, &dir, &mut |p: &Path| files.get(p).cloned(), &mut |d: &Path| listing.iter().filter(|p| p.parent() == Some(d)).cloned().collect())
    }

    #[test]
    fn reads_aliases_and_what_each_block_sets() {
        let hosts = parse_files(
            r#"
# Build machines
Host build-box bb
    HostName 10.0.0.7
    User dev
    Port 2222
    IdentityFile ~/.ssh/id_build
    IdentityFile ~/.ssh/id_other

Host=gpu
  HostName = gpu.lab.example
  ProxyJump bastion

Host *.internal !secret.internal
  User ops

Match host staging exec "true"
  User nobody

host Lower
  hostname lower.example   # trailing comment
  port notaport
"#,
            &[],
        );
        let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, ["build-box", "bb", "gpu", "Lower"]);
        assert_eq!(
            hosts[0],
            SshHost {
                alias: "build-box".into(),
                host_name: Some("10.0.0.7".into()),
                user: Some("dev".into()),
                port: Some(2222),
                identity_file: Some("~/.ssh/id_build".into()),
                proxy_jump: None
            }
        );
        assert_eq!(hosts[1].host_name.as_deref(), Some("10.0.0.7"), "both aliases on one Host line share the block");
        assert_eq!(hosts[2].host_name.as_deref(), Some("gpu.lab.example"));
        assert_eq!(hosts[2].proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(hosts[2].user, None, "a pattern block's options aren't any alias's");
        assert_eq!(hosts[3].host_name.as_deref(), Some("lower.example"), "keywords are case-insensitive, comments end a value");
        assert_eq!(hosts[3].port, None);
    }

    #[test]
    fn follows_includes_with_globs_in_name_order() {
        let hosts = parse_files(
            "Include config.d/*.conf\nInclude ~/.ssh/extra \"/etc/ssh/missing\"\nHost late\n",
            &[
                ("/home/dev/.ssh/config.d/20-b.conf", "Host b\n  User bee\n"),
                ("/home/dev/.ssh/config.d/10-a.conf", "Host a\n  HostName a.example\n"),
                ("/home/dev/.ssh/config.d/notes.txt", "Host skipped\n"),
                ("/home/dev/.ssh/extra", "Host x\nHost a\n  HostName twice.example\n"),
            ],
        );
        let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, ["a", "b", "x", "late"]);
        assert_eq!(hosts[0].host_name.as_deref(), Some("a.example"), "the first definition wins");
    }

    #[test]
    fn includes_that_loop_stop() {
        let hosts = parse_files("Include loop\n", &[("/home/dev/.ssh/loop", "Host again\nInclude loop\n")]);
        assert_eq!(hosts.len(), 1);
    }

    #[test]
    fn wildcards_match_like_ssh() {
        assert!(wildcard("*.conf", "10-a.conf"));
        assert!(wildcard("host?", "host1"));
        assert!(!wildcard("host?", "host12"));
        assert!(wildcard("*", ""));
        assert!(!wildcard("*.conf", "a.txt"));
        assert!(wildcard("a*b*c", "aXXbYYc"));
    }
}
