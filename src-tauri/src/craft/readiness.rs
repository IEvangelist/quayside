//! Publish readiness: whether a local image is ready to push, and what to fix first. Every check
//! is a pure function over facts gathered elsewhere (the image's configuration and history, its
//! final filesystem when Quayside has read its layers, a saved vulnerability scan and SBOM), so
//! the verdict is the same for the window and for agents.

use serde::Serialize;
use serde_json::Value;

use crate::{
    layers::{Contents, SuggestionKind},
    security::Summary,
};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Worth knowing; doesn't count against the verdict.
    Info,
    /// Not checked yet: an action can find out.
    Unknown,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    ReadLayers,
    Scan,
    ListPackages,
    OpenTab { tab: &'static str },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: &'static str,
    pub status: Status,
    pub title: String,
    pub detail: String,
    pub fix: Option<String>,
    pub snippet: Option<String>,
    /// Paths, names or steps that back it up. Never secret values.
    pub evidence: Vec<String>,
    pub action: Option<Action>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub items: Vec<Item>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub image: String,
    pub image_id: String,
    pub ready: bool,
    pub failures: usize,
    pub warnings: usize,
    pub unknown: usize,
    pub groups: Vec<Group>,
    pub layers_read: bool,
    /// The image it's based on, for base image advice: its label, or the build's Dockerfile.
    pub base: Option<String>,
}

/// What readiness is judged on.
pub struct Facts<'a> {
    pub reference: &'a str,
    pub image_id: &'a str,
    /// `docker inspect` of the image.
    pub inspect: &'a Value,
    /// Raw history steps (`created_by`), when the engine reports them.
    pub history: Option<Vec<String>>,
    pub contents: Option<&'a Contents>,
    pub scan: Option<&'a Summary>,
    pub sbom: bool,
    /// The final FROM of the Dockerfile that built it, when Quayside did.
    pub built_from: Option<String>,
}

const OCI_LABELS: [(&str, &str); 5] = [
    ("org.opencontainers.image.source", "https://github.com/<owner>/<repo>"),
    ("org.opencontainers.image.version", "1.0.0"),
    ("org.opencontainers.image.revision", "<git commit>"),
    ("org.opencontainers.image.licenses", "MIT"),
    ("org.opencontainers.image.description", "<what it does>"),
];
const INITS: [&str; 5] = ["tini", "dumb-init", "catatonit", "s6-svscan", "/init"];
/// Files that are usually credentials, wherever they sit.
const SECRET_FILES: [&str; 12] =
    [".env", "id_rsa", "id_ecdsa", "id_ed25519", "id_dsa", ".npmrc", ".pypirc", ".netrc", ".git-credentials", "credentials", "credentials.json", ".dockercfg"];
const MAX_EVIDENCE: usize = 8;
/// Keys that are published on purpose, such as the `GPG_KEY` official images verify downloads with.
static PUBLIC_KEYS: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)\b\w*(gpg|public)\w*[= ]\S+").expect("public key pattern"));
const GB: u64 = 1 << 30;

fn item(id: &'static str, status: Status, title: impl Into<String>, detail: impl Into<String>) -> Item {
    Item { id, status, title: title.into(), detail: detail.into(), fix: None, snippet: None, evidence: Vec::new(), action: None }
}

impl Item {
    fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }
    fn snippet(mut self, s: impl Into<String>) -> Self {
        self.snippet = Some(s.into());
        self
    }
    fn evidence(mut self, e: Vec<String>) -> Self {
        let more = e.len().saturating_sub(MAX_EVIDENCE);
        self.evidence = e.into_iter().take(MAX_EVIDENCE).collect();
        if more > 0 {
            self.evidence.push(format!("and {more} more"));
        }
        self
    }
    fn action(mut self, a: Action) -> Self {
        self.action = Some(a);
        self
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn runtime(f: &Facts) -> Group {
    let config = f.inspect.get("Config").unwrap_or(&Value::Null);
    let mut items = Vec::new();

    let user = text(config, "/User").unwrap_or("");
    let name = user.split(':').next().unwrap_or("");
    items.push(if name.is_empty() || name == "root" || name == "0" {
        item("user", Status::Fail, "Runs as root", "The image doesn't set a user, so its process runs as root. Anyone who breaks into the container starts with full control of it, and of host folders mounted into it.")
            .fix("Create a user with a fixed UID in the Dockerfile and switch to it before CMD.")
            .snippet("RUN useradd --create-home --uid 10001 app\nUSER app")
    } else {
        item("user", Status::Pass, format!("Runs as {user}"), "The process doesn't run as root.")
    });

    let health = strings(config.pointer("/Healthcheck/Test"));
    items.push(if health.first().is_some_and(|t| t != "NONE") {
        item("healthcheck", Status::Pass, "Has a health check", "Docker and compose can tell when the app is ready or stuck.").evidence(vec![health[1..].join(" ")])
    } else {
        item("healthcheck", Status::Warn, "No health check", "Without one, Docker reports the container as running even when the app inside has hung. Compose can't wait for it to be ready. Kubernetes ignores it and uses probes, so skip this if that's where it runs.")
            .fix("Add a HEALTHCHECK that asks the app itself, using a tool the image has.")
            .snippet("HEALTHCHECK --interval=30s --timeout=3s --retries=3 \\\n  CMD wget -qO- http://localhost:8080/health || exit 1")
    });

    let entrypoint = strings(config.get("Entrypoint"));
    let cmd = strings(config.get("Cmd"));
    let first: Vec<&String> = entrypoint.iter().chain(cmd.iter()).collect();
    let shell = first.len() >= 2 && (first[0] == "/bin/sh" || first[0] == "sh" || first[0] == "/bin/bash") && first[1] == "-c";
    let init = first.iter().any(|w| INITS.iter().any(|i| w.ends_with(i)));
    items.push(if first.is_empty() {
        item("signals", Status::Info, "No default command", "docker run needs a command for this image.")
    } else if init {
        item("signals", Status::Pass, "An init process handles signals", "It forwards SIGTERM to your program and reaps zombie processes.")
    } else if shell {
        let joined = first.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ");
        item("signals", Status::Warn, "A shell is process 1", "The command runs through /bin/sh -c, so the shell gets SIGTERM and doesn't pass it on. docker stop waits 10 seconds and then kills the app without a clean shutdown.")
            .fix("Use the exec form of CMD or ENTRYPOINT, or start the command with exec.")
            .evidence(vec![joined])
    } else {
        item("signals", Status::Pass, "Your program is process 1", "It gets SIGTERM directly when the container stops.")
    });
    Group { id: "runtime", title: "Runtime", items }
}

fn secrets(f: &Facts) -> Group {
    let mut items = Vec::new();
    let env = strings(f.inspect.pointer("/Config/Env"));
    let leaked: Vec<String> = env
        .iter()
        .filter_map(|e| e.split_once('='))
        .filter(|(k, v)| {
            !v.is_empty() && crate::mcp::redact::secret_name(k) && !k.to_ascii_uppercase().contains("GPG") && !k.to_ascii_uppercase().contains("PUBLIC")
        })
        .map(|(k, _)| k.to_string())
        .collect();
    items.push(if leaked.is_empty() {
        item("env", Status::Pass, "No secrets in its environment", "None of its environment variables look like passwords, tokens or keys.")
    } else {
        item("env", Status::Fail, "Its environment holds secrets", "ENV values are part of the image. Anyone who can pull it reads them with docker inspect.")
            .fix("Remove them from the Dockerfile and pass them when the container starts, or as build secrets.")
            .evidence(leaked)
            .action(Action::OpenTab { tab: "config" })
    });

    match &f.history {
        Some(steps) => {
            let hits: Vec<String> = steps
                .iter()
                .enumerate()
                .filter(|(_, s)| crate::ai::redact::redact(&PUBLIC_KEYS.replace_all(s, "")).count > 0)
                .map(|(i, _)| format!("Step {}", i + 1))
                .collect();
            items.push(if hits.is_empty() {
                item("history", Status::Pass, "No secrets in its build history", "Its build steps don't show passwords, tokens or keys.")
            } else {
                item("history", Status::Fail, "Its build history shows a secret", "docker history shows every step's command, with the build arguments it used. A secret passed with --build-arg or typed into a RUN is readable by anyone who pulls the image.")
                    .fix("Rebuild with the secret passed as a build secret (RUN --mount=type=secret), then rotate it.")
                    .evidence(hits)
                    .action(Action::OpenTab { tab: "layers" })
            });
        }
        None => items.push(item(
            "history",
            Status::Info,
            "Build history isn't available",
            "This engine doesn't report image history, so Quayside can't check its steps for secrets.",
        )),
    }

    match f.contents {
        Some(c) => {
            let found: Vec<String> = c
                .files
                .iter()
                .filter(|file| !file.dir && !file.link)
                .filter(|file| {
                    let name = file.path.rsplit('/').next().unwrap_or("");
                    let keyish = name.ends_with(".key") || name.ends_with(".pem") && file.path.contains("private");
                    let system = file.path.starts_with("usr/") || file.path.starts_with("etc/ssl") || file.path.starts_with("etc/pki");
                    let env_file = name.starts_with(".env") && !name.ends_with(".example") && !name.ends_with(".sample") && name != ".envrc";
                    !system
                        && (SECRET_FILES.contains(&name)
                            || env_file
                            || keyish
                            || file.path.ends_with(".aws/credentials")
                            || file.path.ends_with(".docker/config.json"))
                })
                .map(|file| format!("/{}", file.path))
                .collect();
            items.push(if found.is_empty() {
                item("files", Status::Pass, "No credential files", "No .env files, private keys or credential files in its filesystem.")
            } else {
                item(
                    "files",
                    Status::Fail,
                    "It contains credential files",
                    "These files are in the image, so anyone who pulls it can read them. A file a later step deletes is still in the earlier layer.",
                )
                .fix("Add them to .dockerignore, or copy only what the app needs, then rebuild and rotate anything they held.")
                .evidence(found)
                .action(Action::OpenTab { tab: "layers" })
            });
        }
        None => items.push(not_read("files", "Credential files not checked")),
    }
    Group { id: "secrets", title: "Secrets", items }
}

fn not_read(id: &'static str, title: &str) -> Item {
    item(id, Status::Unknown, title, "Quayside reads the image's layers to check its files. That takes a moment for a large image.").action(Action::ReadLayers)
}

fn contents(f: &Facts) -> Group {
    let mut items = Vec::new();
    let Some(c) = f.contents else {
        items.push(not_read("contents", "Contents not checked"));
        return Group { id: "contents", title: "Contents", items };
    };
    let e = &c.efficiency;
    let wasted_mb = e.wasted_bytes as f64 / 1e6;
    let score = (e.score * 100.0).round();
    items.push(if e.score >= 0.95 || e.wasted_bytes < 5_000_000 {
        item("efficiency", Status::Pass, format!("Efficiency {score}%"), format!("{wasted_mb:.1} MB is stored more than once or deleted in a later layer."))
    } else {
        item(
            "efficiency",
            Status::Warn,
            format!("Efficiency {score}%: {wasted_mb:.0} MB wasted"),
            "Files a later step changes or deletes are still stored in the layer that added them, so everyone who pulls the image downloads them.",
        )
        .fix("Clean up in the same RUN that creates the files, or use a multi-stage build.")
        .action(Action::OpenTab { tab: "efficiency" })
    });
    if let Some(s) = e.suggestions.iter().find(|s| s.kind == SuggestionKind::BuildTools) {
        items.push(
            item("build-tools", Status::Warn, "It ships build tools", s.detail.clone())
                .fix("Build in an earlier stage and copy only the output into the final image.")
                .evidence(s.files.iter().map(|f| f.path.clone()).collect())
                .action(Action::OpenTab { tab: "efficiency" }),
        );
    }
    let writable: Vec<String> = c.files.iter().filter(|f| !f.dir && !f.link && f.mode & 0o002 != 0).map(|f| format!("/{}", f.path)).collect();
    items.push(if writable.is_empty() {
        item("writable", Status::Pass, "No files writable by everyone", "Only their owners can change the image's files.")
    } else {
        item(
            "writable",
            Status::Warn,
            "Some files are writable by everyone",
            "Any user in the container can change these, including a process that's been broken into.",
        )
        .fix("Give the files to the user that needs them (COPY --chown) and drop the world-writable bit.")
        .evidence(writable)
        .action(Action::OpenTab { tab: "layers" })
    });
    let setuid: Vec<String> = c.files.iter().filter(|f| !f.dir && !f.link && f.mode & 0o6000 != 0).map(|f| format!("/{}", f.path)).collect();
    if !setuid.is_empty() {
        items.push(
            item("setuid", Status::Info, format!("{} setuid or setgid programs", setuid.len()), "These run with their owner's rights whoever starts them. Distribution images ship a few (su, passwd, mount); distroless and chiseled images have none.")
                .evidence(setuid),
        );
    }
    let has = |p: &str| c.files.iter().any(|f| f.path == p);
    let shell = ["bin/sh", "bin/bash", "bin/ash", "usr/bin/bash"].iter().any(|p| has(p));
    let managers: Vec<&str> =
        [("usr/bin/apt-get", "apt"), ("sbin/apk", "apk"), ("usr/bin/dnf", "dnf"), ("usr/bin/yum", "yum"), ("usr/bin/microdnf", "microdnf")]
            .iter()
            .filter(|(p, _)| has(p))
            .map(|(_, n)| *n)
            .collect();
    if shell || !managers.is_empty() {
        let mut what = Vec::new();
        if shell {
            what.push("a shell".to_string());
        }
        if !managers.is_empty() {
            what.push(format!("a package manager ({})", managers.join(", ")));
        }
        items.push(item(
            "tools",
            Status::Info,
            format!("It includes {}", what.join(" and ")),
            "Handy for debugging. Someone who breaks in can use them too. Distroless and chiseled images leave them out.",
        ));
    }
    Group { id: "contents", title: "Contents", items }
}

fn supply(f: &Facts) -> Group {
    let mut items = Vec::new();
    items.push(match f.scan {
        None => item(
            "vulnerabilities",
            Status::Unknown,
            "Not scanned for vulnerabilities",
            "Scan it with Trivy or Grype to find known vulnerabilities in its packages.",
        )
        .action(Action::Scan),
        Some(s) if s.critical > 0 => item(
            "vulnerabilities",
            Status::Fail,
            format!("{} critical vulnerabilities", s.critical),
            format!("The last scan found {} critical and {} high. {} have a fixed version.", s.critical, s.high, s.fixable),
        )
        .fix("Rebuild on a newer base image tag, and update the packages that have fixes.")
        .action(Action::OpenTab { tab: "security" }),
        Some(s) if s.high > 0 => item(
            "vulnerabilities",
            Status::Warn,
            format!("{} high vulnerabilities", s.high),
            format!("The last scan found {} high. {} have a fixed version.", s.high, s.fixable),
        )
        .fix("Rebuild on a newer base image tag, and update the packages that have fixes.")
        .action(Action::OpenTab { tab: "security" }),
        Some(s) => {
            item("vulnerabilities", Status::Pass, "No critical or high vulnerabilities", format!("The last scan found {} medium and {} low.", s.medium, s.low))
                .action(Action::OpenTab { tab: "security" })
        }
    });
    items.push(if f.sbom {
        item("sbom", Status::Pass, "Its packages are listed", "Quayside has its SBOM, which you can attach when you publish.")
            .action(Action::OpenTab { tab: "packages" })
    } else {
        item("sbom", Status::Unknown, "No SBOM yet", "An SBOM lists every package in the image, so people who pull it can check what's inside.")
            .action(Action::ListPackages)
    });
    let labels = f.inspect.pointer("/Config/Labels").and_then(Value::as_object);
    let missing: Vec<(&str, &str)> = OCI_LABELS.iter().filter(|(k, _)| !labels.is_some_and(|l| l.contains_key(*k))).copied().collect();
    items.push(if missing.is_empty() {
        item("labels", Status::Pass, "Has the standard labels", "Registries and scanners show its source, version and license.")
    } else {
        item(
            "labels",
            Status::Warn,
            "Missing standard labels",
            "Registries, scanners and Dependabot read the OCI labels to link an image to its source, version and license.",
        )
        .fix("Add the missing labels to the final stage.")
        .snippet(format!("LABEL {}", missing.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect::<Vec<_>>().join(" \\\n      ")))
        .evidence(missing.iter().map(|(k, _)| (*k).to_string()).collect())
    });
    let untagged = f.reference.starts_with("sha256:") || f.reference == f.image_id;
    let tag = f.reference.rsplit_once(':').filter(|(name, _)| !untagged && !name.contains('@')).map(|(_, t)| t).filter(|t| !t.contains('/'));
    items.push(match tag {
        _ if untagged => item("tag", Status::Warn, "Not tagged", "An image without a name and version can't be pushed or pinned.")
            .fix("Tag it with a name and version, such as shop/api:1.4.0."),
        Some(t) if t != "latest" => item("tag", Status::Pass, format!("Tagged {t}"), "A version tag lets people pin what they pull."),
        _ => item("tag", Status::Warn, "Tagged latest", "latest moves with every push, so people can't pin a version or roll back to one.")
            .fix("Tag it with a version, such as 1.4.0, before you push. You can push latest as well."),
    });
    Group { id: "supply", title: "Supply chain", items }
}

fn platform(f: &Facts) -> Group {
    let os = text(f.inspect, "/Os").unwrap_or("linux");
    let arch = text(f.inspect, "/Architecture").unwrap_or("");
    let size = f.inspect.get("Size").and_then(Value::as_u64).unwrap_or(0);
    let mut items = vec![
        item(
            "platform",
            Status::Info,
            format!("Built for {os}/{arch}"),
            "To publish for Arm machines (Apple silicon, Graviton, Raspberry Pi) as well, build for both platforms with buildx.",
        )
        .snippet("docker buildx build --platform linux/amd64,linux/arm64 -t <name>:<version> --push ."),
    ];
    if size > GB {
        items.push(
            item(
                "size",
                Status::Warn,
                format!("{:.1} GB", size as f64 / GB as f64),
                "Every pull downloads this much, and large images start slower on new machines.",
            )
            .fix("See Base image advice and the Efficiency tab for where the size comes from.")
            .action(Action::OpenTab { tab: "efficiency" }),
        );
    }
    Group { id: "platform", title: "Platform", items }
}

pub fn assess(f: &Facts) -> Readiness {
    let groups = vec![runtime(f), secrets(f), contents(f), supply(f), platform(f)];
    let count = |s: Status| groups.iter().flat_map(|g| &g.items).filter(|i| i.status == s).count();
    let failures = count(Status::Fail);
    let base = text(f.inspect, "/Config/Labels/org.opencontainers.image.base.name").map(str::to_string).or_else(|| f.built_from.clone());
    Readiness {
        image: f.reference.to_string(),
        image_id: f.image_id.to_string(),
        ready: failures == 0,
        failures,
        warnings: count(Status::Warn),
        unknown: count(Status::Unknown),
        layers_read: f.contents.is_some(),
        base,
        groups,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts<'a>(inspect: &'a Value, history: Option<Vec<String>>, scan: Option<&'a Summary>) -> Facts<'a> {
        Facts {
            reference: "shop/api:1.2.0",
            image_id: "sha256:abc",
            inspect,
            history,
            contents: None,
            scan,
            sbom: false,
            built_from: Some("node:22-slim".into()),
        }
    }

    fn status(r: &Readiness, id: &str) -> Status {
        r.groups.iter().flat_map(|g| &g.items).find(|i| i.id == id).map(|i| i.status).unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn a_root_image_with_a_leaked_token_isnt_ready() {
        let inspect = json!({ "Os": "linux", "Architecture": "amd64", "Config": { "User": "", "Env": ["PATH=/usr/bin", "NPM_TOKEN=npm_abc", "GPG_KEY=ABC"], "Cmd": ["/bin/sh", "-c", "node app.js"] } });
        let r = assess(&facts(&inspect, Some(vec!["RUN |1 NPM_TOKEN=npm_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa /bin/sh -c npm ci".into()]), None));
        assert!(!r.ready);
        assert_eq!(status(&r, "user"), Status::Fail);
        assert_eq!(status(&r, "env"), Status::Fail);
        let env = r.groups[1].items.iter().find(|i| i.id == "env").unwrap();
        assert_eq!(env.evidence, vec!["NPM_TOKEN"], "names only, never values, and a GPG key isn't a secret");
        assert_eq!(status(&r, "history"), Status::Fail);
        assert_eq!(status(&r, "signals"), Status::Warn);
        assert_eq!(status(&r, "vulnerabilities"), Status::Unknown);
        assert_eq!(status(&r, "contents"), Status::Unknown);
        assert_eq!(r.base.as_deref(), Some("node:22-slim"));
    }

    #[test]
    fn a_careful_image_is_ready() {
        let labels: serde_json::Map<String, Value> = OCI_LABELS.iter().map(|(k, _)| ((*k).to_string(), json!("x"))).collect();
        let inspect = json!({ "Os": "linux", "Architecture": "arm64", "Config": { "User": "10001", "Env": [], "Entrypoint": ["/sbin/tini", "--"], "Cmd": ["node", "app.js"], "Healthcheck": { "Test": ["CMD", "node", "health.js"] }, "Labels": labels } });
        let scan = Summary { medium: 2, ..Summary::default() };
        let r = assess(&facts(&inspect, Some(vec!["COPY . . # buildkit".into()]), Some(&scan)));
        assert!(r.ready, "{r:#?}");
        assert_eq!(status(&r, "signals"), Status::Pass);
        assert_eq!(status(&r, "labels"), Status::Pass);
        assert_eq!(status(&r, "tag"), Status::Pass);
    }

    #[test]
    fn latest_and_critical_findings() {
        let inspect = json!({ "Config": { "User": "app" } });
        let scan = Summary { critical: 1, high: 3, ..Summary::default() };
        let mut f = facts(&inspect, None, Some(&scan));
        f.reference = "shop/api:latest";
        let r = assess(&f);
        assert_eq!(status(&r, "vulnerabilities"), Status::Fail);
        assert_eq!(status(&r, "tag"), Status::Warn);
        assert_eq!(status(&r, "history"), Status::Info);
        f.reference = "localhost:5000/shop";
        assert_eq!(status(&assess(&f), "tag"), Status::Warn, "a registry port isn't a tag");
        f.reference = "sha256:abc";
        assert_eq!(assess(&f).groups[3].items.iter().find(|i| i.id == "tag").unwrap().title, "Not tagged");
    }

    #[test]
    fn published_signing_keys_in_history_arent_secrets() {
        let inspect = json!({ "Config": { "User": "app" } });
        let f = facts(&inspect, Some(vec!["ENV GPG_KEY=A035C8C19219BA821ECEA86B64E628F8D684696D".into()]), None);
        assert_eq!(status(&assess(&f), "history"), Status::Pass);
    }
}
