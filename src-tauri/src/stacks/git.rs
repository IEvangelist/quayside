//! Which git checkout a folder is in, read from the files git writes, so it needs no `git` and runs
//! no program. A linked worktree (`git worktree add`) has a `.git` file that points into its
//! repository's `.git/worktrees/<name>`; the main checkout has a `.git` folder. A submodule's `.git`
//! file points into `.git/modules/` instead, so it isn't a worktree.

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

/// How many folders up from a compose file to look for `.git`.
const MAX_DEPTH: usize = 40;
/// A `.git` file, `commondir` or `HEAD` is a line; anything larger isn't one git wrote.
const MAX_READ: u64 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    /// The checkout's own folder: the main checkout's, or the linked worktree's.
    pub root: PathBuf,
    /// The repository's main folder; for a bare repository, the folder that holds it.
    pub repo: PathBuf,
    /// The repository's name: its main folder's name, without `.git`.
    pub repo_name: String,
    /// For a linked worktree, git's name for it: its folder under `.git/worktrees/`.
    pub worktree: Option<String>,
    /// The branch checked out; none while HEAD is detached.
    pub branch: Option<String>,
    /// The commit checked out, shortened, while HEAD is detached.
    pub head: Option<String>,
}

impl Checkout {
    /// A worktree made with `git worktree add`, rather than the repository's main checkout.
    pub fn linked(&self) -> bool {
        self.worktree.is_some()
    }
}

/// The checkout `start` is in, looking up from it. None outside a repository, and for a `.git` file
/// git didn't write for a worktree.
pub fn find(start: &Path) -> Option<Checkout> {
    let mut at = Some(start);
    for _ in 0..MAX_DEPTH {
        let here = at?;
        let dot = here.join(".git");
        match fs::metadata(&dot) {
            Ok(m) if m.is_dir() => return Some(main_checkout(here, &dot)),
            Ok(m) if m.is_file() => return linked(here, &dot),
            _ => {}
        }
        at = here.parent();
    }
    None
}

fn main_checkout(root: &Path, git_dir: &Path) -> Checkout {
    let (branch, head) = read_small(&git_dir.join("HEAD")).map(|t| parse_head(&t)).unwrap_or_default();
    Checkout { root: root.to_path_buf(), repo: root.to_path_buf(), repo_name: name_of(root), worktree: None, branch, head }
}

fn linked(root: &Path, dot_git: &Path) -> Option<Checkout> {
    let text = read_small(dot_git)?;
    let pointer = text.lines().find_map(|l| l.trim().strip_prefix("gitdir:")).map(str::trim).filter(|p| !p.is_empty())?;
    // The pointer is the project's text: `gitdir: //host/share/…` would make Windows sign in to that
    // host as soon as anything here looked at it. Check the text before joining tidies it away.
    if !crate::mounts::may_touch(pointer) {
        return None;
    }
    let git_dir = lexical(&root.join(pointer));
    if !crate::mounts::may_touch(&git_dir.to_string_lossy()) {
        return None;
    }
    let (parent, name) = (git_dir.parent()?, git_dir.file_name()?.to_string_lossy().into_owned());
    if !parent.file_name().is_some_and(|n| n == "worktrees") || !git_dir.is_dir() {
        return None;
    }
    let common = match read_small(&git_dir.join("commondir")).map(|t| t.trim().to_string()) {
        Some(text) if !crate::mounts::may_touch(&text) => return None,
        Some(text) => lexical(&git_dir.join(text)),
        None => parent.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let repo = match common.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) {
        Some(n) if n == ".git" || n == ".bare" => common.parent().map(Path::to_path_buf).unwrap_or(common),
        _ => common,
    };
    let (branch, head) = read_small(&git_dir.join("HEAD")).map(|t| parse_head(&t)).unwrap_or_default();
    Some(Checkout { root: root.to_path_buf(), repo_name: name_of(&repo), repo, worktree: Some(name), branch, head })
}

/// `ref: refs/heads/feature/login` is the branch `feature/login`; a bare commit is a detached HEAD.
pub fn parse_head(text: &str) -> (Option<String>, Option<String>) {
    let line = text.lines().next().unwrap_or_default().trim();
    if let Some(reference) = line.strip_prefix("ref:").map(str::trim) {
        let branch = reference.strip_prefix("refs/heads/").unwrap_or(reference);
        return (Some(branch.to_string()).filter(|b| !b.is_empty()), None);
    }
    let commit = line.len() >= 7 && line.bytes().all(|b| b.is_ascii_hexdigit());
    (None, commit.then(|| line[..7].to_ascii_lowercase()))
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    name.strip_suffix(".git").map(str::to_string).unwrap_or(name)
}

fn read_small(path: &Path) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path).ok()?.take(MAX_READ).read_to_string(&mut text).ok()?;
    Some(text)
}

/// `a/b/../c` as `a/c`, without asking the file system, so a path git wrote with forward slashes
/// comes out in the platform's own form.
pub fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Repositories laid out as git lays them out, for tests that shouldn't need git itself.
#[cfg(test)]
pub mod testing {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    /// A fresh folder of its own under the temp folder.
    pub fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-stacks-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `root/shop` with a `.git` folder on main, and a linked worktree `root/wt/<name>` for each of
    /// `worktrees` (its name and what its HEAD file says), each with a `.git` file pointing into
    /// `shop/.git/worktrees/<name>` the way git writes it. Returns the repository's folder.
    pub fn fake_repo(root: &Path, worktrees: &[(&str, &str)]) -> PathBuf {
        let repo = root.join("shop");
        fs::create_dir_all(repo.join(".git").join("worktrees")).unwrap();
        fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        for (name, head) in worktrees {
            let meta = repo.join(".git").join("worktrees").join(name);
            fs::create_dir_all(&meta).unwrap();
            fs::write(meta.join("HEAD"), format!("{head}\n")).unwrap();
            fs::write(meta.join("commondir"), "../..\n").unwrap();
            let tree = root.join("wt").join(name);
            fs::create_dir_all(tree.join("deploy")).unwrap();
            // Git writes forward slashes, on Windows too.
            fs::write(tree.join(".git"), format!("gitdir: {}\n", meta.to_string_lossy().replace('\\', "/"))).unwrap();
        }
        repo
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    #[test]
    fn finds_linked_worktrees_and_their_branches() {
        let root = temp("linked");
        let repo = fake_repo(&root, &[("feature-x", "ref: refs/heads/feature/cart"), ("pr-12", "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b")]);

        let x = find(&root.join("wt").join("feature-x").join("deploy")).unwrap();
        assert!(x.linked());
        assert_eq!(x.root, root.join("wt").join("feature-x"));
        assert_eq!(x.repo, repo);
        assert_eq!(
            (x.repo_name.as_str(), x.worktree.as_deref(), x.branch.as_deref(), x.head.as_deref()),
            ("shop", Some("feature-x"), Some("feature/cart"), None)
        );

        let pr = find(&root.join("wt").join("pr-12")).unwrap();
        assert_eq!((pr.branch, pr.head.as_deref()), (None, Some("1a2b3c4")));

        let main = find(&repo).unwrap();
        assert!(!main.linked());
        assert_eq!((main.repo, main.branch.as_deref()), (repo, Some("main")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_submodule_or_a_stray_git_file_is_not_a_worktree() {
        let root = temp("stray");
        let module = root.join("super").join(".git").join("modules").join("lib");
        fs::create_dir_all(&module).unwrap();
        fs::create_dir_all(root.join("super").join("lib")).unwrap();
        fs::write(root.join("super").join("lib").join(".git"), "gitdir: ../.git/modules/lib\n").unwrap();
        assert_eq!(find(&root.join("super").join("lib")), None);

        fs::create_dir_all(root.join("odd")).unwrap();
        fs::write(root.join("odd").join(".git"), "not git at all").unwrap();
        assert_eq!(find(&root.join("odd")), None);

        // A worktree whose repository was deleted is no longer one git can use.
        fs::create_dir_all(root.join("orphan")).unwrap();
        fs::write(root.join("orphan").join(".git"), "gitdir: /nowhere/repo/.git/worktrees/orphan\n").unwrap();
        assert_eq!(find(&root.join("orphan")), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_git_file_pointing_at_a_network_share_is_not_followed() {
        let root = temp("share");
        fake_repo(&root, &[("feature-x", "ref: refs/heads/feature/cart")]);
        // On Windows, `//host/share/…` opens a network share and signs in to that host. On Linux and
        // macOS the same text is a local path, so following it there would find the worktree.
        let meta = root.join("shop").join(".git").join("worktrees").join("feature-x");
        let local = meta.to_string_lossy().replace('\\', "/");
        let tree = root.join("wt").join("feature-x");
        fs::write(tree.join(".git"), format!("gitdir: //{}\n", local.trim_start_matches('/'))).unwrap();
        assert_eq!(find(&tree), None);

        // A local worktree whose `commondir` names a share isn't followed either.
        fs::write(tree.join(".git"), format!("gitdir: {local}\n")).unwrap();
        assert!(find(&tree).is_some());
        fs::write(meta.join("commondir"), "//attacker.invalid/share/.git\n").unwrap();
        assert_eq!(find(&tree), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bare_repositories_name_their_folder() {
        let root = temp("bare");
        let meta = root.join("shop.git").join("worktrees").join("main");
        fs::create_dir_all(&meta).unwrap();
        fs::write(meta.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(meta.join("commondir"), "../..\n").unwrap();
        fs::create_dir_all(root.join("main")).unwrap();
        fs::write(root.join("main").join(".git"), format!("gitdir: {}\n", meta.display())).unwrap();
        let c = find(&root.join("main")).unwrap();
        assert_eq!((c.repo, c.repo_name.as_str()), (root.join("shop.git"), "shop"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn heads_and_paths() {
        assert_eq!(parse_head("ref: refs/heads/main\n"), (Some("main".into()), None));
        assert_eq!(parse_head("ref: refs/remotes/origin/x"), (Some("refs/remotes/origin/x".into()), None));
        assert_eq!(parse_head("garbage"), (None, None));
        assert_eq!(lexical(Path::new("a/b/../c/./d")), Path::new("a").join("c").join("d"));
    }
}
