//! `tools.mirror`: an organization's own copy of the tools Quayside downloads (the docker CLI,
//! Compose and Buildx, k3d, Helm, cosign, kubectl, k3s, Trivy and Grype). Every download keeps its
//! path under the mirror, behind the host it came from, so `wget --force-directories` of the
//! usual addresses fills one:
//!
//! `https://github.com/sigstore/cosign/releases/download/v3.1.7/cosign-linux-amd64` comes from
//! `https://tools.contoso.com/quayside/github.com/sigstore/cosign/releases/download/v3.1.7/cosign-linux-amd64`.
//!
//! A mirror can't change what's installed: each download is still checked against the SHA-256
//! Quayside pins (or the release's checksum file, which comes through the mirror too).

pub const KEY: &str = "tools.mirror";

/// `url` under `mirror`, or `url` itself without one.
pub fn rewrite_with(mirror: Option<&str>, url: &str) -> String {
    let Some(mirror) = mirror.map(|m| m.trim().trim_end_matches('/')).filter(|m| !m.is_empty()) else { return url.to_string() };
    match url.split_once("://") {
        Some((_, rest)) if !rest.is_empty() => format!("{mirror}/{rest}"),
        _ => url.to_string(),
    }
}

/// The mirror the policy names, if any.
pub fn mirror() -> Option<String> {
    crate::policy::current().text(KEY).map(|(m, _)| m.to_string())
}

/// Where to download `url` from now: the policy's mirror when it names one.
pub fn url(url: &str) -> String {
    rewrite_with(mirror().as_deref(), url)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_download_keeps_its_host_and_path_under_the_mirror() {
        let cosign = "https://github.com/sigstore/cosign/releases/download/v3.1.7/cosign-linux-amd64";
        assert_eq!(rewrite_with(None, cosign), cosign);
        assert_eq!(
            rewrite_with(Some("https://tools.contoso.com/quayside/"), cosign),
            "https://tools.contoso.com/quayside/github.com/sigstore/cosign/releases/download/v3.1.7/cosign-linux-amd64"
        );
        assert_eq!(
            rewrite_with(Some("https://tools.contoso.com"), "https://github.com/k3s-io/k3s/releases/download/v1.36.8%2Bk3s1/k3s"),
            "https://tools.contoso.com/github.com/k3s-io/k3s/releases/download/v1.36.8%2Bk3s1/k3s",
            "an escaped path stays escaped"
        );
        assert_eq!(rewrite_with(Some("  "), cosign), cosign);
    }

    #[test]
    fn the_policy_points_every_tool_download_at_the_mirror() {
        let _policy = crate::policy::testing::value(json!({ "tools": { "mirror": "https://tools.contoso.com/quayside" } }));
        let pin = crate::dockertools::pinned(crate::dockertools::Tool::Cosign, "linux", "x86_64").unwrap();
        assert!(url(&pin.url).starts_with("https://tools.contoso.com/quayside/github.com/sigstore/cosign/"), "{}", url(&pin.url));
    }
}
