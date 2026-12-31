//! Base image advice: smaller variants of the image a Dockerfile starts from, at the same version.
//! A table of well-known families proposes candidates (`-slim`, `-alpine`, distroless, chiseled,
//! a JRE instead of a JDK, `scratch` for static binaries); each is then confirmed and sized from
//! its registry for this computer's platform, and candidates that don't exist are dropped. It
//! never proposes another major version.

use std::time::Duration;

use serde::Serialize;

use crate::engine::error::{EngineError, EngineResult};

/// How long one registry lookup may take before its candidate is left out.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub reference: String,
    /// Short name of the variant: "slim", "alpine", "distroless".
    pub variant: &'static str,
    pub tradeoffs: Vec<&'static str>,
    /// Whether changing the FROM line is enough, or the Dockerfile needs a build stage first.
    pub swap: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    #[serde(flatten)]
    pub proposal: Proposal,
    /// Compressed download size for this computer's platform.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseAdvice {
    pub image: String,
    pub size: Option<u64>,
    pub platform: Option<String>,
    pub candidates: Vec<Candidate>,
    /// Set when the image's registry couldn't be reached.
    pub note: Option<String>,
}

/// `docker.io/library/node:22-alpine@sha256:…` -> (`node`, registry and namespace prefix, tag).
fn split(image: &str) -> (String, String, String) {
    let no_digest = image.split('@').next().unwrap_or(image);
    let slash = no_digest.rfind('/').map_or(0, |i| i + 1);
    let (path, tag) = match no_digest[slash..].rfind(':') {
        Some(c) => (&no_digest[..slash + c], &no_digest[slash + c + 1..]),
        None => (no_digest, "latest"),
    };
    let short = path.rsplit('/').next().unwrap_or(path).to_string();
    let prefix = path[..path.len() - short.len()].to_string();
    (short, prefix, tag.to_string())
}

/// The leading version of a tag: `22.11-bookworm-slim` -> `22.11`; none for `latest` or `lts`.
fn version(tag: &str) -> Option<&str> {
    let v = tag.split('-').next().unwrap_or("");
    (!v.is_empty() && v.chars().next().is_some_and(|c| c.is_ascii_digit())).then_some(v)
}

fn major(v: &str) -> &str {
    v.split('.').next().unwrap_or(v)
}

const MUSL: &str = "Alpine uses musl libc, so native modules and some binaries built for glibc need rebuilding or behave differently.";
const NO_SHELL: &str = "No shell or package manager, so you can't docker exec into it or install anything at build time in that stage.";
const NEEDS_STAGE: &str = "Needs a multi-stage build: build in the current image, then copy the output into this one.";
const FEWER_PACKAGES: &str = "Leaves out many system packages; install any your app needs with the package manager.";

fn p(reference: String, variant: &'static str, tradeoffs: Vec<&'static str>, swap: bool) -> Proposal {
    Proposal { reference, variant, tradeoffs, swap }
}

/// Smaller images of the same version as `image`, before checking that they exist.
pub fn proposals(image: &str) -> Vec<Proposal> {
    let (short, prefix, tag) = split(image);
    let official = prefix.is_empty() || prefix == "docker.io/library/" || prefix == "library/" || prefix == "docker.io/";
    let named = |t: &str| format!("{prefix}{short}:{t}");
    let Some(v) = version(&tag) else { return Vec::new() };
    let slim_or_alpine = tag.contains("slim") || tag.contains("alpine");
    let mut out = Vec::new();
    match (official, short.as_str()) {
        (true, "node") => {
            if !slim_or_alpine {
                out.push(p(named(&format!("{v}-slim")), "slim", vec![FEWER_PACKAGES], true));
                out.push(p(named(&format!("{v}-alpine")), "alpine", vec![MUSL], true));
            } else if tag.contains("slim") {
                out.push(p(named(&format!("{v}-alpine")), "alpine", vec![MUSL], true));
            }
            out.push(p(
                format!("gcr.io/distroless/nodejs{}-debian13", major(v)),
                "distroless",
                vec![NO_SHELL, NEEDS_STAGE, "Its entrypoint is node, so CMD names only your script: CMD [\"server.js\"]."],
                false,
            ));
        }
        (true, "python") => {
            if !slim_or_alpine {
                out.push(p(named(&format!("{v}-slim")), "slim", vec![FEWER_PACKAGES], true));
            }
            if !tag.contains("alpine") {
                out.push(p(
                    named(&format!("{v}-alpine")),
                    "alpine",
                    vec![MUSL, "Packages without musl wheels compile from source, which makes builds slower and needs build tools."],
                    true,
                ));
            }
        }
        (true, "ruby" | "php" | "perl") => {
            if !slim_or_alpine && short != "php" {
                out.push(p(named(&format!("{v}-slim")), "slim", vec![FEWER_PACKAGES], true));
            }
            if !tag.contains("alpine") {
                out.push(p(named(&format!("{v}-alpine")), "alpine", vec![MUSL], true));
            }
        }
        (true, "nginx" | "httpd" | "redis" | "postgres" | "memcached" | "haproxy" | "traefik") => {
            if !tag.contains("alpine") {
                out.push(p(named(&format!("{v}-alpine")), "alpine", vec![MUSL], true));
            }
        }
        (true, "debian") => {
            if !tag.contains("slim") {
                out.push(p(named(&format!("{tag}-slim")), "slim", vec![FEWER_PACKAGES], true));
            }
        }
        (true, "golang") => {
            out.push(p(
                "scratch".into(),
                "scratch",
                vec![
                    NO_SHELL,
                    NEEDS_STAGE,
                    "Only works for a static binary (CGO_ENABLED=0), and has no CA certificates or time zone data unless you copy them in.",
                ],
                false,
            ));
            out.push(p(
                "gcr.io/distroless/static-debian13:nonroot".into(),
                "distroless",
                vec![NO_SHELL, NEEDS_STAGE, "Needs a static binary (CGO_ENABLED=0). Includes CA certificates and time zone data, and runs as a non-root user."],
                false,
            ));
        }
        (true, "rust") => {
            // A binary runs on the Debian release it was built on or a newer one; distroless is the newest.
            let release = if tag.contains("bullseye") {
                "11"
            } else if tag.contains("bookworm") {
                "12"
            } else {
                "13"
            };
            out.push(p("gcr.io/distroless/cc-debian13:nonroot".into(), "distroless", vec![NO_SHELL, NEEDS_STAGE], false));
            out.push(p(
                format!("debian:{release}-slim"),
                "slim",
                vec![NEEDS_STAGE, "Build on the same Debian release so the binary finds the libraries it was linked against."],
                false,
            ));
        }
        (true, "eclipse-temurin") if tag.contains("jdk") || !tag.contains("jre") => {
            out.push(p(
                named(&format!("{}-jre", major(v))),
                "jre",
                vec!["A JRE runs Java but can't compile it; build in the JDK image first if you compile in this stage."],
                true,
            ));
            out.push(p(named(&format!("{}-jre-alpine", major(v))), "jre-alpine", vec![MUSL], true));
        }
        (true, "openjdk") => {
            out.push(p(
                format!("eclipse-temurin:{}-jre", major(v)),
                "jre",
                vec!["openjdk images are deprecated; Eclipse Temurin is the maintained build of the same JDK.", "A JRE runs Java but can't compile it."],
                true,
            ));
        }
        _ => {}
    }
    // .NET from mcr.microsoft.com/dotnet/<repo>:<tag>.
    if prefix.ends_with("dotnet/") && !tag.contains("chiseled") {
        let base = prefix.trim_end_matches('/').to_string();
        match short.as_str() {
            "sdk" => {
                out.push(p(
                    format!("{base}/aspnet:{v}"),
                    "aspnet",
                    vec![NEEDS_STAGE, "Holds the ASP.NET Core runtime only; publish in the SDK image and copy the output."],
                    false,
                ));
                out.push(p(format!("{base}/aspnet:{v}-noble-chiseled"), "chiseled", vec![NO_SHELL, NEEDS_STAGE, "Runs as a non-root user by default."], false));
            }
            "aspnet" | "runtime" => {
                out.push(p(format!("{base}/{short}:{v}-noble-chiseled"), "chiseled", vec![NO_SHELL, "Runs as a non-root user by default."], true));
                if !tag.contains("alpine") {
                    out.push(p(format!("{base}/{short}:{v}-alpine"), "alpine", vec![MUSL], true));
                }
            }
            _ => {}
        }
    }
    let jdk = tag
        .split('-')
        .collect::<Vec<_>>()
        .windows(2)
        .find(|w| w[0] == "temurin" || w[0] == "jdk")
        .map(|w| w[1].to_string())
        .filter(|v| v.chars().all(|c| c.is_ascii_digit()));
    if official
        && matches!(short.as_str(), "maven" | "gradle")
        && let Some(jdk) = jdk
    {
        out.push(p(
            format!("eclipse-temurin:{jdk}-jre"),
            "jre",
            vec![NEEDS_STAGE, "Run the built jar on a JRE; Maven and Gradle are only needed to build."],
            false,
        ));
    }
    out
}

async fn size_of(reference: &str) -> Option<(Option<u64>, Option<String>)> {
    if reference == "scratch" {
        return Some((Some(0), None));
    }
    match tokio::time::timeout(LOOKUP_TIMEOUT, crate::layers::oci::tag_details(reference)).await {
        Ok(Ok(d)) => Some((d.size, d.platform)),
        _ => None,
    }
}

/// Smaller images for `image` that exist, with their sizes.
pub async fn advise(image: &str) -> EngineResult<BaseAdvice> {
    let image = image.trim();
    if image.is_empty() || image.len() > 300 || image.chars().any(char::is_whitespace) || image.contains('$') {
        return Err(EngineError::InvalidInput("Base image advice needs an image reference, such as node:22.".into()));
    }
    let proposals = proposals(image);
    let mut lookups = tokio::task::JoinSet::new();
    for (i, reference) in std::iter::once(image.to_string()).chain(proposals.iter().map(|p| p.reference.clone())).enumerate() {
        lookups.spawn(async move { (i, size_of(&reference).await) });
    }
    let mut found = lookups.join_all().await;
    found.sort_by_key(|(i, _)| *i);
    let mut found = found.into_iter().map(|(_, size)| size);
    let current = found.next().flatten();
    let candidates = proposals.into_iter().zip(found).filter_map(|(proposal, size)| size.map(|(size, _)| Candidate { proposal, size })).collect();
    let note = current.is_none().then(|| "Quayside couldn't reach this image's registry, so sizes aren't known.".to_string());
    let (size, platform) = current.unwrap_or((None, None));
    Ok(BaseAdvice { image: image.to_string(), size, platform, candidates, note })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(image: &str) -> Vec<String> {
        proposals(image).into_iter().map(|p| p.reference).collect()
    }

    #[test]
    fn keeps_the_version() {
        assert_eq!(refs("node:22.11"), vec!["node:22.11-slim", "node:22.11-alpine", "gcr.io/distroless/nodejs22-debian13"]);
        assert_eq!(refs("python:3.12-slim"), vec!["python:3.12-alpine"]);
        assert_eq!(refs("docker.io/library/nginx:1.27"), vec!["docker.io/library/nginx:1.27-alpine"]);
        assert_eq!(refs("debian:12"), vec!["debian:12-slim"]);
        assert_eq!(refs("eclipse-temurin:21-jdk"), vec!["eclipse-temurin:21-jre", "eclipse-temurin:21-jre-alpine"]);
        assert_eq!(refs("maven:3-eclipse-temurin-21"), vec!["eclipse-temurin:21-jre"]);
    }

    #[test]
    fn dotnet_images() {
        assert_eq!(refs("mcr.microsoft.com/dotnet/sdk:9.0"), vec!["mcr.microsoft.com/dotnet/aspnet:9.0", "mcr.microsoft.com/dotnet/aspnet:9.0-noble-chiseled"]);
        assert_eq!(
            refs("mcr.microsoft.com/dotnet/aspnet:8.0"),
            vec!["mcr.microsoft.com/dotnet/aspnet:8.0-noble-chiseled", "mcr.microsoft.com/dotnet/aspnet:8.0-alpine"]
        );
        assert!(refs("mcr.microsoft.com/dotnet/aspnet:8.0-noble-chiseled").is_empty());
    }

    #[test]
    fn build_images_point_at_runtime_images() {
        let go = proposals("golang:1.23");
        assert!(go.iter().all(|p| !p.swap), "a Go image needs a build stage before it can be replaced");
        assert_eq!(go[0].reference, "scratch");
        assert_eq!(go[1].reference, "gcr.io/distroless/static-debian13:nonroot");
    }

    #[test]
    fn rust_runs_on_the_debian_it_was_built_on_or_newer() {
        assert_eq!(refs("rust:1.92"), vec!["gcr.io/distroless/cc-debian13:nonroot", "debian:13-slim"]);
        assert_eq!(refs("rust:1.92-trixie"), vec!["gcr.io/distroless/cc-debian13:nonroot", "debian:13-slim"]);
        assert_eq!(refs("rust:1.85-bookworm"), vec!["gcr.io/distroless/cc-debian13:nonroot", "debian:12-slim"]);
        assert_eq!(refs("rust:1.70-bullseye"), vec!["gcr.io/distroless/cc-debian13:nonroot", "debian:11-slim"]);
    }

    #[test]
    fn nothing_without_a_version_or_for_unknown_images() {
        assert!(refs("node").is_empty());
        assert!(refs("node:lts").is_empty());
        assert!(refs("ghcr.io/acme/app:1.0").is_empty());
        assert!(refs("alpine:3.20").is_empty());
    }

    /// Asks the real registries: `cargo test --lib -- --ignored craft::bases --nocapture`.
    #[tokio::test]
    #[ignore = "needs the network"]
    async fn finds_smaller_images_on_the_registry() {
        let a = advise("node:22").await.unwrap();
        println!("{a:#?}");
        let current = a.size.expect("node:22 has a size");
        let slim = a.candidates.iter().find(|c| c.proposal.variant == "slim").expect("node:22-slim exists");
        assert!(slim.size.unwrap() < current);
        let none = advise("mcr.microsoft.com/dotnet/aspnet:8.0").await.unwrap();
        assert!(none.candidates.iter().any(|c| c.proposal.variant == "chiseled"), "{none:#?}");
    }

    #[tokio::test]
    async fn rejects_variables_and_blank_references() {
        assert!(advise("${BASE}").await.is_err());
        assert!(advise(" ").await.is_err());
    }
}
