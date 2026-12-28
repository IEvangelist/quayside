//! Paths as text. A dev container's labels hold paths from the computer that opened its folder, and
//! a Windows path stays one on any OS, so these work on the text rather than on `std::path`.
//! Matching follows the Dev Container CLI's `normalizeDevContainerLabelPath`: separators and `.` and
//! `..` normalized, the drive letter without case. Quayside compares the rest of a Windows path
//! without case too, as Windows does.

/// `C:\…`, `C:/…` or `\\server\…`.
pub fn is_windows(p: &str) -> bool {
    let b = p.trim().as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || p.trim().starts_with("\\\\")
}

pub fn is_absolute(p: &str) -> bool {
    is_windows(p) || p.trim().starts_with('/') || p.trim().starts_with('\\')
}

/// Separators made one kind (`\` on Windows paths), repeats and `.` dropped, `..` applied.
pub fn tidy(p: &str) -> String {
    let p = p.trim();
    if is_windows(p) {
        let body = p.replace('/', "\\");
        let unc = body.starts_with("\\\\");
        let (prefix, rest) = if unc { ("\\\\", &body[2..]) } else { body.split_at(2) };
        let mut parts: Vec<&str> = Vec::new();
        for segment in rest.split('\\') {
            match segment {
                "" | "." => {}
                // A UNC path keeps its server and share.
                ".." if !unc || parts.len() > 2 => {
                    parts.pop();
                }
                ".." => {}
                s => parts.push(s),
            }
        }
        if unc { format!("{prefix}{}", parts.join("\\")) } else { format!("{prefix}\\{}", parts.join("\\")) }
    } else {
        let absolute = p.starts_with('/');
        let mut parts: Vec<&str> = Vec::new();
        for segment in p.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        let joined = parts.join("/");
        if absolute { format!("/{joined}") } else { joined }
    }
}

/// The last part of a path: `C:\src\shop\` -> `shop`.
pub fn basename(p: &str) -> &str {
    let p = p.trim().trim_end_matches(['\\', '/']);
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

/// The folder a path is in, tidied.
pub fn parent(p: &str) -> String {
    let tidy = tidy(p);
    match tidy.rsplit_once(['\\', '/']) {
        Some(("", _)) => "/".into(),
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

/// `base` with `parts` after it, separated the way `base` is.
pub fn join(base: &str, parts: &[&str]) -> String {
    let sep = if is_windows(base) { "\\" } else { "/" };
    let mut out = base.trim().trim_end_matches(['\\', '/']).to_string();
    for part in parts {
        out.push_str(sep);
        out.push_str(part.trim_matches(['\\', '/']));
    }
    tidy(&out)
}

/// `/mnt/c/src` as Windows names it, `c:\src`: how a path from Docker or VS Code in a WSL distro
/// reads from Windows.
fn from_mnt(p: &str) -> Option<String> {
    let rest = p.trim().strip_prefix("/mnt/")?;
    let mut chars = rest.chars();
    let drive = chars.next().filter(char::is_ascii_alphabetic)?;
    let tail = chars.as_str();
    (tail.is_empty() || tail.starts_with('/')).then(|| format!("{drive}:\\{}", tail.trim_start_matches('/').replace('/', "\\")))
}

/// The form two paths are compared in: tidied, `/mnt/<drive>` read as the drive, and a Windows path
/// in lower case.
pub fn fold(p: &str) -> String {
    let p = from_mnt(p).unwrap_or_else(|| p.to_string());
    let tidy = tidy(&p);
    if is_windows(&tidy) { tidy.to_lowercase() } else { tidy }
}

pub fn same(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// A path as the Dev Container CLI writes it into a label: tidied, with a lower-case drive letter.
pub fn label_form(p: &str) -> String {
    let tidy = tidy(p);
    if is_windows(&tidy) && !tidy.starts_with("\\\\") {
        let mut chars = tidy.chars();
        let drive = chars.next().map(|c| c.to_ascii_lowercase()).unwrap_or_default();
        format!("{drive}{}", chars.as_str())
    } else {
        tidy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_windows_and_posix_paths() {
        assert_eq!(tidy(r"C:/src//shop\.devcontainer\..\Dockerfile"), r"C:\src\shop\Dockerfile");
        assert_eq!(tidy(r"c:\src\shop\"), r"c:\src\shop");
        assert_eq!(tidy(r"\\wsl.localhost\Ubuntu\home\dev\..\..\..\x"), r"\\wsl.localhost\Ubuntu\x", "a share stays");
        assert_eq!(tidy("/home//dev/./src/../shop/"), "/home/dev/shop");
        assert_eq!(tidy("relative/./x"), "relative/x");
    }

    #[test]
    fn compares_the_way_the_dev_container_cli_does() {
        assert!(same(r"C:\Users\Dev\src\shop", r"c:\users\dev\src\shop\"));
        assert!(same("/mnt/c/src/shop", r"C:\src\shop"), "a WSL path to a Windows drive");
        assert!(!same("/home/dev/shop", "/home/dev/Shop"), "Linux paths keep their case");
        assert_eq!(label_form(r"C:/src/shop"), r"c:\src\shop");
        assert_eq!(label_form("/home/dev/shop"), "/home/dev/shop");
    }

    #[test]
    fn names_and_parts() {
        assert_eq!(basename(r"c:\src\shop\"), "shop");
        assert_eq!(basename("/home/dev/api"), "api");
        assert_eq!(parent(r"c:\src\shop\.devcontainer\devcontainer.json"), r"c:\src\shop\.devcontainer");
        assert_eq!(parent("/x"), "/");
        assert_eq!(join(r"c:\src\shop", &[".devcontainer", "devcontainer.json"]), r"c:\src\shop\.devcontainer\devcontainer.json");
        assert_eq!(join("/home/dev/api/", &[".devcontainer.json"]), "/home/dev/api/.devcontainer.json");
        assert!(is_absolute(r"D:\x") && is_absolute("/x") && !is_absolute("../x"));
    }
}
