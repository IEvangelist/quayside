//! Creating a new, empty Dockerfile (docs/specs/dockerfile-editor.md, "New Dockerfile"). The window
//! asks where with the system's Save dialog, Quayside writes an empty file there, and the editor
//! opens on it, where completion helps write it.

use std::path::Path;

use serde::Serialize;

use super::{Check, check_file, scaffold};
use crate::engine::error::{EngineError, EngineResult};

/// The longest name a new Dockerfile can have.
const MAX_NAME: usize = 128;

/// Endings a system opens by running something, which a `Dockerfile.<name>` mustn't take.
const RUNNABLE: [&str; 44] = [
    "app", "bash", "bat", "cmd", "com", "command", "cpl", "csh", "desktop", "exe", "fish", "hta", "inf", "jar", "js", "jse", "ksh", "lnk", "msc", "msi", "msp",
    "pif", "pl", "plist", "ps1", "psd1", "psm1", "py", "pyw", "rb", "reg", "scf", "scr", "service", "sh", "url", "vb", "vbe", "vbs", "ws", "wsc", "wsf", "wsh",
    "zsh",
];

/// What creating a Dockerfile did.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Created {
    /// The empty Dockerfile is in the folder, checked.
    Created { check: Box<Check> },
    /// The folder has something by that name already, so nothing was written.
    Exists { path: String },
}

fn is_device(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit())
}

/// Why `name` can't be a new Dockerfile's name, if it can't: `Dockerfile`, `Containerfile`,
/// `Dockerfile.<name>` or `<name>.Dockerfile`, in letters, numbers, dots, dashes and underscores,
/// never a Windows device's name and never an ending a system runs.
fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Name the Dockerfile.".into());
    }
    if name.len() > MAX_NAME || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Some("Quayside names files with letters, numbers, dots, dashes and underscores only.".into());
    }
    let lower = name.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();
    let named = |p: &str| p == "dockerfile" || p == "containerfile";
    let ending = parts[parts.len() - 1];
    if parts.contains(&"") || (!named(parts[0]) && !named(ending)) || ending == "dockerignore" {
        return Some(format!(
            "{name} isn't a Dockerfile's name. Use Dockerfile or Containerfile, or add to that name, as in Dockerfile.dev or api.Dockerfile."
        ));
    }
    if is_device(parts[0]) {
        return Some(format!("Windows keeps {} for a device, so Quayside won't name a file {name}.", parts[0].to_ascii_uppercase()));
    }
    if !named(ending) && RUNNABLE.contains(&ending) {
        return Some(format!("A file ending in .{ending} can run as a program, so Quayside won't create {name}."));
    }
    None
}

/// Creates an empty `name` in `folder`. Nothing that's there already is replaced.
pub fn create(folder: &Path, name: &str) -> EngineResult<Created> {
    let folder = scaffold::checked_folder(folder)?;
    if let Some(problem) = name_problem(name) {
        return Err(EngineError::InvalidInput(problem));
    }
    let path = folder.join(name);
    if path.symlink_metadata().is_ok() {
        return Ok(Created::Exists { path: path.to_string_lossy().into_owned() });
    }
    crate::persist::write_atomic(&path, b"").map_err(|e| EngineError::Io(format!("Quayside couldn't create {name}: {e}")))?;
    Ok(Created::Created { check: Box::new(check_file(&path, None)?) })
}

/// Creates an empty Dockerfile in a folder. A file that's there already is left alone.
#[crate::telemetry::command]
pub async fn craft_dockerfile_create(folder: String, name: String) -> EngineResult<Created> {
    super::joined(tauri::async_runtime::spawn_blocking(move || create(Path::new(&folder), &name)).await)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-new-dockerfile-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_follow_the_cases_in_the_fixture() {
        let cases: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dockerfile-names/cases.json")).unwrap())
                .unwrap();
        for name in cases["valid"].as_array().unwrap() {
            let name = name.as_str().unwrap();
            assert_eq!(name_problem(name), None, "{name}");
        }
        for (why, names) in cases["invalid"].as_object().unwrap() {
            for name in names.as_array().unwrap() {
                let name = name.as_str().unwrap();
                assert!(name_problem(name).is_some(), "{name:?} should be refused ({why})");
            }
        }
        assert!(name_problem(&format!("Dockerfile.{}", "a".repeat(MAX_NAME))).is_some());
    }

    /// Create writes an empty file once, never replaces what's there, and refuses what isn't a
    /// Dockerfile's name before writing anything.
    #[test]
    fn create_writes_an_empty_file_once_and_never_replaces_what_is_there() {
        let dir = temp("create");
        let Created::Created { check } = create(&dir, "Dockerfile").unwrap() else { panic!("Dockerfile wasn't created") };
        assert_eq!(fs::read_to_string(dir.join("Dockerfile")).unwrap(), "");
        assert_eq!(Path::new(&check.path), dir.join("Dockerfile"));

        fs::write(dir.join("Dockerfile"), "FROM scratch\n").unwrap();
        let again = create(&dir, "Dockerfile").unwrap();
        assert_eq!(again, Created::Exists { path: dir.join("Dockerfile").to_string_lossy().into_owned() });
        assert_eq!(fs::read_to_string(dir.join("Dockerfile")).unwrap(), "FROM scratch\n", "left as it was");

        fs::create_dir_all(dir.join("Containerfile")).unwrap();
        assert!(matches!(create(&dir, "Containerfile").unwrap(), Created::Exists { .. }), "a folder by that name is there too");

        for name in ["Dockerfile.bat", "..\\Dockerfile", "../Dockerfile", "notes.txt", "NUL.Dockerfile", "Dockerfile.dockerignore"] {
            assert!(create(&dir, name).is_err(), "{name}");
        }
        assert!(create(Path::new("relative"), "Dockerfile").is_err());
        assert!(create(&dir.join("missing"), "Dockerfile").is_err());

        let mut left_over: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left_over.sort();
        assert_eq!(left_over, ["Containerfile", "Dockerfile"], "nothing refused was written, and no temporary file stayed");
        let _ = fs::remove_dir_all(&dir);
    }
}
