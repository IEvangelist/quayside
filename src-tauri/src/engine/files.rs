//! Browsing and copying files inside containers. Listing runs a small POSIX script through
//! `exec`; transfers use each engine's `cp`.

use serde::Serialize;

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    strings, wsl_path,
};

/// Prints one `isDir/type/size/mtime/mode/name` record per entry. `/` can't appear in a file
/// name, so it's a safe separator; only the name may contain anything else.
pub const LIST_SCRIPT: &str = r#"cd -- "$1" || exit 2
for f in .[!.]* ..?* *; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  d=0; [ -d "$f" ] && d=1
  printf '%s/' "$d"; stat -c '%F/%s/%Y/%A/%n' -- "$f"
done"#;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    /// True for directories and for links that point at one.
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<i64>,
    pub mode: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    File,
    Directory,
    Link,
    Other,
}

pub fn parse_listing(out: &str) -> Vec<FileEntry> {
    let mut entries: Vec<FileEntry> = out
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(6, '/');
            let is_dir = parts.next()? == "1";
            let kind = match parts.next()? {
                "directory" => FileKind::Directory,
                "symbolic link" => FileKind::Link,
                t if t.contains("file") => FileKind::File,
                _ => FileKind::Other,
            };
            let size = parts.next()?.parse().unwrap_or(0);
            let modified = parts.next()?.parse().ok();
            let mode = parts.next()?.to_string();
            let name = parts.next()?.to_string();
            (!name.is_empty()).then_some(FileEntry { name, kind, is_dir, size, modified, mode })
        })
        .collect();
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    entries
}

/// Accepts absolute container paths only; normalizes `.`/`..` so the UI can't escape `/`.
pub fn container_path(path: &str) -> EngineResult<String> {
    let path = path.trim();
    if !path.starts_with('/') || path.chars().any(|c| c.is_control()) || path.len() > 4096 {
        return Err(EngineError::InvalidInput("Use an absolute path inside the container, like /app.".into()));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

impl Backend {
    fn local_path(&self, path: &str) -> EngineResult<String> {
        let path = operand(path, "file location")?;
        Ok(if self.prefix.is_empty() { path } else { wsl_path(&path) })
    }

    pub async fn list_files(&self, id: &str, path: &str) -> EngineResult<Vec<FileEntry>> {
        let id = operand(id, "container")?;
        let path = container_path(path)?;
        let args = vec!["exec".into(), id, "sh".into(), "-c".into(), LIST_SCRIPT.into(), "sh".into(), path.clone()];
        match self.run(args, QUERY_TIMEOUT).await {
            Ok(out) => Ok(parse_listing(&out)),
            Err(EngineError::Command { message, detail }) => {
                let text = format!("{message}\n{}", detail.as_deref().unwrap_or_default());
                let lower = text.to_lowercase();
                Err(if lower.contains("can't cd") {
                    EngineError::InvalidInput(format!("{path} doesn't exist in this container."))
                } else if lower.contains("executable file not found") || lower.contains("\"sh\"") {
                    EngineError::Unsupported("This image has no shell, so Berth can't list its files.".into())
                } else {
                    EngineError::Command { message, detail }
                })
            }
            Err(e) => Err(e),
        }
    }

    /// Copies a container file or folder to Windows. Folders land inside `destination`.
    pub async fn copy_from(&self, id: &str, path: &str, destination: &str, is_dir: bool) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let path = container_path(path)?;
        let mut destination = self.local_path(destination)?;
        if is_dir && !destination.ends_with(['\\', '/']) {
            destination.push(if self.prefix.is_empty() { '\\' } else { '/' });
        }
        self.run(vec!["cp".into(), format!("{id}:{path}"), destination], ACTION_TIMEOUT).await.map(drop)
    }

    /// Copies a Windows file or folder into a container folder.
    pub async fn copy_to(&self, id: &str, source: &str, directory: &str) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let source = self.local_path(source)?;
        let directory = container_path(directory)?;
        let target = if directory == "/" { "/".to_string() } else { format!("{directory}/") };
        self.run(vec!["cp".into(), source, format!("{id}:{target}")], ACTION_TIMEOUT).await.map(drop)
    }

    pub async fn delete_file(&self, id: &str, path: &str) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let path = container_path(path)?;
        if path == "/" {
            return Err(EngineError::InvalidInput("Berth won't delete the container's root folder.".into()));
        }
        let mut args = strings(&["exec"]);
        args.extend([id, "rm".into(), "-rf".into(), "--".into(), path]);
        self.run(args, ACTION_TIMEOUT).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_parses_names_with_spaces_and_sorts_folders_first() {
        let out = "0/regular file/8/1776231666/-rw-r--r--/b file.txt\n1/directory/4096/1776269392/drwxr-xr-x/apk\n1/symbolic link/7/1/lrwxrwxrwx/lib64\n0/regular empty file/0/1/-rw-r--r--/A\n";
        let entries = parse_listing(out);
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["apk", "lib64", "A", "b file.txt"]);
        assert_eq!(entries[1].kind, FileKind::Link);
        assert!(entries[1].is_dir);
        assert_eq!(entries[2].kind, FileKind::File);
        assert_eq!(entries[3].size, 8);
    }

    #[test]
    fn container_paths_are_absolute_and_normalized() {
        assert_eq!(container_path("/etc/../var//log/.").unwrap(), "/var/log");
        assert_eq!(container_path("/../..").unwrap(), "/");
        assert!(container_path("etc").is_err());
        assert!(container_path("/a\nb").is_err());
    }
}
