//! Words the command line reads and writes for things in Quayside: engines, sizes, times.

use super::{Failure, args};
use crate::engine::model::EngineKind;

/// An engine as `quayside engine use` and `--json` name it.
pub fn engine_id(kind: EngineKind) -> &'static str {
    match kind {
        EngineKind::Wslc => "wslc",
        EngineKind::Docker => "docker",
        EngineKind::Podman => "podman",
        EngineKind::Apple => "apple",
        EngineKind::WindowsContainers => "windows",
    }
}

/// The ids of the engines this OS can run. Windows containers also need their Labs flag on.
pub const HERE: &[&str] = if cfg!(windows) {
    &["wslc", "docker", "podman", "windows"]
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    &["docker", "podman", "apple"]
} else {
    &["docker", "podman"]
};

/// The engine a person means: its id, its name in Quayside, or a common short form.
pub fn engine_named(word: &str) -> Result<EngineKind, Failure> {
    let key: String = word.trim().to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let kind = match key.as_str() {
        "wslc" | "wsl" | "wslcontainers" => Some(EngineKind::Wslc),
        "docker" | "dockerengine" | "dockerd" => Some(EngineKind::Docker),
        "podman" => Some(EngineKind::Podman),
        "apple" | "container" | "applecontainers" | "applecontainer" => Some(EngineKind::Apple),
        "windows" | "windowscontainers" | "windowscontainer" | "wcow" => Some(EngineKind::WindowsContainers),
        _ => None,
    };
    let Some(kind) = kind else {
        let shown: String = word.chars().filter(|c| !c.is_control()).take(40).collect();
        let failure = Failure::usage(format!("{shown} isn't an engine Quayside knows. Use {}.", args::list_or(HERE)));
        return Err(match args::closest(word, HERE.iter().copied()) {
            Some(near) => failure.with_hint(format!("Did you mean {near}?")),
            None => failure,
        });
    };
    if !EngineKind::HERE.contains(&kind) {
        let only = match kind {
            EngineKind::Wslc | EngineKind::WindowsContainers => "only on Windows",
            EngineKind::Apple => "only on Macs with Apple silicon",
            _ => "not here",
        };
        return Err(Failure::unsupported(format!("{} runs {only}.", kind.display_name())));
    }
    if kind == EngineKind::WindowsContainers && !crate::engine::windows::listed() {
        return Err(Failure::unsupported(crate::features::refusal(crate::features::FeatureId::WindowsContainers)));
    }
    Ok(kind)
}

/// Bytes as people read them: 512 B, 3.4 KB, 1.2 GB.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

/// "1 container", "3 containers"
pub fn count(n: u64, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_are_known_by_their_id_name_or_short_form() {
        assert_eq!(engine_named("docker").unwrap(), EngineKind::Docker);
        assert_eq!(engine_named("Docker Engine").unwrap(), EngineKind::Docker);
        assert_eq!(engine_named(" PODMAN ").unwrap(), EngineKind::Podman);
        let unknown = engine_named("dokcer").unwrap_err();
        assert_eq!(unknown.exit_code(), 2);
        assert_eq!(unknown.hint.as_deref(), Some("Did you mean docker?"));
        if cfg!(windows) {
            assert_eq!(engine_named("WSL Containers").unwrap(), EngineKind::Wslc);
            assert_eq!(engine_named("apple").unwrap_err().message, "Apple Containers runs only on Macs with Apple silicon.");
            assert_eq!(engine_named("apple").unwrap_err().exit_code(), 6);
        } else {
            assert_eq!(engine_named("wsl").unwrap_err().message, "WSL Containers runs only on Windows.");
        }
        for kind in EngineKind::HERE {
            match engine_named(engine_id(*kind)) {
                Ok(named) => assert_eq!(named, *kind, "every id reads back"),
                Err(off) => assert!(*kind == EngineKind::WindowsContainers && !crate::engine::windows::listed(), "{}", off.message),
            }
            assert!(HERE.contains(&engine_id(*kind)));
        }
        assert_eq!(HERE.len(), EngineKind::HERE.len());
    }

    #[test]
    fn sizes_read_like_the_app_shows_them() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(3_650_722_201), "3.4 GB");
        assert_eq!(size(250 << 20), "250 MB");
        assert_eq!(count(1, "image", "images"), "1 image");
        assert_eq!(count(3, "image", "images"), "3 images");
    }
}
