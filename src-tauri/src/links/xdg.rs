//! quayside:// links on Linux desktops. A .deb or .rpm declares the scheme in the desktop file it
//! installs: Tauri's bundler writes `MimeType=x-scheme-handler/quayside` from
//! `plugins.deep-link.desktop.schemes`, and the desktop database makes it the default. Releases up
//! to 0.11.2 also registered every copy at its first start with the deep-link plugin's
//! `register_all()`, which writes `~/.local/share/applications/quayside-handler.desktop`, a line
//! naming it in `~/.config/mimeapps.list` and one in that folder's `mimeinfo.cache`. Uninstalling
//! the package left them, so links went to a program that was gone. A package now removes them at
//! start; an AppImage, which nothing else registers, keeps registering itself.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

/// Where a package manager puts the program it installs.
const PACKAGE_DIRS: &[&str] = &["/usr/bin", "/usr/lib", "/usr/lib64"];

/// The handler the deep-link plugin writes for `exe`: `<file name>-handler.desktop`.
pub fn handler_name(exe: &Path) -> Option<String> {
    exe.file_name().map(|name| format!("{}-handler.desktop", name.to_string_lossy()))
}

/// Whether this copy came from a .deb or .rpm: the package manager put the program in /usr/bin or
/// /usr/lib, and the AppImage's runtime, which sets `APPIMAGE`, didn't start it.
pub fn packaged(exe: &Path, appimage: Option<&OsStr>) -> bool {
    appimage.is_none_or(OsStr::is_empty) && PACKAGE_DIRS.iter().any(|dir| exe.starts_with(dir))
}

/// The folder handlers go in, and the lists that can name one, from `$HOME`, `$XDG_DATA_HOME` and
/// `$XDG_CONFIG_HOME`: `$XDG_DATA_HOME/applications` (`~/.local/share/applications`), the
/// `mimeapps.list` xdg-mime writes in `$XDG_CONFIG_HOME`, the one older versions wrote beside the
/// handlers, and the `mimeinfo.cache` update-desktop-database writes there. A relative XDG folder is
/// ignored, as the XDG base directory specification says.
pub fn places(home: Option<OsString>, data_home: Option<OsString>, config_home: Option<OsString>) -> Option<(PathBuf, Vec<PathBuf>)> {
    let home = home.map(PathBuf::from).filter(|h| h.has_root())?;
    let dir = |value: Option<OsString>, default: &str| value.map(PathBuf::from).filter(|p| p.has_root()).unwrap_or_else(|| home.join(default));
    let applications = dir(data_home, ".local/share").join("applications");
    let lists = vec![dir(config_home, ".config").join("mimeapps.list"), applications.join("mimeapps.list"), applications.join("mimeinfo.cache")];
    Some((applications, lists))
}

/// What removing an old handler changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// The handler's desktop file.
    pub handler: Option<PathBuf>,
    /// The lists that named it.
    pub lists: Vec<PathBuf>,
}

impl Removed {
    pub fn is_empty(&self) -> bool {
        self.handler.is_none() && self.lists.is_empty()
    }
}

/// Removes the handler an earlier version of this copy wrote in `applications`, and every line in
/// `lists` that names it. A handler that starts another program that's still there, such as an
/// AppImage you keep as well, stays, and so do its lines.
pub fn remove_old_handler(applications: &Path, lists: &[PathBuf], exe: &Path) -> io::Result<Removed> {
    let mut removed = Removed::default();
    let Some(name) = handler_name(exe) else { return Ok(removed) };
    let handler = applications.join(&name);
    match fs::read_to_string(&handler) {
        Ok(text) => {
            if exec_program(&text).is_some_and(|program| program.exists() && !same_file(&program, exe)) {
                return Ok(removed);
            }
            fs::remove_file(&handler)?;
            removed.handler = Some(handler);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    for list in lists {
        let text = match fs::read_to_string(list) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if let Some(text) = without(&text, &name) {
            // Written in place rather than renamed over, so a list that links into a dotfiles
            // folder stays a link.
            fs::write(list, text)?;
            removed.lists.push(list.clone());
        }
    }
    Ok(removed)
}

/// `text`, a `mimeapps.list` or `mimeinfo.cache`, without `name` in any of its lists: a line that
/// names only `name` goes, a line that names others too keeps them. Every other byte stays as it
/// was, line endings included. `None` when no line names it.
pub fn without(text: &str, name: &str) -> Option<String> {
    let mut changed = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let ending = &line[body.len()..];
        if !body.trim_start().starts_with(['#', '['])
            && let Some((key, value)) = body.split_once('=')
            && value.split(';').any(|entry| entry.trim() == name)
        {
            changed = true;
            let kept: Vec<&str> = value.split(';').filter(|entry| !entry.trim().is_empty() && entry.trim() != name).collect();
            if !kept.is_empty() {
                out.push_str(key);
                out.push('=');
                out.push_str(&kept.join(";"));
                if value.trim_end().ends_with(';') {
                    out.push(';');
                }
                out.push_str(ending);
            }
            continue;
        }
        out.push_str(line);
    }
    changed.then_some(out)
}

/// The program a desktop file's `Exec` line starts: its first word, which the deep-link plugin
/// writes in quotes as it is (`Exec="/usr/bin/quayside" %u`), and older versions without them.
fn exec_program(desktop: &str) -> Option<PathBuf> {
    let value = desktop.lines().map(str::trim).find_map(|line| line.strip_prefix("Exec="))?.trim_start();
    let program = match value.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => value.split_whitespace().next()?,
    };
    let program = PathBuf::from(program);
    program.has_root().then_some(program)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HANDLER: &str = "quayside-handler.desktop";

    fn fixture(name: &str) -> String {
        fs::read_to_string(crate::persist::fixtures::path(&format!("xdg/{name}"))).unwrap()
    }

    #[test]
    fn takes_the_old_handler_out_of_a_list_and_leaves_every_other_line() {
        let before = fixture("mimeapps.list");
        let after = without(&before, HANDLER).expect("the list names the handler");
        assert_eq!(after, fixture("mimeapps-without-handler.list"));
        let others = |text: &str| text.split_inclusive('\n').filter(|l| !l.starts_with("x-scheme-handler/quayside=")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(others(&after), others(&before), "every other line stays byte for byte, comments and blank lines too");
        assert_eq!(without(&after, HANDLER), None, "nothing more to take out");
    }

    #[test]
    fn keeps_line_endings_and_the_other_handlers_on_a_line() {
        assert_eq!(without("[A]\r\nx=quayside-handler.desktop\r\ny=b.desktop\r\n", HANDLER).as_deref(), Some("[A]\r\ny=b.desktop\r\n"));
        assert_eq!(without("x=a.desktop;quayside-handler.desktop", HANDLER).as_deref(), Some("x=a.desktop"));
        assert_eq!(without("x=quayside-handler.desktop;a.desktop;\n", HANDLER).as_deref(), Some("x=a.desktop;\n"));
        assert_eq!(without("[MIME Cache]\nx-scheme-handler/quayside=quayside-handler.desktop;\n", HANDLER).as_deref(), Some("[MIME Cache]\n"));
        assert_eq!(without("# x=quayside-handler.desktop\nx=quayside-handler.desktop.bak;\n", HANDLER), None, "comments and other names stay");
        assert_eq!(without("", HANDLER), None);
    }

    #[test]
    fn tells_a_package_from_an_appimage_by_where_it_runs_from() {
        let appimage = OsStr::new("/home/me/Applications/Quayside.AppImage");
        for exe in ["/usr/bin/quayside", "/usr/lib/quayside/quayside", "/usr/lib64/quayside/quayside"] {
            assert!(packaged(Path::new(exe), None), "{exe}");
            assert!(!packaged(Path::new(exe), Some(appimage)), "{exe} started by the AppImage runtime");
        }
        assert!(packaged(Path::new("/usr/bin/quayside"), Some(OsStr::new(""))), "an empty APPIMAGE isn't an AppImage");
        for exe in [
            "/tmp/.mount_QuaysiAbC123/usr/bin/quayside",
            "/home/me/Applications/Quayside.AppImage",
            "/home/me/quayside/src-tauri/target/debug/quayside",
            "/opt/quayside/quayside",
            "/usr/local/bin/quayside",
            "/usr/binx/quayside",
        ] {
            assert!(!packaged(Path::new(exe), None), "{exe}");
        }
    }

    #[test]
    fn finds_the_lists_under_the_xdg_folders() {
        let os = |value: &str| Some(OsString::from(value));
        let (applications, lists) = places(os("/home/me"), None, None).unwrap();
        assert_eq!(applications, Path::new("/home/me/.local/share/applications"));
        assert_eq!(lists, [PathBuf::from("/home/me/.config/mimeapps.list"), applications.join("mimeapps.list"), applications.join("mimeinfo.cache")]);
        let (applications, lists) = places(os("/home/me"), os("/data"), os("relative")).unwrap();
        assert_eq!(applications, Path::new("/data/applications"));
        assert_eq!(lists[0], Path::new("/home/me/.config/mimeapps.list"), "a relative XDG folder is ignored");
        assert_eq!(places(None, os("/data"), None), None);
        assert_eq!(places(os("relative"), None, None), None);
    }

    #[test]
    fn reads_the_program_from_exec() {
        let exec = |line: &str| exec_program(&format!("[Desktop Entry]\nType=Application\n{line}\nNoDisplay=true\n"));
        assert_eq!(exec(r#"Exec="/usr/bin/quayside" %u"#), Some(PathBuf::from("/usr/bin/quayside")));
        assert_eq!(exec("Exec=/usr/bin/quayside %u"), Some(PathBuf::from("/usr/bin/quayside")));
        assert_eq!(exec(r#"Exec="/home/me/My Apps/Quayside.AppImage" %u"#), Some(PathBuf::from("/home/me/My Apps/Quayside.AppImage")));
        assert_eq!(exec("Exec=quayside %u"), None, "not a path");
        assert_eq!(exec(r#"Exec="/usr/bin/quayside"#), None, "an unclosed quote");
        assert_eq!(exec_program("[Desktop Entry]\nName=Quayside\n"), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-links-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("applications")).unwrap();
        fs::create_dir_all(dir.join("config")).unwrap();
        dir
    }

    /// What the deep-link plugin writes for a program.
    fn handler_for(program: &Path) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=Quayside\nExec=\"{}\" %u\nTerminal=false\nMimeType=x-scheme-handler/quayside\nNoDisplay=true\n",
            program.display()
        )
    }

    #[test]
    fn a_package_removes_the_handler_it_wrote_and_the_lines_naming_it() {
        let dir = scratch("remove");
        let exe = dir.join("quayside");
        fs::write(&exe, b"").unwrap();
        let applications = dir.join("applications");
        let lists = [dir.join("config").join("mimeapps.list"), applications.join("mimeinfo.cache"), applications.join("mimeapps.list")];
        fs::write(applications.join(HANDLER), handler_for(&exe)).unwrap();
        fs::write(&lists[0], "[Default Applications]\nx-scheme-handler/quayside=quayside-handler.desktop\ntext/html=firefox.desktop\n").unwrap();
        fs::write(&lists[1], "[MIME Cache]\nx-scheme-handler/quayside=quayside-handler.desktop;\n").unwrap();

        let removed = remove_old_handler(&applications, &lists, &exe).unwrap();
        assert_eq!(removed.handler, Some(applications.join(HANDLER)));
        assert_eq!(removed.lists, &lists[..2], "a list that isn't there is skipped");
        assert!(!applications.join(HANDLER).exists());
        assert_eq!(fs::read_to_string(&lists[0]).unwrap(), "[Default Applications]\ntext/html=firefox.desktop\n");
        assert_eq!(fs::read_to_string(&lists[1]).unwrap(), "[MIME Cache]\n");
        assert!(remove_old_handler(&applications, &lists, &exe).unwrap().is_empty(), "once is enough");

        // A handler for a program that's gone goes too.
        fs::write(applications.join(HANDLER), handler_for(&dir.join("gone").join("Quayside.AppImage"))).unwrap();
        fs::write(&lists[0], "[Default Applications]\nx-scheme-handler/quayside=quayside-handler.desktop\n").unwrap();
        let removed = remove_old_handler(&applications, &lists, &exe).unwrap();
        assert!(removed.handler.is_some());
        assert_eq!(removed.lists, &lists[..1]);
        // And so do lines naming a handler that isn't there any more.
        fs::write(&lists[0], "[Default Applications]\nx-scheme-handler/quayside=quayside-handler.desktop\n").unwrap();
        assert_eq!(remove_old_handler(&applications, &lists, &exe).unwrap(), Removed { handler: None, lists: vec![lists[0].clone()] });
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_appimage_the_user_keeps_keeps_its_handler() {
        let dir = scratch("keep");
        let exe = dir.join("quayside");
        let appimage = dir.join("Quayside.AppImage");
        fs::write(&exe, b"").unwrap();
        fs::write(&appimage, b"").unwrap();
        let applications = dir.join("applications");
        let list = dir.join("config").join("mimeapps.list");
        let handler = handler_for(&appimage);
        fs::write(applications.join(HANDLER), &handler).unwrap();
        fs::write(&list, "[Default Applications]\nx-scheme-handler/quayside=quayside-handler.desktop\n").unwrap();
        assert!(remove_old_handler(&applications, std::slice::from_ref(&list), &exe).unwrap().is_empty());
        assert_eq!(fs::read_to_string(applications.join(HANDLER)).unwrap(), handler);
        assert!(fs::read_to_string(&list).unwrap().contains(HANDLER));
        let _ = fs::remove_dir_all(&dir);
    }
}
