//! Which changed files a watch rule skips. Patterns follow `.dockerignore` (Moby's patternmatcher),
//! not `.gitignore`: they're relative to one root, `foo` matches only `foo` at that root (and
//! everything under it), `*` and `?` stay within a folder, `**` spans folders, and `!` brings back
//! what an earlier pattern left out, the last match winning. On top of a rule's patterns, Git's
//! folder and editors' and the OS's scratch files are always skipped.

/// One compiled `.dockerignore` line.
#[derive(Debug, Clone, PartialEq)]
struct Pattern {
    tokens: Vec<Token>,
    negated: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Char(char),
    /// `?`: one character, never a slash.
    One,
    /// `*`: any run of characters within a folder.
    Star,
    /// A trailing `**`: anything at all.
    Rest,
    /// `**` followed by more: zero or more whole folders (`(.*/)?`).
    Folders,
    Class { ranges: Vec<(char, char)>, negated: bool },
}

/// A list of `.dockerignore` patterns, applied to slash-separated paths relative to their root.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Patterns {
    patterns: Vec<Pattern>,
}

impl Patterns {
    /// Compiles patterns as `.dockerignore` reads them: blank lines and `#` comments are skipped, each
    /// is trimmed and cleaned (`./a//b/` is `a/b`), and a leading `/` is dropped. Backslashes count as
    /// folder separators, as Docker reads them on Windows.
    pub fn new<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Self {
        let mut patterns = Vec::new();
        for line in lines {
            let line = line.as_ref().trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (negated, body) = match line.strip_prefix('!') {
                Some(rest) => (true, rest.trim()),
                None => (false, line),
            };
            let cleaned = clean(&body.replace('\\', "/"));
            let cleaned = cleaned.strip_prefix('/').filter(|s| !s.is_empty()).unwrap_or(&cleaned);
            if cleaned.is_empty() {
                continue;
            }
            patterns.push(Pattern { tokens: compile(cleaned), negated });
        }
        Self { patterns }
    }

    /// The patterns in a `.dockerignore` file's text.
    pub fn parse(text: &str) -> Self {
        Self::new(text.trim_start_matches('\u{feff}').lines())
    }

    /// Whether any pattern brings files back (`!`). Without one, a left-out folder can be skipped
    /// whole instead of looked through.
    pub fn has_negations(&self) -> bool {
        self.patterns.iter().any(|p| p.negated)
    }

    /// Whether `path` (relative, slash-separated) is left out. A pattern that matches one of its
    /// parent folders counts as matching it, and the last matching pattern decides.
    pub fn excludes(&self, path: &str) -> bool {
        let path = path.trim_matches('/');
        if path.is_empty() {
            return false;
        }
        let chars: Vec<char> = path.chars().collect();
        let parents: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| **c == '/').map(|(i, _)| i).collect();
        let mut excluded = false;
        for p in &self.patterns {
            // Only a pattern that could change the answer needs checking.
            if p.negated != excluded {
                continue;
            }
            if matches(&p.tokens, &chars) || parents.iter().any(|&end| matches(&p.tokens, &chars[..end])) {
                excluded = !p.negated;
            }
        }
        excluded
    }
}

/// Folds `.`, `..`, repeated and trailing slashes, like Go's `path.Clean`.
fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if rooted => {}
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if rooted { format!("/{joined}") } else { joined }
}

fn compile(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                if chars.get(i) == Some(&'/') {
                    i += 1;
                }
                tokens.push(if i >= chars.len() { Token::Rest } else { Token::Folders });
                continue;
            }
            '*' => tokens.push(Token::Star),
            '?' => tokens.push(Token::One),
            '[' => {
                if let Some((token, used)) = class(&chars[i + 1..]) {
                    tokens.push(token);
                    i += used + 1;
                    continue;
                }
                tokens.push(Token::Char('['));
            }
            c => tokens.push(Token::Char(c)),
        }
        i += 1;
    }
    tokens
}

/// `[a-z]`, `[!0-9]` or `[^abc]`, starting just after the `[`. Returns the token and how many
/// characters it used, including the closing `]`.
fn class(chars: &[char]) -> Option<(Token, usize)> {
    let negated = matches!(chars.first(), Some('!' | '^'));
    let mut i = usize::from(negated);
    let mut ranges = Vec::new();
    let mut first = true;
    while i < chars.len() {
        let c = chars[i];
        if c == ']' && !first {
            return Some((Token::Class { ranges, negated }, i + 1));
        }
        first = false;
        if chars.get(i + 1) == Some(&'-') && chars.get(i + 2).is_some_and(|e| *e != ']') {
            ranges.push((c, chars[i + 2]));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

fn matches(tokens: &[Token], s: &[char]) -> bool {
    let Some((token, rest)) = tokens.split_first() else { return s.is_empty() };
    match token {
        Token::Char(c) => s.first() == Some(c) && matches(rest, &s[1..]),
        Token::One => s.first().is_some_and(|c| *c != '/') && matches(rest, &s[1..]),
        Token::Class { ranges, negated } => {
            s.first().is_some_and(|c| *c != '/' && ranges.iter().any(|(lo, hi)| (lo..=hi).contains(&c)) != *negated) && matches(rest, &s[1..])
        }
        Token::Star => {
            for i in 0..=s.len() {
                if matches(rest, &s[i..]) {
                    return true;
                }
                if s.get(i) == Some(&'/') {
                    break;
                }
            }
            false
        }
        Token::Rest => true,
        Token::Folders => matches(rest, s) || s.iter().enumerate().any(|(i, c)| *c == '/' && matches(rest, &s[i + 1..])),
    }
}

/// Folders whose changes never count: Git's, and IDE state that changes as you work.
const ALWAYS_SKIPPED_FOLDERS: [&str; 3] = [".git", ".idea", ".vs"];

/// Whether a file is scratch an editor, a tool or the OS writes beside your work: Vim's swap and
/// backup files (and its `4913` probe), Emacs locks, JetBrains' safe-write copies, Office and
/// LibreOffice locks, Go's umask probes, and Finder and Explorer metadata.
pub fn is_scratch(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.ends_with('~')
        || name == "4913"
        || name.starts_with(".#")
        || (name.len() > 1 && name.starts_with('#') && name.ends_with('#'))
        || (name.starts_with('.') && [".swp", ".swx", ".swo", ".swn", ".kate-swp"].iter().any(|ext| name.ends_with(ext)))
        || name.ends_with("___jb_old___")
        || name.ends_with("___jb_tmp___")
        || name.ends_with("-go-tmp-umask")
        || name.starts_with("~$")
        || name.starts_with(".~lock.")
        || (name.starts_with('~') && lower.ends_with(".tmp"))
        || matches!(lower.as_str(), ".ds_store" | "thumbs.db" | "desktop.ini")
}

/// Whether a relative path is always skipped: inside an always-skipped folder, or a scratch file.
pub fn always_skipped(relative: &str) -> bool {
    let mut parts = relative.split('/').filter(|p| !p.is_empty()).peekable();
    while let Some(part) = parts.next() {
        if ALWAYS_SKIPPED_FOLDERS.contains(&part) || (parts.peek().is_none() && is_scratch(part)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(lines: &[&str]) -> Patterns {
        Patterns::new(lines)
    }

    #[test]
    fn patterns_are_anchored_at_the_root_unlike_gitignore() {
        let ignore = p(&["node_modules", "*.log"]);
        assert!(ignore.excludes("node_modules"));
        assert!(ignore.excludes("node_modules/react/index.js"), "a matching folder takes everything in it");
        assert!(!ignore.excludes("web/node_modules/x.js"), "dockerignore doesn't match at any depth");
        assert!(ignore.excludes("debug.log"));
        assert!(!ignore.excludes("logs/debug.log"), "* stays within one folder");
        assert!(!ignore.excludes("src/app.js"));
    }

    #[test]
    fn double_star_spans_folders() {
        let ignore = p(&["**/*.pyc", "build/**", "docs/**/draft.md"]);
        assert!(ignore.excludes("a.pyc"));
        assert!(ignore.excludes("pkg/sub/a.pyc"));
        assert!(ignore.excludes("build/out/app.js"));
        assert!(!ignore.excludes("build"), "build/** matches what's inside build, not the folder itself");
        assert!(ignore.excludes("docs/draft.md"));
        assert!(ignore.excludes("docs/a/b/draft.md"));
        assert!(!ignore.excludes("docs/final.md"));
        assert!(p(&["**"]).excludes("anything/at/all"));
    }

    #[test]
    fn negation_brings_files_back_and_the_last_match_wins() {
        let ignore = p(&["*.md", "!README.md", "docs", "!docs/keep.txt"]);
        assert!(ignore.excludes("CHANGELOG.md"));
        assert!(!ignore.excludes("README.md"));
        assert!(ignore.excludes("docs/guide.txt"));
        assert!(!ignore.excludes("docs/keep.txt"), "unlike .gitignore, a file under an excluded folder can come back");
        assert!(ignore.has_negations());
        let relapse = p(&["!README.md", "*.md"]);
        assert!(relapse.excludes("README.md"), "a later exclusion wins over an earlier negation");
        assert!(!p(&["*.md"]).has_negations());
    }

    #[test]
    fn lines_are_cleaned_like_dockerignore() {
        let ignore = Patterns::parse("\u{feff}# comment\n\n  ./dist/  \n/secret.txt\n! keep\nsrc//gen/../tmp\nwin\\out\n");
        assert!(ignore.excludes("dist/app.js"));
        assert!(ignore.excludes("secret.txt"));
        assert!(ignore.excludes("src/tmp/x"));
        assert!(ignore.excludes("win/out/x"));
        assert!(ignore.has_negations());
        assert!(!ignore.excludes("# comment"));
        assert_eq!(Patterns::parse("# only a comment\n"), Patterns::default());
    }

    #[test]
    fn classes_and_single_characters() {
        let ignore = p(&["file?.txt", "[a-c]*.js", "[!x]y"]);
        assert!(ignore.excludes("file1.txt"));
        assert!(!ignore.excludes("file10.txt"));
        assert!(ignore.excludes("app.js"));
        assert!(!ignore.excludes("main.js"));
        assert!(ignore.excludes("zy"));
        assert!(!ignore.excludes("xy"));
        assert!(!p(&["a?b"]).excludes("a/b"), "? never matches a slash");
    }

    #[test]
    fn scratch_files_and_git_are_always_skipped() {
        for path in [
            "src/.git/index",
            ".git",
            "a/.app.js.swp",
            "a/4913",
            "a/app.js~",
            "a/.#app.js",
            "a/#app.js#",
            "a/app.js___jb_tmp___",
            "~$report.docx",
            "a/.DS_Store",
            "Thumbs.db",
            ".idea/workspace.xml",
            "x/~RF1a2b.TMP",
        ] {
            assert!(always_skipped(path), "{path}");
        }
        for path in ["src/app.js", "gitlog.txt", "a/.github/workflows/ci.yml", "a/sw.js", "#notes"] {
            assert!(!always_skipped(path), "{path}");
        }
    }
}
