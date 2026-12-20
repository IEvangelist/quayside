//! Browsing and copying files inside containers. Listing runs a small POSIX script through
//! `exec`; transfers use each engine's `cp`.

use serde::Serialize;

use super::{
    ACTION_TIMEOUT, Backend, QUERY_TIMEOUT,
    cli::operand,
    error::{EngineError, EngineResult},
    strings, wsl_path,
};

/// Prints one `isDir/contents/type/size/mtime/mode/name` record per entry. `/` can't appear in a
/// file name, so it's a safe separator; only the name may contain anything else. `contents` is 1
/// when a folder has anything in it, 0 when it's empty, 2 when it can't be read; globbing keeps
/// that check inside the shell rather than a process per folder.
pub const LIST_SCRIPT: &str = r#"cd -- "$1" || exit 2
has() { for c in "$1"/* "$1"/.[!.]* "$1"/..?*; do { [ -e "$c" ] || [ -L "$c" ]; } && return 0; done; return 1; }
for f in .[!.]* ..?* *; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  d=0; e=0
  if [ -d "$f" ]; then d=1; if [ ! -r "$f" ] || [ ! -x "$f" ]; then e=2; elif has "$f"; then e=1; fi; fi
  printf '%s/%s/' "$d" "$e"; stat -c '%F/%s/%Y/%A/%n' -- "$f"
done"#;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    /// True for directories and for links that point at one.
    pub is_dir: bool,
    /// For folders: whether they're empty, or unreadable, so the UI can say so before opening one.
    pub contents: FolderContents,
    pub size: u64,
    pub modified: Option<i64>,
    pub mode: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FolderContents {
    Some,
    Empty,
    Unreadable,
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
            let mut parts = line.splitn(7, '/');
            let is_dir = parts.next()? == "1";
            let contents = match parts.next()? {
                "0" if is_dir => FolderContents::Empty,
                "2" => FolderContents::Unreadable,
                _ => FolderContents::Some,
            };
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
            (!name.is_empty()).then_some(FileEntry { name, kind, is_dir, contents, size, modified, mode })
        })
        .collect();
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    entries
}

/// The most any preview reads, whatever the UI asks for.
pub const MAX_PREVIEW_BYTES: u64 = 32 << 20;

/// How much of a file a preview reads: what was asked for, never more than `MAX_PREVIEW_BYTES`.
pub fn preview_limit(requested: u64) -> u64 {
    requested.min(MAX_PREVIEW_BYTES)
}

/// Runs a preview read, holding the result to `limit` even if the image's `head` ignores it.
pub(super) async fn read_preview(backend: &Backend, args: Vec<String>, limit: u64, path: &str) -> EngineResult<Vec<u8>> {
    let mut bytes = super::cli::run_bytes(&backend.exe, &backend.argv(args), QUERY_TIMEOUT).await.map_err(|e| read_error(e, path))?;
    bytes.truncate(limit as usize);
    Ok(bytes)
}

pub fn read_error(e: EngineError, path: &str) -> EngineError {
    let text = e.to_string().to_lowercase();
    if text.contains("is a directory") {
        EngineError::InvalidInput(format!("{path} is a folder."))
    } else if text.contains("no such file") {
        EngineError::InvalidInput(format!("{path} no longer exists."))
    } else if text.contains("permission denied") {
        EngineError::InvalidInput(format!("The container doesn't allow reading {path}."))
    } else if text.contains("executable file not found") {
        EngineError::Unsupported("This image has no `head` command, so Quayside can't preview its files. Download the file instead.".into())
    } else {
        e
    }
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
        Ok(if !self.in_wsl() { path } else { wsl_path(&path) })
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
                    EngineError::Unsupported("This image has no shell, so Quayside can't list its files.".into())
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
            destination.push(if cfg!(windows) && !self.in_wsl() { '\\' } else { '/' });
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

    /// Extracts a tar archive at the container's root (`cp - <id>:/`), so one call carries any
    /// number of files to wherever their paths in the archive say. WSL Containers, Docker and
    /// Podman all read the archive from stdin.
    pub async fn copy_archive(&self, id: &str, archive: Vec<u8>) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let args = self.argv(vec!["cp".into(), "-".into(), format!("{id}:/")]);
        super::cli::run_with_input(&self.exe, &args, &archive, ACTION_TIMEOUT).await.map(drop)
    }

    /// Reads at most `limit` bytes from the start of a container file, for previews.
    pub async fn read_file(&self, id: &str, path: &str, limit: u64) -> EngineResult<Vec<u8>> {
        let id = operand(id, "container")?;
        let path = container_path(path)?;
        let limit = preview_limit(limit);
        let args = vec!["exec".into(), id, "head".into(), "-c".into(), limit.to_string(), "--".into(), path.clone()];
        read_preview(self, args, limit, &path).await
    }

    pub async fn delete_file(&self, id: &str, path: &str) -> EngineResult<()> {
        let id = operand(id, "container")?;
        let path = container_path(path)?;
        if path == "/" {
            return Err(EngineError::InvalidInput("Quayside won't delete the container's root folder.".into()));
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
        let out = "0/0/regular file/8/1776231666/-rw-r--r--/b file.txt\n1/1/directory/4096/1776269392/drwxr-xr-x/apk\n1/1/symbolic link/7/1/lrwxrwxrwx/lib64\n0/0/regular empty file/0/1/-rw-r--r--/A\n1/0/directory/4096/1/drwxr-xr-x/empty\n1/2/directory/4096/1/drwx------/root\n";
        let entries = parse_listing(out);
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["apk", "empty", "lib64", "root", "A", "b file.txt"]);
        assert_eq!(entries[0].contents, FolderContents::Some);
        assert_eq!(entries[1].contents, FolderContents::Empty);
        assert_eq!(entries[3].contents, FolderContents::Unreadable);
        assert_eq!(entries[4].contents, FolderContents::Some);
        assert_eq!(entries[2].kind, FileKind::Link);
        assert!(entries[2].is_dir);
        assert_eq!(entries[4].kind, FileKind::File);
        assert_eq!(entries[5].size, 8);
    }

    #[test]
    fn container_paths_are_absolute_and_normalized() {
        assert_eq!(container_path("/etc/../var//log/.").unwrap(), "/var/log");
        assert_eq!(container_path("/../..").unwrap(), "/");
        assert!(container_path("etc").is_err());
        assert!(container_path("/a\nb").is_err());
    }

    #[test]
    fn previews_never_read_past_the_maximum() {
        assert_eq!(preview_limit(4096), 4096);
        assert_eq!(preview_limit(u64::MAX), MAX_PREVIEW_BYTES);
    }
}
