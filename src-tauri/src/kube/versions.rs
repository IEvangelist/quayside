//! The k3s releases Quayside's cluster can run, bundled so setting one up never asks the network
//! which versions exist. Each release is pinned twice: the SHA-256 of its `k3s` binary for each
//! processor (the WSL distro cluster downloads it), and the digest of its `rancher/k3s` image (k3d
//! runs it). Support status comes from Kubernetes' own release dates, so it ages as the calendar
//! does without a check. Only the version picker reaches out, to say when k3s has newer releases
//! than this table (`newer_releases`).

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::Value;
use time::{Date, macros::date};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

#[derive(Debug, PartialEq)]
pub struct Release {
    pub version: &'static str,
    /// SHA-256 of `k3s` (x86_64) and `k3s-arm64`, from the release's `sha256sum-*.txt`.
    pub amd64: &'static str,
    pub arm64: &'static str,
    /// The `rancher/k3s` image index for every platform, from Docker Hub.
    pub image: &'static str,
}

/// Newest first. The first is what a new cluster runs unless you pick another.
pub const RELEASES: &[Release] = &[
    Release {
        version: "v1.37.4+k3s1",
        amd64: "ad6b0a993104a25431e33689048daa021c446e0dbe084da22ab3efe4cea65107",
        arm64: "01b36617b995c4f796072a711c52eb82631cb7340e0de07884b80ff6125118f0",
        image: "sha256:df13d70f3ae9f8b4fc60516ef6c78d6f7da7367e41016611ed9a7f2e9b804f9a",
    },
    Release {
        version: "v1.36.8+k3s1",
        amd64: "6f549a6b19f92a3626de9490ac63ae5286504e42de05aca58de85a7d95ac0ae8",
        arm64: "dff6dde891bb7f08b23b78380e000514688c02253843a3790e3ea917ddb1c233",
        image: "sha256:be6b5f16c4979560eb7a6450470bff646e84e7c1f00d6cfc473c6c0894b2a834",
    },
    Release {
        version: "v1.35.12+k3s1",
        amd64: "441bc6a6df0a6a6dae20a7519ac574b4c460676c5e910bdfe4e4218c74e33d24",
        arm64: "9897d9a2f17870384a4360368b9b73d1ab15b719d870c2c6d750ccba6267e333",
        image: "sha256:e3b28e9af06f7e25ca4a056d340ef52ca43d47f85b68455b723d72ef4e96a49a",
    },
    Release {
        version: "v1.34.13+k3s1",
        amd64: "b9a7c47aab81db66d0253378ddea0d06f8a6dca4dace7a26db3f00fa2f0e3717",
        arm64: "bad32c0c798bce0e883216ed755bbfb3c6a9fbd9b9f1dee32a6be16d256ad033",
        image: "sha256:fb940fd33b04fe6894e5c09ca1d976e25a5eb378e2ee49144401d660dd1d306f",
    },
];

/// The version a cluster runs when its saved settings predate the table: the one Quayside pinned
/// before there was a choice.
pub const SHIPPED_FIRST: &str = "v1.37.4+k3s1";

pub fn default_version() -> &'static str {
    RELEASES[0].version
}

/// When each Kubernetes minor version was released and when upstream stops patching it
/// (kubernetes.io/releases, as endoflife.date lists them).
struct Minor {
    minor: &'static str,
    released: Date,
    end_of_life: Date,
}

const MINORS: &[Minor] = &[
    Minor { minor: "1.37", released: date!(2026 - 08 - 26), end_of_life: date!(2027 - 10 - 28) },
    Minor { minor: "1.36", released: date!(2026 - 04 - 22), end_of_life: date!(2027 - 06 - 28) },
    Minor { minor: "1.35", released: date!(2025 - 12 - 17), end_of_life: date!(2027 - 02 - 28) },
    Minor { minor: "1.34", released: date!(2025 - 08 - 27), end_of_life: date!(2026 - 10 - 27) },
];

/// How close to its end of life a version reads as ending soon.
const ENDS_SOON_DAYS: i64 = 90;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SupportStatus {
    Supported,
    EndsSoon,
    EndOfLife,
}

/// `v1.37.4+k3s1` → `1.37`.
pub fn minor_of(version: &str) -> Option<String> {
    let (major, minor, _, _) = parse(version)?;
    Some(format!("{major}.{minor}"))
}

/// `v1.37.4+k3s1` → (1, 37, 4, 1). k3d's image tags write the `+` as `-`.
pub fn parse(version: &str) -> Option<(u32, u32, u32, u32)> {
    let v = version.trim().strip_prefix('v')?;
    let (kube, k3s) = v.split_once('+').or_else(|| v.split_once("-k3s"))?;
    let k3s = k3s.strip_prefix("k3s").unwrap_or(k3s).parse().ok()?;
    let mut parts = kube.split('.').map(|p| p.parse::<u32>().ok());
    let (major, minor, patch) = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some((major, minor, patch, k3s))
}

pub fn find(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|r| r.version == version)
}

/// Where upstream support for `version` stands on `today`. A minor this table doesn't date is
/// taken as supported: it's newer than any it knows.
pub fn status(version: &str, today: Date) -> SupportStatus {
    let Some(minor) = minor_of(version) else { return SupportStatus::Supported };
    let Some(m) = MINORS.iter().find(|m| m.minor == minor) else {
        let oldest = MINORS.last().and_then(|m| parse(&format!("v{}.0+k3s1", m.minor)));
        return match (parse(version), oldest) {
            (Some(v), Some(o)) if (v.0, v.1) < (o.0, o.1) => SupportStatus::EndOfLife,
            _ => SupportStatus::Supported,
        };
    };
    let left = (m.end_of_life - today).whole_days();
    if left < 0 {
        SupportStatus::EndOfLife
    } else if left <= ENDS_SOON_DAYS {
        SupportStatus::EndsSoon
    } else {
        SupportStatus::Supported
    }
}

fn end_of_life(version: &str) -> Option<Date> {
    let minor = minor_of(version)?;
    MINORS.iter().find(|m| m.minor == minor).map(|m| m.end_of_life)
}

fn released(version: &str) -> Option<Date> {
    let minor = minor_of(version)?;
    MINORS.iter().find(|m| m.minor == minor).map(|m| m.released)
}

/// The `rancher/k3s` image k3d runs for `version`, pinned by digest.
pub fn image(release: &Release) -> String {
    format!("docker.io/rancher/k3s:{}@{}", release.version.replace('+', "-"), release.image)
}

/// The k3s binary for `arch` (`x86_64` or `aarch64`) and its SHA-256.
pub fn binary(release: &Release, arch: &str) -> Option<(String, &'static str)> {
    let (file, sha256) = match arch {
        "x86_64" => ("k3s", release.amd64),
        "aarch64" => ("k3s-arm64", release.arm64),
        _ => return None,
    };
    Some((format!("https://github.com/k3s-io/k3s/releases/download/{}/{file}", release.version.replace('+', "%2B")), sha256))
}

/// What a cluster on `from` can upgrade to: newer releases of its own minor version or the next
/// one, since Kubernetes upgrades one minor version at a time and never goes back.
pub fn upgrades(from: &str) -> Vec<&'static Release> {
    let Some(now) = parse(from) else { return Vec::new() };
    RELEASES.iter().filter(|r| parse(r.version).is_some_and(|v| v > now && v.0 == now.0 && v.1 <= now.1 + 1)).collect()
}

/// Why `to` isn't an upgrade from `from`, or `None` when it is.
pub fn upgrade_problem(from: &str, to: &str) -> Option<String> {
    let (Some(a), Some(b)) = (parse(from), parse(to)) else { return Some(format!("{to} isn't a k3s version Quayside knows.")) };
    if find(to).is_none() {
        return Some(format!("{to} isn't a k3s version Quayside knows."));
    }
    if b <= a {
        return Some(format!("The cluster runs {from} already, and Kubernetes can't go back to an older version."));
    }
    if b.1 > a.1 + 1 || b.0 != a.0 {
        return Some(format!("Kubernetes upgrades one minor version at a time, so go to {}.{} first.", a.0, a.1 + 1));
    }
    None
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub version: &'static str,
    /// `1.37.4`, the Kubernetes version inside.
    pub kubernetes: String,
    pub status: SupportStatus,
    /// `2027-10-28`, when upstream stops patching its minor version.
    pub end_of_life: Option<String>,
    pub released: Option<String>,
    pub default: bool,
}

/// Every release in the table with where its support stands today.
pub fn table(today: Date) -> Vec<VersionInfo> {
    RELEASES
        .iter()
        .map(|r| VersionInfo {
            version: r.version,
            kubernetes: r.version.trim_start_matches('v').split('+').next().unwrap_or_default().to_string(),
            status: status(r.version, today),
            end_of_life: end_of_life(r.version).map(|d| d.to_string()),
            released: released(r.version).map(|d| d.to_string()),
            default: r.version == default_version(),
        })
        .collect()
}

pub fn today() -> Date {
    time::OffsetDateTime::now_utc().date()
}

// ───────────── Newer releases, on request ─────────────

/// Releases k3s has published that are newer than this table's for the same or a later minor,
/// from `update.k3s.io/v1-release/channels`. Each channel named `v1.NN` gives its latest release.
pub fn newer_in(channels: &Value) -> Vec<String> {
    let mut newer: Vec<(u32, u32, u32, u32, String)> = channels
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("id").and_then(Value::as_str).is_some_and(|id| id.starts_with("v1.") && !id.contains('-')))
        .filter_map(|c| c.get("latest").and_then(Value::as_str))
        .filter_map(|latest| {
            let v = parse(latest)?;
            let ours = RELEASES.iter().filter_map(|r| parse(r.version)).filter(|r| (r.0, r.1) == (v.0, v.1)).max();
            let newest_minor = RELEASES.iter().filter_map(|r| parse(r.version)).map(|r| (r.0, r.1)).max()?;
            let newer = match ours {
                Some(ours) => v > ours,
                None => (v.0, v.1) > newest_minor,
            };
            newer.then(|| (v.0, v.1, v.2, v.3, latest.to_string()))
        })
        .collect();
    newer.sort();
    newer.dedup();
    newer.into_iter().rev().map(|(.., s)| s).collect()
}

const CHANNELS: &str = "https://update.k3s.io/v1-release/channels";
const CHANNELS_TTL: Duration = Duration::from_secs(3600);
static CHECKED: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

/// Asks k3s's release channels which releases are newer than this table, at most once an hour.
pub async fn newer_releases() -> EngineResult<Vec<String>> {
    if let Some((at, found)) = CHECKED.lock_safe().as_ref()
        && at.elapsed() < CHANNELS_TTL
    {
        return Ok(found.clone());
    }
    let net = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't ask k3s which releases are out.".into(), detail: Some(e.to_string()) };
    let client = crate::http::client(crate::http::Purpose::Api(Duration::from_secs(10))).map_err(|e| net(&e))?;
    let response = client.get(CHANNELS).header("Accept", "application/json").send().await.and_then(reqwest::Response::error_for_status).map_err(|e| net(&e))?;
    let channels: Value = crate::http::json_capped(response, 1 << 20).await.map_err(|e| net(&e))?;
    let found = newer_in(&channels);
    *CHECKED.lock_safe() = Some((Instant::now(), found.clone()));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_release_is_pinned_for_both_processors_and_k3d() {
        let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
        for r in RELEASES {
            assert!(parse(r.version).is_some(), "{}", r.version);
            assert!(hex(r.amd64) && hex(r.arm64), "{}", r.version);
            assert!(r.image.strip_prefix("sha256:").is_some_and(hex), "{}", r.version);
            assert!(MINORS.iter().any(|m| Some(m.minor.to_string()) == minor_of(r.version)), "{} has upstream dates", r.version);
        }
        let mut sorted: Vec<_> = RELEASES.iter().map(|r| parse(r.version).unwrap()).collect();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(sorted, RELEASES.iter().map(|r| parse(r.version).unwrap()).collect::<Vec<_>>(), "newest first");
        assert_eq!(default_version(), RELEASES[0].version);
        assert!(find(SHIPPED_FIRST).is_some(), "clusters set up before the table keep a known version");
    }

    #[test]
    fn versions_read_both_ways_k3s_writes_them() {
        assert_eq!(parse("v1.37.4+k3s1"), Some((1, 37, 4, 1)));
        assert_eq!(parse("v1.37.4-k3s2"), Some((1, 37, 4, 2)), "image tags");
        assert_eq!(parse("1.37.4+k3s1"), None);
        assert_eq!(parse("v1.37+k3s1"), None);
        assert_eq!(minor_of("v1.35.12+k3s1").as_deref(), Some("1.35"));
        let r = find("v1.36.8+k3s1").unwrap();
        assert_eq!(image(r), "docker.io/rancher/k3s:v1.36.8-k3s1@sha256:be6b5f16c4979560eb7a6450470bff646e84e7c1f00d6cfc473c6c0894b2a834");
        assert_eq!(binary(r, "aarch64").unwrap().0, "https://github.com/k3s-io/k3s/releases/download/v1.36.8%2Bk3s1/k3s-arm64");
        assert!(binary(r, "x86").is_none());
    }

    #[test]
    fn support_ages_with_the_calendar() {
        let on = date!(2026 - 12 - 28);
        assert_eq!(status("v1.37.4+k3s1", on), SupportStatus::Supported);
        assert_eq!(status("v1.35.12+k3s1", on), SupportStatus::EndsSoon, "62 days to go");
        assert_eq!(status("v1.34.13+k3s1", on), SupportStatus::EndOfLife);
        assert_eq!(status("v1.35.12+k3s1", date!(2027 - 03 - 01)), SupportStatus::EndOfLife);
        assert_eq!(status("v1.40.0+k3s1", on), SupportStatus::Supported, "newer than the table knows");
        assert_eq!(status("v1.20.15+k3s1", on), SupportStatus::EndOfLife, "older than the table knows");
        let rows = table(on);
        assert_eq!(rows.len(), RELEASES.len());
        assert_eq!((rows[0].kubernetes.as_str(), rows[0].default, rows[0].end_of_life.as_deref()), ("1.37.4", true, Some("2027-10-28")));
    }

    #[test]
    fn upgrades_go_forward_one_minor_at_a_time() {
        let to = |from: &str| upgrades(from).iter().map(|r| r.version).collect::<Vec<_>>();
        assert_eq!(to("v1.35.12+k3s1"), ["v1.36.8+k3s1"]);
        assert_eq!(to("v1.36.7+k3s1"), ["v1.37.4+k3s1", "v1.36.8+k3s1"]);
        assert!(to("v1.37.4+k3s1").is_empty());
        assert_eq!(upgrade_problem("v1.34.13+k3s1", "v1.35.12+k3s1"), None);
        assert!(upgrade_problem("v1.34.13+k3s1", "v1.36.8+k3s1").unwrap().contains("go to 1.35 first"));
        assert!(upgrade_problem("v1.37.4+k3s1", "v1.36.8+k3s1").unwrap().contains("can't go back"));
        assert!(upgrade_problem("v1.37.4+k3s1", "v1.37.9+k3s1").unwrap().contains("isn't a k3s version"));
    }

    #[test]
    fn the_channel_feed_names_only_releases_newer_than_the_table() {
        let channels = json!({ "data": [
            { "id": "stable", "latest": "v1.37.9+k3s1" },
            { "id": "v1.37", "latest": "v1.37.9+k3s1" },
            { "id": "v1.37-testing", "latest": "v1.37.10-rc1+k3s1" },
            { "id": "v1.36", "latest": "v1.36.8+k3s1" },
            { "id": "v1.38", "latest": "v1.38.0+k3s1" },
            { "id": "v1.21", "latest": "v1.21.14+k3s1" },
        ] });
        assert_eq!(newer_in(&channels), ["v1.38.0+k3s1", "v1.37.9+k3s1"]);
        assert!(newer_in(&json!({})).is_empty());
    }
}
