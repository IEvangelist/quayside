//! Open in VS Code: the `vscode-remote://dev-container+<hex>/<folder in the container>` link VS
//! Code's Dev Containers extension opens, and the `code --folder-uri <link>` that sends it there.
//! The authority is the folder's path in hex; for a configuration other than the folder's default,
//! it's a small JSON object in hex naming the devcontainer.json too, as the extension writes it.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{config, paths};
use crate::engine::error::{EngineError, EngineResult};

/// What Open in VS Code runs, for the page and for tests: the link, and the launcher with its arguments.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpenPlan {
    pub uri: String,
    /// VS Code's command-line launcher, when Quayside found it.
    pub program: Option<String>,
    pub args: Vec<String>,
    /// The same, to type in a terminal.
    pub command: String,
}

#[derive(Serialize)]
struct FileUri<'a> {
    scheme: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    authority: Option<&'a str>,
    path: String,
}

#[derive(Serialize)]
struct Authority<'a> {
    #[serde(rename = "hostPath")]
    host_path: &'a str,
    #[serde(rename = "configFile")]
    config_file: FileUri<'a>,
}

/// A path as a `file:` URI's authority and path: `c:\src\x` is `/c:/src/x`, and
/// `\\wsl.localhost\Ubuntu\home` is authority `wsl.localhost` with path `/Ubuntu/home`.
fn file_uri(path: &str) -> FileUri<'_> {
    let tidy = paths::tidy(path);
    if let Some(unc) = path.trim().strip_prefix("\\\\") {
        let (host, rest) = unc.split_once(['\\', '/']).unwrap_or((unc, ""));
        return FileUri { scheme: "file", authority: Some(host), path: format!("/{}", paths::tidy(rest).replace('\\', "/").trim_start_matches('/')) };
    }
    let slashed = tidy.replace('\\', "/");
    FileUri { scheme: "file", authority: None, path: if slashed.starts_with('/') { slashed } else { format!("/{slashed}") } }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A path inside the container, as a URI path. Everything but unreserved characters and `/` is
/// percent-encoded, so the link is safe inside the double quotes of the command to copy: a
/// devcontainer.json's `workspaceFolder` can't run `$(…)` in the terminal it's pasted into.
fn uri_path(path: &str) -> String {
    let mut out = String::new();
    for b in path.trim().bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~/".contains(&b);
        if keep { out.push(b as char) } else { out.push_str(&format!("%{b:02X}")) }
    }
    if out.starts_with('/') { out } else { format!("/{out}") }
}

/// VS Code's link to a dev container: its folder (and devcontainer.json, when it isn't the
/// folder's default) and the folder to open inside it.
pub fn uri(folder: &str, config_file: &str, workspace_folder: &str) -> String {
    let authority = if config::is_default(config_file, folder) {
        hex(folder.as_bytes())
    } else {
        let json = serde_json::to_string(&Authority { host_path: folder, config_file: file_uri(config_file) }).unwrap_or_default();
        hex(json.as_bytes())
    };
    format!("vscode-remote://dev-container+{authority}{}", uri_path(workspace_folder))
}

/// What Open in VS Code runs: `code --folder-uri <link>`, with the launcher Quayside found.
pub fn plan(folder: &str, config_file: &str, workspace_folder: &str, launcher: Option<&Path>) -> OpenPlan {
    let uri = uri(folder, config_file, workspace_folder);
    let name = launcher.and_then(|l| l.file_stem()).map_or_else(|| "code".to_string(), |s| s.to_string_lossy().into_owned());
    OpenPlan {
        command: format!("{name} --folder-uri \"{uri}\""),
        program: launcher.map(|l| l.to_string_lossy().into_owned()),
        args: vec!["--folder-uri".into(), uri.clone()],
        uri,
    }
}

/// Where VS Code's launcher usually is, after PATH: the user and system installs, then Insiders.
fn usual_places() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut places = Vec::new();
    if cfg!(windows) {
        for (dir, product, cmd) in [
            ("LOCALAPPDATA", "Programs\\Microsoft VS Code", "code.cmd"),
            ("ProgramFiles", "Microsoft VS Code", "code.cmd"),
            ("LOCALAPPDATA", "Programs\\Microsoft VS Code Insiders", "code-insiders.cmd"),
            ("ProgramFiles", "Microsoft VS Code Insiders", "code-insiders.cmd"),
        ] {
            if let Some(base) = env(dir) {
                places.push(base.join(product).join("bin").join(cmd));
            }
        }
    } else if cfg!(target_os = "macos") {
        for (app, cmd) in [("Visual Studio Code.app", "code"), ("Visual Studio Code - Insiders.app", "code-insiders")] {
            places.push(Path::new("/Applications").join(app).join("Contents/Resources/app/bin").join(cmd));
            if let Some(home) = env("HOME") {
                places.push(home.join("Applications").join(app).join("Contents/Resources/app/bin").join(cmd));
            }
        }
    } else {
        places.extend(["/usr/bin/code", "/usr/share/code/bin/code", "/snap/bin/code", "/usr/bin/code-insiders", "/snap/bin/code-insiders"].map(PathBuf::from));
    }
    places
}

/// The first of `names` in any of `dirs`, then the first of `places` that exists.
fn first(dirs: &[PathBuf], names: &[&str], places: &[PathBuf], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    names.iter().flat_map(|n| dirs.iter().map(move |d| d.join(n))).chain(places.iter().cloned()).find(|p| exists(p))
}

/// VS Code's command-line launcher: `code` (or Insiders') on PATH, or where the installers put it.
pub fn find_code() -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let names: &[&str] = if cfg!(windows) { &["code.cmd", "code-insiders.cmd"] } else { &["code", "code-insiders"] };
    first(&dirs, names, &usual_places(), |p| p.is_file())
}

/// Sends the link to VS Code, which opens the dev container in a new window (building it first
/// when it doesn't exist). Quayside doesn't wait for VS Code.
pub fn open(plan: &OpenPlan) -> EngineResult<()> {
    let program = plan
        .program
        .as_deref()
        .ok_or_else(|| EngineError::Unsupported("Quayside can't find VS Code. Install it, or put its code command on your PATH.".into()))?;
    let mut command = std::process::Command::new(program);
    command.args(&plan.args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        crate::engine::cli::fail_without_asking();
        // CREATE_NO_WINDOW: the launcher is a batch file, which would otherwise flash a console.
        command.creation_flags(0x0800_0000);
    }
    command.spawn().map(drop).map_err(|e| EngineError::Io(format!("Quayside couldn't start VS Code: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(text: &str) -> String {
        let bytes: Vec<u8> = (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn the_default_config_is_the_folder_in_hex() {
        let uri = uri(r"c:\Users\dev\src\storefront", r"c:\Users\dev\src\storefront\.devcontainer\devcontainer.json", "/workspaces/storefront");
        assert_eq!(uri, "vscode-remote://dev-container+633a5c55736572735c6465765c7372635c73746f726566726f6e74/workspaces/storefront");
        let hexed = uri.trim_start_matches("vscode-remote://dev-container+").split('/').next().unwrap();
        assert_eq!(unhex(hexed), r"c:\Users\dev\src\storefront");
        assert_eq!(
            super::uri("/home/dev/api", "/home/dev/api/.devcontainer.json", "/workspaces/api"),
            format!("vscode-remote://dev-container+{}/workspaces/api", hex(b"/home/dev/api"))
        );
    }

    #[test]
    fn another_config_names_its_file() {
        let uri = uri(r"c:\src\ml", r"c:\src\ml\.devcontainer\python\devcontainer.json", "/workspaces/ml");
        let hexed = uri.trim_start_matches("vscode-remote://dev-container+").split('/').next().unwrap();
        assert_eq!(unhex(hexed), r#"{"hostPath":"c:\\src\\ml","configFile":{"scheme":"file","path":"/c:/src/ml/.devcontainer/python/devcontainer.json"}}"#);
        assert!(uri.ends_with("/workspaces/ml"));
        let unc = file_uri(r"\\wsl.localhost\Ubuntu\home\dev\api\.devcontainer\go\devcontainer.json");
        assert_eq!((unc.authority, unc.path.as_str()), (Some("wsl.localhost"), "/Ubuntu/home/dev/api/.devcontainer/go/devcontainer.json"));
    }

    #[test]
    fn the_folder_inside_is_a_safe_uri_path() {
        assert!(uri("/x", "/x/.devcontainer.json", "/workspaces/my app #2").ends_with("/workspaces/my%20app%20%232"));
        assert!(uri("/x", "/x/.devcontainer.json", "workspace").ends_with("/workspace"));
        // Nothing a shell expands inside double quotes is left in the command to copy.
        let plan = plan("/x", "/x/.devcontainer.json", "/workspaces/app$(calc)`id`\"!", None);
        assert!(plan.uri.ends_with("/workspaces/app%24%28calc%29%60id%60%22%21"), "{}", plan.uri);
        let link = plan.command.trim_start_matches("code --folder-uri ");
        assert!(link.trim_matches('"').bytes().all(|b| b.is_ascii_alphanumeric() || b":/-._~+%".contains(&b)), "{}", plan.command);
    }

    #[test]
    fn the_command_it_runs() {
        let launcher = if cfg!(windows) {
            Path::new(r"C:\Users\dev\AppData\Local\Programs\Microsoft VS Code\bin\code.cmd")
        } else {
            Path::new("/usr/share/code/bin/code")
        };
        let plan = plan(r"c:\src\shop", r"c:\src\shop\.devcontainer\devcontainer.json", "/workspaces/shop", Some(launcher));
        assert_eq!(plan.program.as_deref(), launcher.to_str());
        assert_eq!(plan.args, ["--folder-uri".to_string(), plan.uri.clone()]);
        assert_eq!(plan.command, format!("code --folder-uri \"{}\"", plan.uri));
        let without = super::plan("/x", "/x/.devcontainer.json", "/workspaces/x", None);
        assert!(without.program.is_none() && without.command.starts_with("code --folder-uri"));
        assert!(matches!(open(&without), Err(EngineError::Unsupported(_))), "nothing runs without a launcher");
    }

    #[test]
    fn path_comes_before_the_usual_places_and_stable_before_insiders() {
        let dirs = [PathBuf::from("/a"), PathBuf::from("/b")];
        let places = [PathBuf::from("/opt/code")];
        let has = |set: &'static [&'static str]| move |p: &Path| set.iter().any(|s| Path::new(s) == p);
        assert_eq!(first(&dirs, &["code", "code-insiders"], &places, has(&["/b/code", "/a/code-insiders", "/opt/code"])), Some(PathBuf::from("/b/code")));
        assert_eq!(first(&dirs, &["code", "code-insiders"], &places, has(&["/a/code-insiders", "/opt/code"])), Some(PathBuf::from("/a/code-insiders")));
        assert_eq!(first(&dirs, &["code"], &places, has(&["/opt/code"])), Some(PathBuf::from("/opt/code")));
        assert_eq!(first(&dirs, &["code"], &places, has(&[])), None);
    }
}
