//! Sandboxes from a `devcontainer.json`: its image, or its Dockerfile to build, plus the ports, the
//! environment, the workspace folder and the post-create command a sandbox can carry over. Features,
//! Compose files and run arguments aren't supported yet. The plan lists what it left out, so the UI
//! can say so before anything is made. This is a small reader of its own: JSON with comments and
//! trailing commas, and only the properties above.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::engine::error::{EngineError, EngineResult};

/// The most of a devcontainer.json Quayside reads.
const MAX_BYTES: u64 = 256 << 10;

#[derive(Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvPair {
    pub key: String,
    pub value: String,
}

/// What a sandbox made from one devcontainer.json gets.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// The devcontainer.json, as a full path.
    pub file: String,
    /// The project folder it belongs to, shared read-write.
    pub folder: String,
    pub name: Option<String>,
    pub image: Option<String>,
    /// The Dockerfile to build and its context, as full paths inside the project folder.
    pub dockerfile: Option<String>,
    pub context: Option<String>,
    /// SHA-256 of the Dockerfile, so a changed one needs a new review.
    pub dockerfile_sha256: Option<String>,
    pub build_args: Vec<EnvPair>,
    pub ports: Vec<u16>,
    pub env: Vec<EnvPair>,
    /// Where the project folder appears in the sandbox.
    pub workspace: String,
    /// postCreateCommand, run once after the first start.
    pub install: Option<String>,
    /// Features it asks for, which sandboxes don't install yet.
    pub features: Vec<String>,
    /// Other settings it has that a sandbox leaves out, in a few words each.
    pub skipped: Vec<String>,
}

/// Removes `//` and `/* */` comments outside strings, and commas before a closing `}` or `]`.
pub fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_string, mut escaped) = (0, false, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match (c, chars.get(i + 1)) {
            ('"', _) => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            (',', _) => {
                let next = chars[i + 1..].iter().position(|c| !c.is_whitespace()).map(|p| chars[i + 1 + p]);
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// The devcontainer.json for a folder: `.devcontainer/devcontainer.json`, `.devcontainer.json`, or
/// the first `.devcontainer/<name>/devcontainer.json`. A path to the file itself is taken as is.
pub fn locate(path: &Path) -> EngineResult<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if !path.is_dir() {
        return Err(EngineError::InvalidInput(format!("There's no folder at {}.", path.display())));
    }
    for candidate in [path.join(".devcontainer").join("devcontainer.json"), path.join(".devcontainer.json")] {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let mut nested: Vec<PathBuf> = std::fs::read_dir(path.join(".devcontainer"))
        .map(|dir| dir.flatten().map(|e| e.path().join("devcontainer.json")).filter(|p| p.is_file()).collect())
        .unwrap_or_default();
    nested.sort();
    nested.into_iter().next().ok_or_else(|| EngineError::InvalidInput(format!("{} has no .devcontainer/devcontainer.json.", path.display())))
}

/// The project folder a devcontainer.json belongs to: the folder holding `.devcontainer`.
fn project_of(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut at = dir;
    while let Some(parent) = at.parent() {
        if at.file_name().is_some_and(|n| n == ".devcontainer") {
            return parent.to_path_buf();
        }
        at = parent;
    }
    dir.to_path_buf()
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A path the devcontainer.json names, relative to its own folder, kept inside the project.
fn inside(project: &Path, base: &Path, relative: &str, what: &str) -> EngineResult<PathBuf> {
    let outside = || EngineError::InvalidInput(format!("The {what} {relative} is outside the project folder, so Quayside won't use it."));
    // Settled on the text first: canonicalize opens the path, and opening `//host/share/…` makes
    // Windows sign in to that host. The repository chooses this text.
    let rooted = Path::new(relative).components().any(|c| matches!(c, std::path::Component::Prefix(_) | std::path::Component::RootDir));
    let joined = crate::stacks::git::lexical(&base.join(relative));
    if rooted || !crate::mounts::may_touch(relative) || !joined.starts_with(crate::stacks::git::lexical(project)) {
        return Err(outside());
    }
    let resolved = joined.canonicalize().map_err(|_| EngineError::InvalidInput(format!("The {what} {relative} isn't there.")))?;
    let root = project.canonicalize().map_err(|e| EngineError::Io(e.to_string()))?;
    if !resolved.starts_with(&root) {
        return Err(outside());
    }
    Ok(resolved)
}

/// Shows a path without Windows' `\\?\` prefix, which `canonicalize` adds.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(text)
}

fn command_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Array(words) => {
            let words: Vec<String> = words.iter().filter_map(Value::as_str).map(quote).collect();
            (!words.is_empty()).then(|| words.join(" "))
        }
        _ => None,
    }
}

/// One word for `sh -c`, quoted when it has to be.
fn quote(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@".contains(c)) {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Reads a devcontainer.json into what a sandbox can use, from its text.
pub fn plan_from(file: &Path, raw: &str) -> EngineResult<Plan> {
    let bad = |e: serde_json::Error| EngineError::InvalidInput(format!("{} isn't valid JSON: {e}.", file.display()));
    let value: Value = serde_json::from_str(&strip_jsonc(raw)).map_err(bad)?;
    let Value::Object(doc) = value else {
        return Err(EngineError::InvalidInput(format!("{} doesn't hold a devcontainer definition.", file.display())));
    };
    let project = project_of(file);
    let base = file.parent().unwrap_or(Path::new("."));
    let build = doc.get("build").and_then(Value::as_object).cloned().unwrap_or_else(Map::new);
    let image = text(doc.get("image"));
    let dockerfile_name = text(build.get("dockerfile")).or_else(|| text(doc.get("dockerFile")));
    if image.is_none() && dockerfile_name.is_none() {
        return Err(EngineError::InvalidInput(if doc.contains_key("dockerComposeFile") {
            "This devcontainer.json starts from a Compose file. A sandbox starts from an image or a Dockerfile.".into()
        } else {
            "This devcontainer.json names no image or Dockerfile.".into()
        }));
    }
    if let Some(image) = &image {
        crate::mcp::tools::image_reference(image).map_err(EngineError::InvalidInput)?;
    }
    let (mut dockerfile, mut context, mut sha) = (None, None, None);
    if let (None, Some(name)) = (&image, &dockerfile_name) {
        let path = inside(&project, base, name, "Dockerfile")?;
        let bytes = std::fs::read(&path).map_err(|e| EngineError::Io(format!("Couldn't read {}: {e}", path.display())))?;
        sha = Some(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect());
        let ctx = text(build.get("context")).or_else(|| text(doc.get("context"))).unwrap_or_else(|| ".".into());
        context = Some(shown(&inside(&project, base, &ctx, "build context")?));
        dockerfile = Some(shown(&path));
    }
    let build_args = build
        .get("args")
        .and_then(Value::as_object)
        .map(|args| args.iter().filter_map(|(k, v)| v.as_str().map(|v| EnvPair { key: k.clone(), value: v.to_string() })).collect())
        .unwrap_or_default();
    let mut skipped = Vec::new();
    let ports = doc
        .get("forwardPorts")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|p| match p {
                    Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
                    Value::String(s) => s.parse().ok(),
                    _ => None,
                })
                .filter(|p| *p > 0)
                .collect::<Vec<u16>>()
        })
        .unwrap_or_default();
    let mut env = Vec::new();
    if let Some(vars) = doc.get("containerEnv").and_then(Value::as_object) {
        for (key, value) in vars {
            match value.as_str() {
                Some(v) if v.contains("${") => skipped.push(format!("containerEnv {key}, which uses a variable")),
                Some(v) if super::keys::name_ok(key) => env.push(EnvPair { key: key.clone(), value: v.to_string() }),
                _ => skipped.push(format!("containerEnv {key}")),
            }
        }
    }
    let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "workspace".into());
    let workspace = match text(doc.get("workspaceFolder")) {
        Some(folder) if folder.starts_with('/') && !folder.contains("${") => folder.trim_end_matches('/').to_string(),
        Some(folder) => {
            skipped.push(format!("workspaceFolder {folder}"));
            format!("/workspaces/{}", super::hostname(&name))
        }
        None => format!("/workspaces/{}", super::hostname(&name)),
    };
    let features: Vec<String> = doc.get("features").and_then(Value::as_object).map(|f| f.keys().cloned().collect()).unwrap_or_default();
    for (key, what) in [
        ("dockerComposeFile", "dockerComposeFile"),
        ("runArgs", "runArgs"),
        ("mounts", "mounts"),
        ("privileged", "privileged"),
        ("capAdd", "capAdd"),
        ("securityOpt", "securityOpt"),
        ("initializeCommand", "initializeCommand, which would run on this computer"),
        ("onCreateCommand", "onCreateCommand"),
        ("postStartCommand", "postStartCommand"),
        ("postAttachCommand", "postAttachCommand"),
    ] {
        if doc.contains_key(key) {
            skipped.push(what.to_string());
        }
    }
    let install = match doc.get("postCreateCommand") {
        Some(Value::Object(_)) => {
            skipped.push("postCreateCommand, which runs commands in parallel".into());
            None
        }
        Some(value) => command_text(value),
        None => None,
    };
    Ok(Plan {
        file: shown(file),
        folder: shown(&project),
        name: text(doc.get("name")),
        image,
        dockerfile,
        context,
        dockerfile_sha256: sha,
        build_args,
        ports,
        env,
        workspace,
        install,
        features,
        skipped,
    })
}

/// Finds and reads the devcontainer.json for a folder (or the file itself).
pub fn read(path: &Path) -> EngineResult<Plan> {
    if !path.is_absolute() {
        return Err(EngineError::InvalidInput("Choose the project folder, as a full path.".into()));
    }
    let file = locate(path)?;
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or_default();
    if size > MAX_BYTES {
        return Err(EngineError::InvalidInput(format!("{} is larger than {} KB, so Quayside didn't read it.", file.display(), MAX_BYTES >> 10)));
    }
    let raw = std::fs::read_to_string(&file).map_err(|e| EngineError::Io(format!("Couldn't read {}: {e}", file.display())))?;
    plan_from(&file, &raw)
}

/// SHA-256 of a file, for checking a devcontainer's Dockerfile hasn't changed since its review.
pub fn sha256_of(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|bytes| Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-devcontainer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".devcontainer")).unwrap();
        dir
    }

    #[test]
    fn comments_and_trailing_commas_are_dropped_outside_strings() {
        let raw = "{\n // the name\n \"name\": \"a // b\", /* block */ \"x\": [1, 2,],\n \"url\": \"http://x/*y*/\",\n}";
        let value: Value = serde_json::from_str(&strip_jsonc(raw)).unwrap();
        assert_eq!(value["name"], "a // b");
        assert_eq!(value["x"], serde_json::json!([1, 2]));
        assert_eq!(value["url"], "http://x/*y*/");
        assert_eq!(strip_jsonc(r#"{"a":"\"//"}"#), r#"{"a":"\"//"}"#, "an escaped quote doesn't end the string");
    }

    #[test]
    fn an_image_devcontainer_carries_its_ports_env_and_command() {
        let dir = project("image");
        let file = dir.join(".devcontainer").join("devcontainer.json");
        let raw = r#"{
            // From the Dev Containers docs
            "name": "Node.js",
            "image": "mcr.microsoft.com/devcontainers/javascript-node:1-22-bookworm",
            "features": { "ghcr.io/devcontainers/features/github-cli:1": {}, },
            "forwardPorts": [3000, "5173", "db:5432"],
            "containerEnv": { "NODE_ENV": "development", "HOME_DIR": "${localEnv:HOME}" },
            "postCreateCommand": ["npm", "install", "--no audit"],
            "runArgs": ["--privileged"],
        }"#;
        std::fs::write(&file, raw).unwrap();
        let plan = read(&dir).unwrap();
        assert_eq!(plan.image.as_deref(), Some("mcr.microsoft.com/devcontainers/javascript-node:1-22-bookworm"));
        assert_eq!((plan.dockerfile.clone(), plan.ports.clone()), (None, vec![3000, 5173]));
        assert_eq!(plan.env, vec![EnvPair { key: "NODE_ENV".into(), value: "development".into() }]);
        assert_eq!(plan.install.as_deref(), Some("npm install '--no audit'"));
        assert_eq!(plan.features, ["ghcr.io/devcontainers/features/github-cli:1"]);
        assert!(plan.skipped.iter().any(|s| s == "runArgs") && plan.skipped.iter().any(|s| s.contains("HOME_DIR")), "{:?}", plan.skipped);
        assert!(plan.workspace.starts_with("/workspaces/quayside-devcontainer-image"), "{}", plan.workspace);
        assert_eq!(PathBuf::from(&plan.folder), PathBuf::from(shown(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dockerfile_devcontainer_builds_inside_the_project_only() {
        let dir = project("dockerfile");
        std::fs::write(dir.join(".devcontainer").join("Dockerfile"), "FROM ubuntu:24.04\n").unwrap();
        let file = dir.join(".devcontainer").join("devcontainer.json");
        std::fs::write(&file, r#"{ "build": { "dockerfile": "Dockerfile", "context": "..", "args": { "VARIANT": "24" } }, "workspaceFolder": "/src" }"#)
            .unwrap();
        let plan = read(&file).unwrap();
        assert!(plan.dockerfile.as_deref().unwrap().ends_with("Dockerfile"));
        assert_eq!(plan.context.as_deref().map(PathBuf::from), Some(PathBuf::from(shown(&dir.canonicalize().unwrap()))));
        assert_eq!(plan.dockerfile_sha256.as_ref().map(String::len), Some(64));
        assert_eq!(plan.build_args, vec![EnvPair { key: "VARIANT".into(), value: "24".into() }]);
        assert_eq!(plan.workspace, "/src");

        std::fs::write(&file, r#"{ "build": { "dockerfile": "Dockerfile", "context": "../.." } }"#).unwrap();
        assert!(read(&file).unwrap_err().to_string().contains("outside the project folder"));
        // A network path is refused from its text, before anything opens it.
        for far in ["//attacker.invalid/s/Dockerfile", r"\\\\attacker.invalid\\s\\Dockerfile", "/etc/Dockerfile"] {
            std::fs::write(&file, format!(r#"{{ "dockerFile": "{far}" }}"#)).unwrap();
            assert!(read(&file).unwrap_err().to_string().contains("outside the project folder"), "{far}");
        }
        std::fs::write(&file, r#"{ "build": { "dockerfile": "Missing.Dockerfile" } }"#).unwrap();
        assert!(read(&file).unwrap_err().to_string().contains("isn't there"));
        std::fs::write(&file, r#"{ "dockerComposeFile": "compose.yaml", "service": "app" }"#).unwrap();
        assert!(read(&file).unwrap_err().to_string().contains("Compose file"));
        std::fs::write(&file, r#"{ "image": "--privileged" }"#).unwrap();
        assert!(read(&file).is_err());
        std::fs::write(&file, "[]").unwrap();
        assert!(read(&file).unwrap_err().to_string().contains("doesn't hold"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_one_says_so() {
        let dir = project("none");
        assert!(read(&dir).unwrap_err().to_string().contains("has no .devcontainer"));
        assert!(read(Path::new("relative")).unwrap_err().to_string().contains("full path"));
        std::fs::create_dir_all(dir.join(".devcontainer").join("python")).unwrap();
        std::fs::write(dir.join(".devcontainer").join("python").join("devcontainer.json"), r#"{ "image": "python:3.13" }"#).unwrap();
        let nested = read(&dir).unwrap();
        assert_eq!(nested.image.as_deref(), Some("python:3.13"));
        assert_eq!(PathBuf::from(&nested.folder), PathBuf::from(shown(&dir)), "the project is the folder holding .devcontainer");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
