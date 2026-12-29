//! Quayside inside a Flatpak sandbox (packaging/flatpak). The sandbox has its own `/usr`, so the
//! engine CLIs, package managers and other programs Quayside runs live on the host instead.
//! `cli::find_executable` asks the host where a program is and gets back a one-line script that
//! runs it there through host-run and `flatpak-spawn --host`, so every way Quayside starts a
//! program, a terminal included, reaches the host's copy. Outside a Flatpak nothing here applies.

use std::{
    collections::HashMap,
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use crate::locks::LockExt;

/// The desktop's Background portal, which starts the Flatpak when you sign in.
#[cfg(target_os = "linux")]
pub mod portal;
/// Settings > Startup in the Flatpak, through the portal.
pub mod startup;

/// Flatpak describes the sandbox in this file, in every sandbox.
const INFO: &str = "/.flatpak-info";
/// Runs a program on the host (packaging/flatpak/host-run.sh).
const HOST_RUN: &str = "/app/libexec/quayside/host-run";
/// How this Flatpak was installed, written by its manifest: `bundle`, or the remote's name.
const ORIGIN: &str = "/app/share/quayside/origin";
/// A program found on the host is trusted for a minute. One that wasn't found is looked for
/// again soon, so an engine installed meanwhile shows up when Quayside checks again.
const FOUND_FOR: Duration = Duration::from_secs(60);
const MISSING_FOR: Duration = Duration::from_secs(5);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// Finds a program the way a terminal on the host would: on its PATH, then in the folders where
/// tools usually live (as `cli::complete_path` adds outside the sandbox), then at the fallbacks.
/// Prints the path it found, then that path with its links resolved, which only the host can do.
const LOOKUP: &str = r#"PATH="$PATH:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin:/home/linuxbrew/.linuxbrew/bin:$HOME/.local/bin:$HOME/bin:$HOME/.docker/bin:$HOME/.rd/bin:$HOME/.aspire/bin"
name=$1
shift
found=$(command -v -- "$name" 2>/dev/null)
case $found in /*) ;; *) found= ;; esac
if [ -z "$found" ]; then
  for path in "$@"; do
    if [ -f "$path" ] && [ -x "$path" ]; then found=$path; break; fi
  done
fi
[ -n "$found" ] || exit 1
printf '%s\n' "$found"
readlink -f -- "$found" 2>/dev/null
exit 0"#;

/// Whether Quayside runs inside a Flatpak sandbox.
pub fn active() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| cfg!(target_os = "linux") && Path::new(INFO).is_file())
}

/// What Quayside reads from `/.flatpak-info`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Info {
    /// The Flatpak's ID, `io.github.ievangelist.Quayside` for the published one.
    pub app_id: String,
    /// Where the app's files are on the host.
    pub app_path: Option<PathBuf>,
    /// `x86_64` or `aarch64`.
    pub arch: Option<String>,
}

pub fn info() -> Option<&'static Info> {
    static CELL: OnceLock<Option<Info>> = OnceLock::new();
    CELL.get_or_init(|| if active() { fs::read_to_string(INFO).ok().map(|text| parse_info(&text)).filter(|i| !i.app_id.is_empty()) } else { None }).as_ref()
}

/// Reads the keys Quayside needs from the keyfile Flatpak writes.
fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    let mut group = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match (group, key.trim()) {
            ("Application", "name") => info.app_id = value.to_string(),
            ("Instance", "app-path") => info.app_path = Some(PathBuf::from(value)),
            ("Instance", "arch") => info.arch = Some(value.to_string()),
            _ => {}
        }
    }
    info
}

/// Whether this Flatpak came from a bundle file rather than a remote such as Flathub.
pub fn from_bundle() -> bool {
    fs::read_to_string(ORIGIN).is_ok_and(|origin| origin.trim() == "bundle")
}

/// The command that starts this Flatpak from the host, for agents' MCP configurations. Flatpak
/// exports one next to each installation, such as
/// `~/.local/share/flatpak/exports/bin/io.github.ievangelist.Quayside`.
pub fn launcher() -> Option<PathBuf> {
    info().and_then(launcher_for)
}

/// `app-path` is `<installation>/app/<id>/<arch>/<branch>/<commit>/files`.
fn launcher_for(info: &Info) -> Option<PathBuf> {
    let mut dir = info.app_path.as_deref()?;
    loop {
        let parent = dir.parent()?;
        if dir.file_name().is_some_and(|n| n == info.app_id.as_str()) && parent.file_name().is_some_and(|n| n == "app") {
            return Some(parent.parent()?.join("exports").join("bin").join(&info.app_id));
        }
        dir = parent;
    }
}

/// A folder every instance of this Flatpak shares and the host sees at the same path. The rest of
/// `$XDG_RUNTIME_DIR` is private to each instance, so the MCP socket goes here for `quayside mcp`,
/// run by an agent as another instance, to find it.
#[cfg(unix)]
pub fn shared_runtime_dir() -> Option<PathBuf> {
    let info = info()?;
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("app").join(&info.app_id))
}

/// A program on the host: the path the lookup found, and the file it is once links are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    path: PathBuf,
    real: PathBuf,
}

/// The script that runs `name` on the host, or `None` when the host doesn't have it.
pub fn host_program(name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    let found = lookup(name, fallbacks)?;
    let dir = shim_dir().ok_or_else(|| io::Error::other("the app has no cache folder"));
    match dir.and_then(|dir| write_shim(&dir, name, &found.path)) {
        Ok(shim) => {
            shown().lock_safe().insert(shim.clone(), found);
            Some(shim)
        }
        Err(e) => {
            crate::telemetry::warn("run a host program", name, &e.to_string());
            None
        }
    }
}

/// The host path a script from `host_program` runs, to show people instead of the script.
pub fn host_path(path: &Path) -> Option<PathBuf> {
    shown().lock_safe().get(path).map(|found| found.path.clone())
}

/// `path` as the host knows it: the program when it's a script from `host_program`, otherwise
/// `path` itself. For showing people, and for handing to a program that runs on the host.
pub fn for_host(path: &Path) -> PathBuf {
    host_path(path).unwrap_or_else(|| path.to_path_buf())
}

/// The file a script from `host_program` runs, with its links resolved on the host. The sandbox
/// can't follow them, and package managers know a program by this path.
pub fn host_real_path(path: &Path) -> Option<PathBuf> {
    shown().lock_safe().get(path).map(|found| found.real.clone())
}

fn shown() -> &'static Mutex<HashMap<PathBuf, Found>> {
    static SHOWN: OnceLock<Mutex<HashMap<PathBuf, Found>>> = OnceLock::new();
    SHOWN.get_or_init(Mutex::default)
}

/// When each program was looked for on the host, and where it was found.
type Lookups = HashMap<String, (Instant, Option<Found>)>;

fn lookup(name: &str, fallbacks: &[&str]) -> Option<Found> {
    static CACHE: OnceLock<Mutex<Lookups>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some((at, found)) = cache.lock_safe().get(name)
        && at.elapsed() < if found.is_some() { FOUND_FOR } else { MISSING_FOR }
    {
        return found.clone();
    }
    let found = ask_host(name, fallbacks);
    cache.lock_safe().insert(name.to_string(), (Instant::now(), found.clone()));
    found
}

fn ask_host(name: &str, fallbacks: &[&str]) -> Option<Found> {
    if !valid_name(name) {
        return None;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let mut child = Command::new("flatpak-spawn")
        .arg("--host")
        .arg(format!("--directory={home}"))
        .args(["/bin/sh", "-c", LOOKUP, "sh", name])
        .args(fallbacks)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + LOOKUP_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    if status.success() { parse_lookup(&out) } else { None }
}

/// A plain file name: it names a file in the scripts folder, so no separators, dot names or options.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.starts_with(['-', '.']) && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
}

/// The lookup's answer: an absolute path, then the same with its links resolved when the host
/// could resolve them.
fn parse_lookup(out: &str) -> Option<Found> {
    let absolute = |line: &str| {
        let line = line.trim();
        (line.starts_with('/') && !line.contains('\0')).then(|| PathBuf::from(line))
    };
    let mut lines = out.lines();
    let path = absolute(lines.next()?)?;
    let real = lines.next().and_then(absolute).unwrap_or_else(|| path.clone());
    Some(Found { path, real })
}

/// Quoted for sh, so a path with spaces or quotes stays one word.
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The script for one host program.
fn shim_script(host: &Path) -> String {
    format!("#!/bin/sh\nexec {HOST_RUN} {} \"$@\"\n", sh_quote(&host.to_string_lossy()))
}

/// The scripts live in the app's cache folder, which the sandbox can write to and run programs from.
fn shim_dir() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".var/app").join(&info()?.app_id).join("cache")))?;
    Some(cache.join("host-bin"))
}

fn write_shim(dir: &Path, name: &str, host: &Path) -> io::Result<PathBuf> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let script = shim_script(host);
    if fs::read_to_string(&path).ok().as_deref() != Some(script.as_str()) {
        // Written beside it and renamed, so a program starting at the same moment never sees half a
        // script. Each write has a file of its own, as engines are looked for on several threads.
        let partial = dir.join(format!(".{name}.{}.{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));
        let written = fs::write(&partial, &script).and_then(|()| make_executable(&partial)).and_then(|()| fs::rename(&partial, &path));
        if written.is_err() {
            let _ = fs::remove_file(&partial);
        }
        written?;
    }
    Ok(path)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER_INFO: &str = "[Application]\nname=io.github.ievangelist.Quayside\nruntime=runtime/org.gnome.Platform/x86_64/51\n\n[Instance]\ninstance-id=1234\napp-path=/home/me/.local/share/flatpak/app/io.github.ievangelist.Quayside/x86_64/master/0a1b2c/files\narch=x86_64\nbranch=master\n";

    #[test]
    fn reads_the_sandbox_description() {
        let info = parse_info(USER_INFO);
        assert_eq!(info.app_id, "io.github.ievangelist.Quayside");
        assert_eq!(info.arch.as_deref(), Some("x86_64"));
        assert_eq!(info.app_path.as_deref(), Some(Path::new("/home/me/.local/share/flatpak/app/io.github.ievangelist.Quayside/x86_64/master/0a1b2c/files")));
    }

    #[test]
    fn agents_start_the_flatpak_through_its_exported_command() {
        assert_eq!(launcher_for(&parse_info(USER_INFO)), Some(PathBuf::from("/home/me/.local/share/flatpak/exports/bin/io.github.ievangelist.Quayside")));
        let system = parse_info(
            "[Application]\nname=io.github.ievangelist.Quayside\n[Instance]\napp-path=/var/lib/flatpak/app/io.github.ievangelist.Quayside/aarch64/stable/9f/files\n",
        );
        assert_eq!(launcher_for(&system), Some(PathBuf::from("/var/lib/flatpak/exports/bin/io.github.ievangelist.Quayside")));
        let unknown = parse_info("[Application]\nname=io.github.ievangelist.Quayside\n[Instance]\napp-path=/somewhere/else/files\n");
        assert_eq!(launcher_for(&unknown), None);
    }

    #[test]
    fn a_shim_runs_its_host_path_as_one_word() {
        assert_eq!(shim_script(Path::new("/usr/bin/docker")), "#!/bin/sh\nexec /app/libexec/quayside/host-run '/usr/bin/docker' \"$@\"\n");
        assert_eq!(shim_script(Path::new("/home/me/my tools/it's")), "#!/bin/sh\nexec /app/libexec/quayside/host-run '/home/me/my tools/it'\\''s' \"$@\"\n");
    }

    #[test]
    fn only_plain_program_names_become_scripts() {
        for name in ["docker", "docker-credential-secretservice", "kubectl", "podman-compose", "g++"] {
            assert!(valid_name(name), "{name}");
        }
        for name in ["", ".", "..", "../docker", "a/b", "docker ps", "-rf", ".hidden"] {
            assert!(!valid_name(name), "{name}");
        }
        let found = |path: &str, real: &str| Some(Found { path: PathBuf::from(path), real: PathBuf::from(real) });
        assert_eq!(parse_lookup("/usr/bin/docker\n/usr/bin/docker\n"), found("/usr/bin/docker", "/usr/bin/docker"));
        assert_eq!(parse_lookup("/bin/podman\n/usr/bin/podman\n"), found("/bin/podman", "/usr/bin/podman"));
        assert_eq!(parse_lookup("/usr/bin/docker\n"), found("/usr/bin/docker", "/usr/bin/docker"), "a host without readlink -f");
        assert_eq!(parse_lookup("docker\n"), None, "a builtin or alias isn't a program");
        assert_eq!(parse_lookup(""), None);
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-flatpak-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    // dpkg and rpm know a program by its real file, and only the host can resolve a link to it.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_lookup_finds_a_program_and_resolves_its_links() {
        let dir = scratch("lookup");
        let real = dir.join("podman-real");
        fs::write(&real, "#!/bin/sh\n").unwrap();
        make_executable(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("podman")).unwrap();
        let resolved = fs::canonicalize(&real).unwrap();
        let run = |name: &str, fallbacks: &[&str]| {
            let out = Command::new("/bin/sh").args(["-c", LOOKUP, "sh", name]).args(fallbacks).env("PATH", &dir).output().unwrap();
            if out.status.success() { parse_lookup(&String::from_utf8_lossy(&out.stdout)) } else { None }
        };
        assert_eq!(run("podman", &[]), Some(Found { path: dir.join("podman"), real: resolved.clone() }));
        let fallback = real.to_string_lossy();
        assert_eq!(run("not-on-path", &["/nowhere/podman", &fallback]), Some(Found { path: real.clone(), real: resolved }));
        assert_eq!(run("not-on-path", &["/nowhere/podman"]), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn threads_writing_the_same_script_each_finish_it() {
        let dir = scratch("shims");
        let hosts = [Path::new("/usr/bin/docker"), Path::new("/usr/local/bin/docker")];
        std::thread::scope(|s| {
            for t in 0..8 {
                let dir = &dir;
                s.spawn(move || {
                    for i in 0..25 {
                        write_shim(dir, "docker", hosts[(t + i) % 2]).unwrap();
                    }
                });
            }
        });
        let script = fs::read_to_string(dir.join("docker")).unwrap();
        assert!(hosts.iter().any(|h| script == shim_script(h)), "{script:?}");
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["docker"], "no partial files are left behind");
        let _ = fs::remove_dir_all(&dir);
    }
}
