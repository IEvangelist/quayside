//! What the Dockerfile editor's completion asks the backend: files and folders in the build folder
//! for COPY and ADD (docs/specs/dockerfile-editor.md, "Completion"). One folder level at a time,
//! each entry marked when `.dockerignore` leaves it out, and never anything outside the build
//! folder: `..`, absolute paths and links that lead out are refused or left out.

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use serde::Serialize;

use super::context::Ignore;
use crate::engine::error::{EngineError, EngineResult};

/// The most entries one listing returns.
const MAX_ENTRIES: usize = 500;
/// How many entries a listing reads before it stops sorting and says there are more.
const MAX_READ: usize = 20_000;
const MAX_IGNORE_BYTES: u64 = 256 << 10;

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextEntry {
    pub name: String,
    pub dir: bool,
    /// `.dockerignore` leaves it out of the build.
    pub ignored: bool,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContextListing {
    /// Folders first, then files, each by name.
    pub entries: Vec<ContextEntry>,
    /// The folder holds more than the listing shows.
    pub truncated: bool,
}

/// `dir` as `/`-separated parts, or why it isn't a folder inside the build folder.
fn relative_parts(dir: &str) -> EngineResult<Vec<String>> {
    let refused = || EngineError::InvalidInput("That folder isn't inside the build folder.".into());
    let normalized = dir.trim().replace('\\', "/");
    if normalized.starts_with('/') || Path::new(dir.trim()).is_absolute() {
        return Err(refused());
    }
    let mut parts = Vec::new();
    for part in Path::new(&normalized).components() {
        match part {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(refused()),
        }
    }
    Ok(parts)
}

fn read_ignore(root: &Path) -> Ignore {
    let mut bytes = Vec::new();
    match fs::File::open(root.join(".dockerignore")).and_then(|f| f.take(MAX_IGNORE_BYTES).read_to_end(&mut bytes)) {
        Ok(_) => Ignore::parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => Ignore::default(),
    }
}

/// Whether an entry is a folder, following a link only while it stays inside `root`. `None` for a
/// link that leads out of the build folder, or one that leads nowhere.
fn entry_kind(entry: &fs::DirEntry, root: &Path) -> Option<bool> {
    let kind = entry.file_type().ok()?;
    if !kind.is_symlink() {
        return Some(kind.is_dir());
    }
    let target = fs::canonicalize(entry.path()).ok()?;
    target.starts_with(root).then(|| target.is_dir())
}

/// One folder level of the build folder `context`, at `dir` inside it.
pub fn list(context: &Path, dir: &str) -> EngineResult<ContextListing> {
    if !context.is_absolute() {
        return Err(EngineError::InvalidInput("The build folder needs a full path.".into()));
    }
    let root = fs::canonicalize(context).map_err(|_| EngineError::InvalidInput(format!("There's no folder at {}.", context.display())))?;
    if !root.is_dir() {
        return Err(EngineError::InvalidInput(format!("{} isn't a folder.", context.display())));
    }
    let parts = relative_parts(dir)?;
    let joined: PathBuf = parts.iter().fold(root.clone(), |p, part| p.join(part));
    let Ok(target) = fs::canonicalize(&joined) else {
        // A folder that isn't there yet (the person is still typing its name) has nothing to list.
        return Ok(ContextListing::default());
    };
    if !target.starts_with(&root) {
        return Err(EngineError::InvalidInput("That folder isn't inside the build folder.".into()));
    }
    if !target.is_dir() {
        return Ok(ContextListing::default());
    }
    let ignore = read_ignore(&root);
    let prefix = parts.join("/");
    let reader = fs::read_dir(&target).map_err(|e| EngineError::Io(format!("Couldn't read {}: {e}", target.display())))?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for (seen, entry) in reader.flatten().enumerate() {
        if seen >= MAX_READ {
            truncated = true;
            break;
        }
        let Some(dir) = entry_kind(&entry, &root) else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        entries.push(ContextEntry { ignored: ignore.excludes(&path), name, dir });
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
    if entries.len() > MAX_ENTRIES {
        entries.truncate(MAX_ENTRIES);
        truncated = true;
    }
    Ok(ContextListing { entries, truncated })
}

/// Files and folders one level inside the build folder, for COPY and ADD sources in the editor.
#[crate::telemetry::command]
pub async fn craft_context_paths(context: String, dir: String) -> EngineResult<ContextListing> {
    tauri::async_runtime::spawn_blocking(move || list(Path::new(&context), &dir)).await.map_err(|e| EngineError::Io(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-complete-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(listing: &ContextListing) -> Vec<(&str, bool, bool)> {
        listing.entries.iter().map(|e| (e.name.as_str(), e.dir, e.ignored)).collect()
    }

    #[test]
    fn lists_folders_first_and_marks_what_dockerignore_leaves_out() {
        let dir = temp("list");
        for d in ["src/generated", "node_modules/react", "docs"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        for f in ["package.json", "README.md", ".env", "src/index.ts", "src/generated/api.ts"] {
            fs::write(dir.join(f), "x").unwrap();
        }
        fs::write(dir.join(".dockerignore"), "node_modules\n.env\nsrc/generated\n*.md\n").unwrap();
        let top = list(&dir, "").unwrap();
        assert_eq!(
            names(&top),
            [
                ("docs", true, false),
                ("node_modules", true, true),
                ("src", true, false),
                (".dockerignore", false, false),
                (".env", false, true),
                ("package.json", false, false),
                ("README.md", false, true)
            ]
        );
        assert!(!top.truncated);
        assert_eq!(names(&list(&dir, "./src").unwrap()), [("generated", true, true), ("index.ts", false, false)]);
        assert_eq!(names(&list(&dir, "src\\generated").unwrap()), [("api.ts", false, true)]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_folders_outside_the_build_folder() {
        let dir = temp("escape");
        fs::create_dir_all(dir.join("app")).unwrap();
        let context = dir.join("app");
        for bad in ["..", "../app", "src/../../etc", "/etc", "\\Windows"] {
            assert!(matches!(list(&context, bad), Err(EngineError::InvalidInput(_))), "{bad} should be refused");
        }
        #[cfg(windows)]
        assert!(matches!(list(&context, "C:\\Windows"), Err(EngineError::InvalidInput(_))));
        assert!(matches!(list(Path::new("relative/app"), ""), Err(EngineError::InvalidInput(_))));
        assert_eq!(list(&context, "not-there-yet").unwrap(), ContextListing::default(), "a folder still being typed lists nothing");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaves_out_links_that_lead_outside() {
        let dir = temp("links");
        let context = dir.join("app");
        fs::create_dir_all(context.join("inside")).unwrap();
        fs::create_dir_all(dir.join("secrets")).unwrap();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(dir.join("secrets"), context.join("out")).is_ok()
            && std::os::unix::fs::symlink(context.join("inside"), context.join("in")).is_ok();
        // Windows needs Developer Mode or administrator rights for links; without them there's nothing to test.
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(dir.join("secrets"), context.join("out")).is_ok()
            && std::os::windows::fs::symlink_dir(context.join("inside"), context.join("in")).is_ok();
        if made {
            assert_eq!(names(&list(&context, "").unwrap()), [("in", true, false), ("inside", true, false)]);
            assert!(matches!(list(&context, "out"), Err(EngineError::InvalidInput(_))), "listing through a link that leads out is refused");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stops_at_five_hundred_entries_with_folders_first() {
        let dir = temp("many");
        for i in 0..520 {
            fs::write(dir.join(format!("file-{i:03}.txt")), "").unwrap();
        }
        fs::create_dir_all(dir.join("zz-folder")).unwrap();
        let listing = list(&dir, "").unwrap();
        assert_eq!(listing.entries.len(), MAX_ENTRIES);
        assert!(listing.truncated);
        assert_eq!(listing.entries[0].name, "zz-folder");
        let _ = fs::remove_dir_all(&dir);
    }
}
