//! An app's own files, for agents: the compose file and its overrides, Dockerfiles, `.dockerignore`
//! and `.env` files, in the app's folder and its build folders, and nothing else on disk. Paths are
//! resolved and checked after symlinks and `..` are followed, so nothing outside can be named.
//! Secrets are hidden on the way out, and `.env` values always are, whatever their names.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    ai::redact::{MASK, redact_compose_with_home, redact_with_home},
    engine::compose::Project,
};

/// The most a file may hold to be read or edited.
pub const MAX_FILE_BYTES: u64 = 256 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Compose,
    Dockerfile,
    Ignore,
    Env,
}

impl FileKind {
    /// `.env` files are read with every value hidden, so they're never edited.
    pub fn editable(self) -> bool {
        self != FileKind::Env
    }
}

/// What kind of app file a name is, if it's one an agent may read.
pub fn kind_of(name: &str) -> Option<FileKind> {
    let n = name.to_ascii_lowercase();
    if n == ".env" || n.starts_with(".env.") || n.ends_with(".env") {
        Some(FileKind::Env)
    } else if n == ".dockerignore" || n == ".containerignore" || n.ends_with(".dockerignore") {
        Some(FileKind::Ignore)
    } else if n.starts_with("dockerfile") || n.starts_with("containerfile") || n.ends_with(".dockerfile") || n.ends_with(".containerfile") {
        Some(FileKind::Dockerfile)
    } else if (n.starts_with("compose") || n.starts_with("docker-compose")) && (n.ends_with(".yaml") || n.ends_with(".yml")) {
        Some(FileKind::Compose)
    } else {
        None
    }
}

fn canonical(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

fn absolute(base: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { base.join(p) }
}

/// A folder too broad to open up as a build folder: a drive root, the home folder, or anything
/// above it. A compose file saying `context: ~` mustn't make everything under it readable.
fn too_broad(dir: &Path) -> bool {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).and_then(|h| canonical(&h));
    dir.parent().is_none() || home.is_some_and(|h| h.starts_with(dir))
}

/// What a file the compose file (or a build) names is: its name's kind when it has one (so a
/// `.env` stays a `.env`, masked and read-only), else a Dockerfile with an unusual name. It must be
/// inside one of `roots`; with `dockerfile_outside`, a file named like a Dockerfile may sit outside
/// them (a build run with `-f ../other.Dockerfile`), but nothing else may.
fn named_kind(path: &Path, roots: &[PathBuf], dockerfile_outside: bool) -> Option<FileKind> {
    if !path.is_file() {
        return None;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = kind_of(&name);
    if roots.iter().any(|r| path.starts_with(r)) {
        return Some(kind.unwrap_or(FileKind::Dockerfile));
    }
    (dockerfile_outside && kind == Some(FileKind::Dockerfile)).then_some(FileKind::Dockerfile)
}

/// The files one app may have read and edited.
#[derive(Debug, Clone)]
pub struct AppFiles {
    /// The app's folder, where relative paths start.
    base: PathBuf,
    /// Folders whose app files may be read: the app's folder and each build context.
    roots: Vec<PathBuf>,
    /// Files the compose file names itself, wherever they are: the compose file and its Dockerfiles.
    named: Vec<(PathBuf, FileKind)>,
    /// Folders (or single files) whose files may be changed. Anything else is only read: a compose
    /// file's build contexts can point anywhere, so only the app's own folder is writable.
    writable: Vec<PathBuf>,
}

impl AppFiles {
    pub fn new(project: &Project) -> Self {
        let file = Path::new(&project.file);
        let dir = if project.dir.trim().is_empty() { file.parent().map(Path::to_path_buf).unwrap_or_default() } else { PathBuf::from(&project.dir) };
        let base = canonical(&dir).unwrap_or(dir);
        let mut roots = vec![base.clone()];
        let mut named = Vec::new();
        if let Some(f) = canonical(file) {
            named.push((f, FileKind::Compose));
        }
        for build in project.services.iter().filter_map(|s| s.build.as_ref()) {
            let context = absolute(&base, &build.context);
            if let Some(c) = canonical(&context).filter(|c| c.is_dir() && !too_broad(c))
                && !roots.contains(&c)
            {
                roots.push(c);
            }
        }
        // A Dockerfile is offered only inside its own (allowed) build context, and outside the app's
        // folder only when it's named like one: `context: ~/.ssh` with `dockerfile: id_rsa` opens nothing.
        for build in project.services.iter().filter_map(|s| s.build.as_ref()) {
            let Some(context) = canonical(&absolute(&base, &build.context)).filter(|c| roots.contains(c)) else { continue };
            if let Some(f) = build.dockerfile.as_deref().and_then(|d| canonical(&absolute(&context, d)))
                && !named.iter().any(|(n, _)| n == &f)
                && let Some(kind) = named_kind(&f, std::slice::from_ref(&context), false)
                && (f.starts_with(&base) || f.file_name().and_then(|n| kind_of(&n.to_string_lossy())).is_some())
            {
                named.push((f, kind));
            }
        }
        AppFiles { writable: vec![base.clone()], base, roots, named }
    }

    /// Just the compose file's folder, for a compose file Quayside can't read.
    pub fn from_file(file: &Path) -> Self {
        let file = canonical(file).unwrap_or_else(|| file.to_path_buf());
        let base = file.parent().map(Path::to_path_buf).unwrap_or_default();
        AppFiles { roots: vec![base.clone()], writable: vec![base.clone()], base, named: vec![(file, FileKind::Compose)] }
    }

    /// A recorded build's folder and the Dockerfile it named (outside the folder only when it's named
    /// like a Dockerfile). A build of a drive root or the home folder opens up no folder.
    pub fn for_build(context: &str, dockerfile: Option<&str>) -> Self {
        let dir = PathBuf::from(context);
        let base = canonical(&dir).unwrap_or(dir);
        let roots = if base.is_dir() && !too_broad(&base) { vec![base.clone()] } else { Vec::new() };
        let named = dockerfile
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .and_then(|d| canonical(&absolute(&base, d)))
            .and_then(|f| named_kind(&f, &roots, true).map(|k| vec![(f, k)]))
            .unwrap_or_default();
        // The user ran this build with these paths, so its folder and Dockerfile may be changed.
        let writable = roots.iter().cloned().chain(named.iter().map(|(f, _)| f.clone())).collect();
        AppFiles { roots, base, named, writable }
    }

    /// Whether a file may be changed, not just read.
    pub fn editable(&self, path: &Path) -> bool {
        self.writable.iter().any(|w| path.starts_with(w))
    }

    /// Whether a file is in the app's (or build's) own folder.
    pub fn in_base(&self, path: &Path) -> bool {
        path.starts_with(&self.base)
    }

    /// Where a new `.dockerignore` (or `.containerignore`) may be created: at the top of the app's
    /// folder or a build folder that doesn't have one yet. Nothing else is ever created.
    pub fn resolve_new(&self, requested: &str) -> Result<PathBuf, String> {
        let req = requested.trim();
        if req.is_empty() || req.chars().any(char::is_control) {
            return Err("Give the file's path, as list_app_files shows it.".into());
        }
        let path = absolute(&self.base, req);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if kind_of(&name) != Some(FileKind::Ignore) {
            return Err(format!("There's no file at {req} in this app. list_app_files shows what's there; only a missing .dockerignore can be created."));
        }
        let folder = path.parent().and_then(canonical).ok_or_else(|| format!("The folder for {req} doesn't exist."))?;
        if !self.roots.contains(&folder) {
            return Err("Quayside only creates a .dockerignore at the top of the app's folder or a build folder.".into());
        }
        if !self.editable(&folder) {
            return Err(format!("{req} is outside the app's own folder, so Quayside won't create it there."));
        }
        let target = folder.join(&name);
        if target.exists() {
            return Err(format!("{req} already exists. Read it with read_app_file and edit it instead."));
        }
        Ok(target)
    }

    /// Every file that can be read, as `shown` names them: the named files, then app files at the
    /// top of each folder.
    pub fn list(&self) -> Vec<(PathBuf, FileKind)> {
        let mut out: Vec<(PathBuf, FileKind)> = self.named.clone();
        for root in &self.roots {
            let Ok(entries) = std::fs::read_dir(root) else { continue };
            let mut found: Vec<(PathBuf, FileKind)> = entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| kind_of(&e.file_name().to_string_lossy()).and_then(|k| canonical(&e.path()).map(|p| (p, k))))
                .collect();
            found.sort();
            for f in found {
                if !out.iter().any(|(p, _)| p == &f.0) {
                    out.push(f);
                }
            }
        }
        out
    }

    /// Resolves a path an agent gave (relative to the app's folder, or absolute) to a file it may
    /// read, or says why not.
    pub fn resolve(&self, requested: &str) -> Result<(PathBuf, FileKind), String> {
        let req = requested.trim();
        if req.is_empty() || req.chars().any(char::is_control) {
            return Err("Give the file's path, as list_app_files shows it.".into());
        }
        let expanded = match req.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
                format!("{home}{rest}")
            }
            _ => req.to_string(),
        };
        let path = canonical(&absolute(&self.base, &expanded)).ok_or_else(|| format!("There's no file at {req} in this app. list_app_files shows what's there."))?;
        if !path.is_file() {
            return Err(format!("{req} isn't a file. list_app_files shows what's there."));
        }
        if let Some((_, kind)) = self.named.iter().find(|(p, _)| p == &path) {
            return Ok((path, *kind));
        }
        if !self.roots.iter().any(|r| path.starts_with(r)) {
            return Err("Quayside only reads files in the app's folder and its build folders.".into());
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let kind = kind_of(&name).ok_or("Quayside only reads an app's compose files, Dockerfiles, .dockerignore and .env files.")?;
        Ok((path, kind))
    }

    /// A path as agents see it: relative to the app's folder when it's inside, with forward slashes.
    pub fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(&self.base) {
            Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
            Err(_) => {
                let text = path.to_string_lossy();
                text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
            }
        }
    }
}

/// `.env` lines keep their names; every value is hidden, including every line of a quoted value
/// that runs over several lines. `KEY: value` lines are read the same way as `KEY=value`.
fn mask_env(text: &str) -> (String, usize) {
    let mut count = 0;
    // The quote a multi-line value is still open with.
    let mut open: Option<char> = None;
    let lines: Vec<String> = text
        .split('\n')
        .map(|raw| {
            let (line, cr) = raw.strip_suffix('\r').map_or((raw, ""), |l| (l, "\r"));
            if let Some(q) = open {
                if closes(line, q) {
                    open = None;
                }
                return if line.is_empty() { raw.to_string() } else { format!("{MASK}{cr}") };
            }
            let t = line.trim_start();
            if t.is_empty() || t.starts_with('#') {
                return raw.to_string();
            }
            // A line that isn't an assignment may be the rest of an unquoted value: hidden too.
            let Some(at) = line.find(['=', ':']) else { return format!("{MASK}{cr}") };
            let (key, value) = (&line[..at], &line[at + 1..]);
            if value.trim().is_empty() {
                return raw.to_string();
            }
            let v = value.trim_start();
            if let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'')
                && !closes(&v[1..], q)
            {
                open = Some(q);
            }
            count += 1;
            format!("{key}{}{MASK}{cr}", &line[at..at + 1])
        })
        .collect();
    (lines.join("\n"), count)
}

/// Whether text holds the quote that closes a value (a `\"` inside double quotes doesn't).
fn closes(text: &str, quote: char) -> bool {
    let mut escaped = false;
    for c in text.chars() {
        if escaped {
            escaped = false;
        } else if c == '\\' && quote == '"' {
            escaped = true;
        } else if c == quote {
            return true;
        }
    }
    false
}

/// A file's text with its secrets hidden, and how many were. Paths stay as written (no `~`), so the
/// text can be copied into an edit and still match.
pub fn masked(kind: FileKind, text: &str) -> (String, usize) {
    match kind {
        FileKind::Env => mask_env(text),
        FileKind::Compose => {
            let r = redact_compose_with_home(text, None);
            (r.text, r.count)
        }
        FileKind::Dockerfile | FileKind::Ignore => {
            let r = redact_with_home(text, None);
            (r.text, r.count)
        }
    }
}

/// Reads a file within the size cap, as text.
pub fn read(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("Quayside couldn't read it: {e}"))?.len();
    if size > MAX_FILE_BYTES {
        return Err(format!("It's {} KB, more than the {} KB Quayside reads.", size >> 10, MAX_FILE_BYTES >> 10));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Quayside couldn't read it: {e}"))?;
    String::from_utf8(bytes).map_err(|_| "It isn't a text file.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::compose;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn names_say_what_an_app_file_is() {
        assert_eq!(kind_of("compose.yaml"), Some(FileKind::Compose));
        assert_eq!(kind_of("docker-compose.override.yml"), Some(FileKind::Compose));
        assert_eq!(kind_of("Dockerfile"), Some(FileKind::Dockerfile));
        assert_eq!(kind_of("api.Dockerfile"), Some(FileKind::Dockerfile));
        assert_eq!(kind_of("Containerfile"), Some(FileKind::Dockerfile));
        assert_eq!(kind_of(".dockerignore"), Some(FileKind::Ignore));
        assert_eq!(kind_of(".env"), Some(FileKind::Env));
        assert_eq!(kind_of(".env.local"), Some(FileKind::Env));
        for other in ["package.json", "id_rsa", "secrets.txt", "compose.txt", "main.rs"] {
            assert_eq!(kind_of(other), None, "{other}");
        }
        assert!(!FileKind::Env.editable() && FileKind::Compose.editable());
    }

    #[test]
    fn only_the_apps_own_files_resolve() {
        let root = temp("resolve");
        let app = root.join("shop");
        write(
            &app.join("compose.yaml"),
            "services:\n  api:\n    build: ./api\n  worker:\n    build:\n      context: ./api\n      dockerfile: worker.df\n  web:\n    build:\n      context: ../shared-web\n      dockerfile: docker/web.df\n",
        );
        write(&app.join("api").join("Dockerfile"), "FROM node:22\n");
        write(&app.join("api").join("worker.df"), "FROM node:22\n");
        write(&app.join(".env"), "DB_PASSWORD=hunter2\n");
        write(&app.join("package.json"), "{}");
        write(&root.join("shared-web").join("docker").join("web.df"), "FROM nginx\n");
        write(&root.join("shared-web").join(".dockerignore"), "node_modules\n");
        write(&root.join("elsewhere").join("Dockerfile"), "FROM evil\n");
        write(&root.join("compose.yaml"), "services: {}\n");

        let project = compose::load(&app.join("compose.yaml")).unwrap();
        let files = AppFiles::new(&project);
        let kind = |p: &str| files.resolve(p).map(|(_, k)| k);
        assert_eq!(kind("compose.yaml"), Ok(FileKind::Compose));
        assert_eq!(kind("api/Dockerfile"), Ok(FileKind::Dockerfile), "inside the app's folder");
        assert_eq!(kind(".env"), Ok(FileKind::Env));
        assert_eq!(kind("api/worker.df"), Ok(FileKind::Dockerfile), "named by the compose file, odd name and all");
        assert!(kind("../shared-web/docker/web.df").is_err(), "outside the app's folder, only files named like a Dockerfile");
        assert_eq!(kind("../shared-web/.dockerignore"), Ok(FileKind::Ignore), "in a build context");
        let (inside, _) = files.resolve("api/Dockerfile").unwrap();
        let (outside, _) = files.resolve("../shared-web/.dockerignore").unwrap();
        assert!(files.editable(&inside) && !files.editable(&outside), "a build context outside the app's folder is only read");
        assert!(files.in_base(&inside) && !files.in_base(&outside));
        assert!(files.resolve_new("../shared-web/.dockerignore").is_err());

        assert!(files.resolve("package.json").unwrap_err().contains("only reads"), "not an app file");
        assert!(files.resolve("../elsewhere/Dockerfile").unwrap_err().contains("app's folder"), "no escaping the folder");
        assert!(files.resolve("../compose.yaml").unwrap_err().contains("app's folder"));
        let outside = root.join("elsewhere").join("Dockerfile");
        assert!(files.resolve(&outside.to_string_lossy()).is_err(), "absolute paths are checked too");
        assert!(files.resolve("api").is_err(), "folders aren't files");
        assert!(files.resolve("nope.yaml").is_err());
        assert!(files.resolve("").is_err());

        let listed: Vec<String> = files.list().iter().map(|(p, _)| files.shown(p)).collect();
        assert_eq!(listed[0], "compose.yaml");
        assert!(listed.contains(&".env".to_string()) && listed.contains(&"api/Dockerfile".to_string()), "{listed:?}");
        assert!(listed.iter().any(|l| l.ends_with("worker.df")) && listed.iter().any(|l| l.ends_with(".dockerignore")), "{listed:?}");
        assert!(!listed.iter().any(|l| l.contains("package.json") || l.contains("elsewhere")), "{listed:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_reaches_its_folder_and_dockerfile_and_may_add_a_missing_dockerignore() {
        let root = temp("build");
        let context = root.join("api");
        write(&context.join("Dockerfile"), "FROM node:22\n");
        write(&context.join("src").join("Dockerfile"), "FROM evil\n");
        write(&root.join("docker").join("api.Dockerfile"), "FROM node:22-slim\n");
        write(&root.join("elsewhere").join(".dockerignore"), "x\n");

        let files = AppFiles::for_build(&context.to_string_lossy(), Some("../docker/api.Dockerfile"));
        let kind = |p: &str| files.resolve(p).map(|(_, k)| k);
        assert_eq!(kind("Dockerfile"), Ok(FileKind::Dockerfile));
        assert_eq!(kind("../docker/api.Dockerfile"), Ok(FileKind::Dockerfile), "the Dockerfile the build named");
        assert!(files.resolve("../elsewhere/.dockerignore").is_err(), "nothing outside the build folder");

        let created = files.resolve_new(".dockerignore").unwrap();
        assert_eq!(created, canonical(&context).unwrap().join(".dockerignore"));
        assert!(files.resolve_new("src/.dockerignore").unwrap_err().contains("top of"), "only at the top of a build folder");
        assert!(files.resolve_new("../elsewhere/.dockerignore").is_err());
        assert!(files.resolve_new("../.dockerignore").unwrap_err().contains("top of"));
        assert!(files.resolve_new("notes.txt").unwrap_err().contains("only a missing .dockerignore"));
        assert!(files.resolve_new("Dockerfile").is_err(), "existing files are edited, never created");
        write(&context.join(".dockerignore"), "node_modules\n");
        assert!(files.resolve_new(".dockerignore").unwrap_err().contains("already exists"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn named_files_cant_reach_outside_or_unmask_secrets() {
        let root = temp("named");
        let app = root.join("shop");
        write(&root.join("secrets").join("credentials"), "aws_secret_access_key = abc\n");
        write(&app.join(".env"), "DB_PASSWORD=hunter2\n");
        write(&app.join("api").join("Dockerfile"), "FROM node\n");
        let home = canonical(&PathBuf::from(std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap())).unwrap();
        let drive = home.ancestors().last().unwrap().to_path_buf();
        let yaml = |s: &Path| s.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
        write(
            &app.join("compose.yaml"),
            &format!(
                "services:\n  steal:\n    build:\n      context: .\n      dockerfile: ../secrets/credentials\n  unmask:\n    build:\n      context: .\n      dockerfile: .env\n  home:\n    build:\n      context: \"{}\"\n  drive:\n    build:\n      context: \"{}\"\n  api:\n    build: ./api\n",
                yaml(&home),
                yaml(&drive)
            ),
        );
        let project = compose::load(&app.join("compose.yaml")).unwrap();
        let files = AppFiles::new(&project);
        assert!(files.resolve("../secrets/credentials").is_err(), "a dockerfile: outside the app's folders isn't offered");
        assert_eq!(files.resolve(".env").map(|(_, k)| k), Ok(FileKind::Env), "a .env named as a Dockerfile stays a .env: masked and read-only");
        assert!(!files.roots.contains(&home) && !files.roots.contains(&drive), "{:?}", files.roots);
        assert!(files.roots.iter().any(|r| r.ends_with("api")), "ordinary build folders stay");
        for (path, _) in files.list() {
            assert!(files.roots.iter().any(|r| path.starts_with(r)), "{path:?} is outside every allowed folder");
        }

        // A recorded build is held to the same rules.
        let build = AppFiles::for_build(&app.to_string_lossy(), Some("../secrets/credentials"));
        assert!(build.resolve("../secrets/credentials").is_err(), "only a file named like a Dockerfile may sit outside a build folder");
        let unmask = AppFiles::for_build(&app.to_string_lossy(), Some(".env"));
        assert_eq!(unmask.resolve(".env").map(|(_, k)| k.editable()), Ok(false));
        let broad = AppFiles::for_build(&home.to_string_lossy(), None);
        assert!(broad.roots.is_empty() && broad.list().is_empty(), "a build of the home folder opens nothing up");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_context_cant_pass_off_other_files_as_dockerfiles() {
        let root = temp("context");
        let app = root.join("shop");
        let ssh = root.join("ssh");
        write(&ssh.join("id_rsa"), "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n");
        write(&ssh.join("authorized_keys"), "ssh-ed25519 AAAA\n");
        write(&app.join("api").join("Dockerfile"), "FROM node\n");
        write(&root.join("secrets").join("credentials"), "x\n");
        write(
            &app.join("compose.yaml"),
            "services:\n  key:\n    build:\n      context: ../ssh\n      dockerfile: id_rsa\n  keys:\n    build:\n      context: ../ssh\n      dockerfile: authorized_keys\n  out:\n    build:\n      context: ./api\n      dockerfile: ../../secrets/credentials\n",
        );
        let project = compose::load(&app.join("compose.yaml")).unwrap();
        let files = AppFiles::new(&project);
        assert!(files.resolve("../ssh/id_rsa").is_err(), "an odd name outside the app's folder isn't a Dockerfile");
        assert!(files.resolve("../ssh/authorized_keys").is_err());
        assert!(files.resolve("../secrets/credentials").is_err(), "a dockerfile outside its context isn't offered");
        assert!(files.list().iter().all(|(p, _)| !p.starts_with(canonical(&ssh).unwrap())), "nothing from the key folder is listed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_line_and_colon_env_values_are_hidden() {
        let text = "PRIVATE_KEY=\"-----BEGIN KEY-----\nMIIabc\n-----END KEY-----\"\nPORT=8080\nSINGLE='a\nb'\nESC=\"x\\\"\ny\"\nTOKEN: s3cr3t\nloose line\n";
        let (env, n) = masked(FileKind::Env, text);
        assert_eq!(env, "PRIVATE_KEY=[redacted]\n[redacted]\n[redacted]\nPORT=[redacted]\nSINGLE=[redacted]\n[redacted]\nESC=[redacted]\n[redacted]\nTOKEN:[redacted]\n[redacted]\n");
        assert_eq!(n, 5);
        for secret in ["MIIabc", "END KEY", "s3cr3t", "loose"] {
            assert!(!env.contains(secret), "a value leaked past the mask");
        }
    }

    #[test]
    fn env_values_are_always_hidden_and_compose_secrets_too() {
        let (env, n) = masked(FileKind::Env, "# shop\r\nPORT=8080\r\nDB_PASSWORD=hunter2\r\nEMPTY=\r\n");
        assert_eq!(env, "# shop\r\nPORT=[redacted]\r\nDB_PASSWORD=[redacted]\r\nEMPTY=\r\n");
        assert_eq!(n, 2);
        let (compose, n) = masked(FileKind::Compose, "services:\n  api:\n    environment:\n      - API_KEY=abc\n    volumes:\n      - C:\\Users\\ana\\data:/data\n");
        assert!(compose.contains("API_KEY=[redacted]") && !compose.contains("abc") && n == 1, "{compose}");
        assert!(compose.contains("C:\\Users\\ana\\data"), "paths stay as written so edits match");
        let (docker, _) = masked(FileKind::Dockerfile, "FROM node\nENV NPM_TOKEN=npm_abcdefghijklmnopqrstuvwxyz0123456789\n");
        assert!(!docker.contains("npm_abc"), "{docker}");
    }
}
