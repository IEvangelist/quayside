//! The walk behind Containerize a Folder: what a project holds, read fast enough to run on any
//! folder someone picks. It honors `.gitignore` (the folder's own and any in the folders it enters)
//! and `.dockerignore`, never enters folders of installed packages, build output or editor state,
//! stops at a depth and an entry count, reads no file contents besides the ignore files, and
//! doesn't follow links.

use std::{
    collections::VecDeque,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::watch::ignore::Patterns;

/// How many folders deep the walk goes below the one picked.
pub const MAX_DEPTH: usize = 4;
/// How many entries it reads before it stops.
pub const MAX_ENTRIES: usize = 20_000;
const MAX_IGNORE_BYTES: u64 = 256 << 10;

/// Folders the walk notes but never enters: installed packages, build output, caches and editor
/// state. Their contents say nothing about the stack, and they're where the files are.
pub const HEAVY: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    "target",
    "bin",
    "obj",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".gradle",
    "vendor",
    "coverage",
    ".idea",
    ".vs",
    ".vscode",
    ".cache",
    ".terraform",
    "tmp",
    "log",
];

/// What the walk found.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tree {
    /// Files the ignore files keep, relative to the folder and `/`-separated, shallowest first.
    pub files: Vec<String>,
    /// Every folder seen, including the ones the walk noted but didn't enter or that are ignored.
    pub dirs: Vec<String>,
    /// Files at the top of the folder that an ignore file leaves out, such as `.env`.
    pub ignored: Vec<String>,
    /// Entries read.
    pub scanned: usize,
    /// Whether the walk stopped at `MAX_ENTRIES`.
    pub truncated: bool,
}

impl Tree {
    /// Whether the walk found this file (a path relative to the folder).
    pub fn has(&self, path: &str) -> bool {
        self.files.iter().any(|f| f == path)
    }

    /// Whether the folder holds this folder, entered or not.
    pub fn has_dir(&self, path: &str) -> bool {
        self.dirs.iter().any(|d| d == path)
    }

    /// Files at the top of the folder, ignored ones included.
    pub fn top_files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().chain(self.ignored.iter()).map(String::as_str).filter(|f| !f.contains('/'))
    }
}

fn read_small(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|f| f.take(MAX_IGNORE_BYTES).read_to_end(&mut bytes)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// `.gitignore` lines as `.dockerignore` patterns, for the ignore file in the folder `prefix`
/// (empty, or ending in `/`). Git matches a name without a slash at any depth below its file, so
/// it gets `**/`; one with a slash is anchored to the file's folder.
pub fn git_patterns(text: &str, prefix: &str) -> Vec<String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|raw| {
            let line = raw.trim_end_matches('\r').trim_end();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (negated, body) = match line.strip_prefix('!') {
                Some(rest) => ("!", rest),
                None => ("", line.strip_prefix('\\').unwrap_or(line)),
            };
            let body = body.trim_end_matches('/');
            if body.is_empty() {
                return None;
            }
            let anchored = body.starts_with('/') || body.contains('/');
            let body = body.trim_start_matches('/');
            Some(if anchored || body.starts_with("**") { format!("{negated}{prefix}{body}") } else { format!("{negated}{prefix}**/{body}") })
        })
        .collect()
}

/// Walks `root` breadth first, as the module says.
pub fn walk(root: &Path) -> Tree {
    let mut tree = Tree::default();
    let mut git_lines: Vec<String> = read_small(&root.join(".gitignore")).map(|t| git_patterns(&t, "")).unwrap_or_default();
    let mut git = Patterns::new(&git_lines);
    let docker = read_small(&root.join(".dockerignore")).map(|t| Patterns::parse(&t)).unwrap_or_default();
    let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::from([(root.to_path_buf(), String::new(), 0)]);
    while let Some((dir, rel, depth)) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut children: Vec<(String, fs::FileType)> =
            entries.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?))).collect();
        children.sort_by(|a, b| a.0.cmp(&b.0));
        if depth > 0
            && children.iter().any(|(n, t)| n == ".gitignore" && t.is_file())
            && let Some(text) = read_small(&dir.join(".gitignore"))
        {
            git_lines.extend(git_patterns(&text, &format!("{rel}/")));
            git = Patterns::new(&git_lines);
        }
        for (name, kind) in children {
            tree.scanned += 1;
            if tree.scanned > MAX_ENTRIES {
                tree.truncated = true;
                return tree;
            }
            if kind.is_symlink() {
                continue;
            }
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let ignored = git.excludes(&path) || docker.excludes(&path);
            if kind.is_dir() {
                tree.dirs.push(path.clone());
                if !ignored && depth + 1 < MAX_DEPTH && !HEAVY.contains(&name.as_str()) {
                    queue.push_back((dir.join(&name), path, depth + 1));
                }
            } else if kind.is_file() {
                if !ignored {
                    tree.files.push(path);
                } else if depth == 0 {
                    tree.ignored.push(path);
                }
            }
        }
    }
    tree
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-walk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(root: &Path, path: &str) {
        let at = root.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, "x").unwrap();
    }

    #[test]
    fn gitignore_names_match_at_any_depth_and_slashes_anchor() {
        let lines = git_patterns("# c\nnode_modules/\n/secret.txt\ndocs/*.md\n!keep.log\n*.log\n\\#hash\n", "web/");
        assert_eq!(lines, ["web/**/node_modules", "web/secret.txt", "web/docs/*.md", "!web/**/keep.log", "web/**/*.log", "web/**/#hash"]);
        let p = Patterns::new(git_patterns("*.log\n!keep.log\nbuild/\n/top.txt\n", ""));
        assert!(p.excludes("a/b/debug.log"));
        assert!(!p.excludes("keep.log"), "a later ! brings it back");
        assert!(p.excludes("x/build/out.js"));
        assert!(p.excludes("top.txt"));
        assert!(!p.excludes("sub/top.txt"), "a leading slash anchors it");
    }

    #[test]
    fn honors_ignore_files_skips_heavy_folders_and_stops_at_its_depth() {
        let root = temp("honor");
        for f in [
            "package.json",
            "src/index.js",
            "src/lib/a.js",
            "a/b/c/d/deep.txt",
            "a/b/c/shallow.txt",
            "node_modules/x/index.js",
            "logs/app.log",
            "web/gen/out.js",
            "web/keep.js",
        ] {
            touch(&root, f);
        }
        fs::write(root.join(".gitignore"), "*.log\n.env\n").unwrap();
        fs::write(root.join("web/.gitignore"), "gen/\n").unwrap();
        fs::write(root.join(".dockerignore"), "a/b/c/shallow.txt\n").unwrap();
        fs::write(root.join(".env"), "A=1").unwrap();
        let tree = walk(&root);
        assert!(tree.has("package.json") && tree.has("src/lib/a.js") && tree.has("web/keep.js"));
        assert!(!tree.has("logs/app.log"), "the root .gitignore leaves it out");
        assert!(!tree.has("web/gen/out.js"), "a nested .gitignore leaves it out");
        assert!(!tree.has("a/b/c/shallow.txt"), ".dockerignore leaves it out");
        assert!(!tree.has("a/b/c/d/deep.txt"), "past the depth");
        assert!(!tree.has("node_modules/x/index.js") && tree.has_dir("node_modules"), "noted, not entered");
        assert_eq!(tree.ignored, [".env"], "ignored files at the top are still known");
        assert!(tree.top_files().any(|f| f == ".env"));
        assert!(!tree.truncated);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stops_reading_at_the_entry_cap() {
        let root = temp("cap");
        for i in 0..(MAX_ENTRIES + 10) / 1000 + 1 {
            let dir = root.join(format!("d{i}"));
            fs::create_dir_all(&dir).unwrap();
            for j in 0..1000 {
                fs::write(dir.join(format!("f{j}.txt")), "").unwrap();
            }
        }
        let tree = walk(&root);
        assert!(tree.truncated);
        assert_eq!(tree.scanned, MAX_ENTRIES + 1);
        let _ = fs::remove_dir_all(&root);
    }
}
