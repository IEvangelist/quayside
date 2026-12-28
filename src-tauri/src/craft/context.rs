//! What a Dockerfile's build context holds that matters to its checks: the `.dockerignore`
//! patterns, and folders that usually shouldn't be sent to the engine (`node_modules`, `.git`,
//! build output, virtual environments, local `.env` files). A `bin` folder only counts beside a
//! .NET project, since Node.js and Rails apps keep their scripts in one. The walk is shallow and
//! capped, reads no file contents besides `.dockerignore`, and doesn't follow links.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use regex::Regex;

/// How deep the walk looks for folders worth ignoring.
const MAX_DEPTH: usize = 3;
/// How many entries the walk reads before it stops.
const MAX_ENTRIES: usize = 5_000;
const MAX_IGNORE_BYTES: u64 = 256 << 10;

/// Names in a build context that are almost never wanted in an image, with why.
pub const NOTABLE: &[(&str, &str)] = &[
    (".git", "the repository's history"),
    ("node_modules", "installed packages the build should install itself"),
    (".venv", "a local Python environment"),
    ("venv", "a local Python environment"),
    ("__pycache__", "compiled Python files"),
    ("bin", "local build output"),
    ("obj", "local build output"),
    ("target", "local build output"),
    ("dist", "local build output"),
    (".next", "local build output"),
    (".vs", "editor settings"),
    (".vscode", "editor settings"),
    (".idea", "editor settings"),
    (".env", "local settings that often hold secrets"),
];

#[derive(Debug, Clone)]
pub struct Pattern {
    pub text: String,
    pub exclude: bool,
    re: Regex,
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.exclude == other.exclude
    }
}

/// Docker's `.dockerignore`: one pattern per line, `#` comments, `!` exceptions, `**` for any
/// number of folders, and the last matching pattern wins. A pattern that matches a folder also
/// matches everything inside it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ignore {
    pub patterns: Vec<Pattern>,
}

fn to_regex(pattern: &str) -> Option<Regex> {
    let mut out = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                if chars.get(i) == Some(&'/') {
                    i += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
                continue;
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => {
                let end = chars[i..].iter().position(|&c| c == ']').map(|p| p + i)?;
                let class: String = chars[i + 1..end].iter().collect();
                out.push('[');
                out.push_str(&class.replace('\\', "\\\\").replacen('!', "^", usize::from(class.starts_with('!'))));
                out.push(']');
                i = end;
            }
            '\\' if i + 1 < chars.len() => {
                i += 1;
                out.push_str(&regex::escape(&chars[i].to_string()));
            }
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    out.push('$');
    Regex::new(&out).ok()
}

/// Cleans a pattern the way Docker does: trims spaces, drops a leading `/` and `./`, collapses `//`.
fn clean(raw: &str) -> String {
    let mut p = raw.trim().replace('\\', "/");
    while let Some(rest) = p.strip_prefix("./") {
        p = rest.to_string();
    }
    let p = p.trim_start_matches('/').trim_end_matches('/').to_string();
    let mut out = String::new();
    for part in p.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(part);
    }
    out
}

impl Ignore {
    pub fn parse(text: &str) -> Self {
        let mut patterns = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (exclude, body) = match line.strip_prefix('!') {
                Some(rest) => (false, rest),
                None => (true, line),
            };
            let cleaned = clean(body);
            if cleaned.is_empty() {
                continue;
            }
            if let Some(re) = to_regex(&cleaned) {
                patterns.push(Pattern { text: line.to_string(), exclude, re });
            }
        }
        Self { patterns }
    }

    /// Whether `path` (relative to the context, `/`-separated) is left out of the build.
    pub fn excludes(&self, path: &str) -> bool {
        let path = clean(path);
        let mut prefixes: Vec<&str> = path.char_indices().filter(|&(_, c)| c == '/').map(|(i, _)| &path[..i]).collect();
        prefixes.push(&path);
        let mut excluded = false;
        for p in &self.patterns {
            if prefixes.iter().any(|candidate| p.re.is_match(candidate)) {
                excluded = p.exclude;
            }
        }
        excluded
    }
}

/// A notable folder or file found in the context.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Relative to the context, `/`-separated.
    pub path: String,
    pub name: &'static str,
    pub why: &'static str,
    pub ignored: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextFacts {
    pub folder: Option<PathBuf>,
    /// `None` when there's no `.dockerignore` (or one named for the Dockerfile).
    pub ignore: Option<Ignore>,
    /// Which ignore file applies: `.dockerignore`, or `<Dockerfile name>.dockerignore`.
    pub ignore_file: Option<PathBuf>,
    pub found: Vec<Found>,
    /// Whether the walk stopped early because the context is large.
    pub truncated: bool,
}

impl ContextFacts {
    /// The same facts with `text` as the ignore file at `file`, after a fix changed it.
    pub fn with_ignore(mut self, text: &str, file: &Path) -> Self {
        let ignore = Ignore::parse(text);
        for f in &mut self.found {
            f.ignored = ignore.excludes(&f.path);
        }
        self.ignore = Some(ignore);
        self.ignore_file = Some(file.to_path_buf());
        self
    }
}

fn read_capped(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path).and_then(|f| f.take(MAX_IGNORE_BYTES).read_to_end(&mut bytes)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn notable(name: &str) -> Option<(&'static str, &'static str)> {
    if name.starts_with(".env") && name != ".envrc" {
        return Some((".env", "local settings that often hold secrets"));
    }
    NOTABLE.iter().find(|(n, _)| *n == name).copied()
}

/// Gathers facts about the context folder `context` for a Dockerfile at `dockerfile`.
pub fn gather(context: &Path, dockerfile: &Path) -> ContextFacts {
    let mut facts = ContextFacts { folder: Some(context.to_path_buf()), ..ContextFacts::default() };
    // BuildKit reads `<Dockerfile>.dockerignore` next to the Dockerfile first, then the context's.
    let named = dockerfile.file_name().map(|n| dockerfile.with_file_name(format!("{}.dockerignore", n.to_string_lossy())));
    let candidates = named.into_iter().chain(std::iter::once(context.join(".dockerignore")));
    for candidate in candidates {
        if candidate.is_file()
            && let Some(text) = read_capped(&candidate)
        {
            facts.ignore = Some(Ignore::parse(&text));
            facts.ignore_file = Some(candidate);
            break;
        }
    }
    let ignore = facts.ignore.clone().unwrap_or_default();
    let mut seen = 0usize;
    // `bin` is .NET's build output, but where Node.js and Rails apps keep their start scripts.
    let mut dotnet = false;
    let mut stack: Vec<(PathBuf, String, usize)> = vec![(context.to_path_buf(), String::new(), 0)];
    while let Some((dir, rel, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(fs::DirEntry::file_name);
        for entry in children {
            seen += 1;
            if seen > MAX_ENTRIES {
                facts.truncated = true;
                return keep_bin_for_dotnet(facts, dotnet);
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            dotnet |= name == "obj" || [".csproj", ".fsproj", ".vbproj"].iter().any(|e| lower.ends_with(e));
            if let Some((label, why)) = notable(&name)
                && (kind.is_dir() || label == ".env")
            {
                facts.found.push(Found { ignored: ignore.excludes(&path), path, name: label, why });
                continue;
            }
            if kind.is_dir() && depth + 1 < MAX_DEPTH && !ignore.excludes(&path) {
                stack.push((entry.path(), path, depth + 1));
            }
        }
    }
    facts.found.sort_by(|a, b| a.path.cmp(&b.path));
    keep_bin_for_dotnet(facts, dotnet)
}

/// Drops `bin` folders from what's notable unless the context holds a .NET project.
fn keep_bin_for_dotnet(mut facts: ContextFacts, dotnet: bool) -> ContextFacts {
    if !dotnet {
        facts.found.retain(|f| f.name != "bin");
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_like_docker() {
        let i = Ignore::parse("# comment\nnode_modules\n**/*.log\n/dist/\n.env*\n!.env.example\nbin/\n**/obj\n");
        assert!(i.excludes("node_modules"));
        assert!(i.excludes("node_modules/react/index.js"));
        assert!(!i.excludes("web/node_modules"), "a bare name only matches at the root");
        assert!(i.excludes("a/b/c.log"));
        assert!(i.excludes("dist/app.js"));
        assert!(i.excludes(".env.local"));
        assert!(!i.excludes(".env.example"), "a later ! pattern lets it back in");
        assert!(i.excludes("src/App/obj/Debug"));
        assert!(!i.excludes("src/main.rs"));
    }

    #[test]
    fn classes_and_single_characters() {
        let i = Ignore::parse("file?.txt\n[ab].md\n");
        assert!(i.excludes("file1.txt"));
        assert!(!i.excludes("file10.txt"));
        assert!(i.excludes("a.md"));
        assert!(!i.excludes("c.md"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-craft-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_folders_worth_ignoring_and_whether_they_are() {
        let dir = temp("ctx");
        for d in ["node_modules/x", ".git", "web/node_modules", "src"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::write(dir.join(".env"), "A=1").unwrap();
        fs::write(dir.join("Dockerfile"), "FROM node").unwrap();
        fs::write(dir.join(".dockerignore"), "node_modules\n").unwrap();
        let facts = gather(&dir, &dir.join("Dockerfile"));
        let summary: Vec<(String, bool)> = facts.found.iter().map(|f| (f.path.clone(), f.ignored)).collect();
        assert_eq!(summary, vec![(".env".into(), false), (".git".into(), false), ("node_modules".into(), true), ("web/node_modules".into(), false)]);
        assert!(facts.ignore_file.unwrap().ends_with(".dockerignore"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dockerfile_specific_ignore_file_wins() {
        let dir = temp("named");
        fs::write(dir.join("app.Dockerfile"), "FROM node").unwrap();
        fs::write(dir.join("app.Dockerfile.dockerignore"), ".git\n").unwrap();
        fs::write(dir.join(".dockerignore"), "").unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        let facts = gather(&dir, &dir.join("app.Dockerfile"));
        assert!(facts.ignore_file.unwrap().ends_with("app.Dockerfile.dockerignore"));
        assert!(facts.found[0].ignored);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bin_only_counts_beside_a_dotnet_project() {
        let dir = temp("bin");
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin/www"), "#!/usr/bin/env node").unwrap();
        fs::write(dir.join("package.json"), "{}").unwrap();
        assert!(gather(&dir, &dir.join("Dockerfile")).found.is_empty(), "a Node.js app's bin holds its start script");
        fs::write(dir.join("Shop.csproj"), "<Project />").unwrap();
        let names: Vec<&str> = gather(&dir, &dir.join("Dockerfile")).found.iter().map(|f| f.name).collect();
        assert_eq!(names, ["bin"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
