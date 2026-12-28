//! `~/.quayside/relay.conf`: which `quayside.exe` the relay starts and for which distro. Quayside
//! writes it when it sets a distro up, and again when it moves or updates.

use std::time::Duration;

/// How long the bridge stays up with no connections before the relay lets it go.
pub const IDLE: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Conf {
    /// `quayside.exe` as the distro sees it, such as `/mnt/c/Program Files/Quayside/quayside.exe`.
    pub bridge: String,
    pub distro: String,
    /// Another pipe than Quayside's own, for the live tests' private endpoint.
    pub pipe: Option<String>,
    /// Docker Engine in Quayside's own distro, straight through `/mnt/wsl` while it's the engine.
    pub fast_path: bool,
    pub idle: Duration,
}

impl Default for Conf {
    fn default() -> Self {
        Self { bridge: String::new(), distro: String::new(), pipe: None, fast_path: true, idle: IDLE }
    }
}

const HEADER: &str = "# Written by Quayside, which replaces it when it sets this distro up again.\n";

/// The file's text. Values can't hold line breaks; `valid_value` checks them first.
pub fn format(conf: &Conf) -> String {
    let mut text = format!("{HEADER}bridge={}\ndistro={}\n", conf.bridge, conf.distro);
    if let Some(pipe) = &conf.pipe {
        text.push_str(&format!("pipe={pipe}\n"));
    }
    if !conf.fast_path {
        text.push_str("fast-path=off\n");
    }
    if conf.idle != IDLE {
        text.push_str(&format!("idle-seconds={}\n", conf.idle.as_secs()));
    }
    text
}

pub fn parse(text: &str) -> Conf {
    let mut conf = Conf::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim().to_string();
        match key.trim() {
            "bridge" => conf.bridge = value,
            "distro" => conf.distro = value,
            "pipe" if !value.is_empty() => conf.pipe = Some(value),
            "fast-path" => conf.fast_path = value != "off",
            "idle-seconds" => conf.idle = value.parse().map(Duration::from_secs).unwrap_or(IDLE),
            _ => {}
        }
    }
    conf
}

/// A value the file can hold: one line, no control characters.
pub fn valid_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control) && value.trim() == value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_reads_back() {
        let conf = Conf { bridge: "/mnt/c/Program Files/Quayside/quayside.exe".into(), distro: "Ubuntu-24.04".into(), ..Default::default() };
        let text = format(&conf);
        assert!(text.starts_with('#') && !text.contains("pipe=") && !text.contains("fast-path"), "{text}");
        assert_eq!(parse(&text), conf);
        let test = Conf { pipe: Some(r"\\.\pipe\quayside-docker-live-1".into()), fast_path: false, idle: Duration::from_secs(2), ..conf };
        assert_eq!(parse(&format(&test)), test);
    }

    #[test]
    fn unknown_and_broken_lines_are_skipped() {
        let conf = parse("bridge = /x/quayside.exe\nnonsense\nfuture=1\nidle-seconds=soon\n\n# note\ndistro=Debian\n");
        assert_eq!((conf.bridge.as_str(), conf.distro.as_str(), conf.idle), ("/x/quayside.exe", "Debian", IDLE));
        assert!(conf.fast_path);
    }

    #[test]
    fn values_stay_on_one_line() {
        assert!(valid_value("/mnt/c/Program Files/Quayside/quayside.exe"));
        assert!(!valid_value("a\nb") && !valid_value("") && !valid_value(" padded"));
    }
}
