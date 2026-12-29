//! Whether a Windows image runs on this PC, and how. Process isolation shares this PC's kernel, so
//! the image's Windows build has to match it, with the exceptions Microsoft's compatibility tables
//! list (Windows Server 2022 images on Windows 11 and Windows Server 2025, and Windows Server 2025
//! images on Windows 11 24H2 and later). Hyper-V isolation boots a small VM with the image's own
//! kernel, so any build up to this PC's runs that way, once Hyper-V is on.
//! <https://learn.microsoft.com/virtualization/windowscontainers/deploy-containers/version-compatibility>

use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
};

use serde::Serialize;

use super::host::HostFacts;
use crate::{
    engine::{
        Backend, QUERY_TIMEOUT,
        error::{EngineError, EngineResult},
    },
    locks::LockExt,
};

/// How an image can run here.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    /// With process isolation, and with Hyper-V isolation too.
    Process,
    /// With Hyper-V isolation only.
    Hyperv,
    /// Not on this PC: built for a newer Windows, another architecture, or Linux.
    No,
}

/// An image's OS as Windows containers read it, and how it fits this PC.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImageOs {
    pub os: String,
    /// `10.0.20348.2655`, as the image's config gives it.
    pub os_version: Option<String>,
    pub arch: Option<String>,
    pub build: Option<u32>,
    /// The Windows release that build belongs to, such as Windows Server 2022.
    pub release: Option<&'static str>,
    pub fit: Fit,
    /// What the fit means, in a sentence.
    pub reason: String,
}

/// The build in a Windows version: 20348 in `10.0.20348.2655`.
pub fn build_of(version: &str) -> Option<u32> {
    let mut parts = version.trim().split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("10"), Some("0"), Some(build)) => build.parse().ok().filter(|b| *b > 0),
        _ => None,
    }
}

/// The release Windows base images of this build come from.
pub fn release_name(build: u32) -> Option<&'static str> {
    Some(match build {
        14393 => "Windows Server 2016",
        16299 => "Windows Server, version 1709",
        17134 => "Windows Server, version 1803",
        17763 => "Windows Server 2019",
        18362 => "Windows Server, version 1903",
        18363 => "Windows Server, version 1909",
        19041 => "Windows Server, version 2004",
        19042 => "Windows Server, version 20H2",
        20348 => "Windows Server 2022",
        26100 => "Windows Server 2025",
        _ => return None,
    })
}

/// The build a tag names, for registries that list tags without platforms (Microsoft Artifact
/// Registry): `ltsc2022`, `4.8.1-windowsservercore-ltsc2022`, `1809`, `10.0.17763.1817`.
pub fn build_from_tag(tag: &str) -> Option<u32> {
    let lower = tag.to_ascii_lowercase();
    for word in lower.split(['-', '_']) {
        let build = match word {
            "ltsc2016" | "sac2016" => 14393,
            "1709" => 16299,
            "1803" => 17134,
            "1809" | "ltsc2019" => 17763,
            "1903" => 18362,
            "1909" => 18363,
            "2004" => 19041,
            "20h2" => 19042,
            "ltsc2022" => 20348,
            "ltsc2025" => 26100,
            other => match build_of(other) {
                Some(build) => build,
                None => continue,
            },
        };
        return Some(build);
    }
    None
}

/// `amd64` or `arm64`, as image platforms name this PC's architecture.
fn platform_arch(host: &HostFacts) -> &'static str {
    if host.arch == "arm64" { "arm64" } else { "amd64" }
}

/// How an image built for `os` on `arch` with Windows `version` runs here.
pub fn fit(host: &HostFacts, os: &str, arch: Option<&str>, build: Option<u32>) -> (Fit, String) {
    if !os.eq_ignore_ascii_case("windows") {
        let shown = if os.is_empty() { "another OS" } else { os };
        return (Fit::No, format!("It's a {shown} image. Run it on one of the Linux engines."));
    }
    let here = platform_arch(host);
    if let Some(arch) = arch.filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(here)) {
        let name = |a: &str| {
            if a.eq_ignore_ascii_case("arm64") {
                "Arm64"
            } else if a.eq_ignore_ascii_case("amd64") {
                "x64"
            } else {
                "another architecture"
            }
        };
        return (Fit::No, format!("It's built for {} PCs, and this PC is {}.", name(arch), name(here)));
    }
    let Some(build) = build else {
        return (Fit::Hyperv, "It doesn't say which Windows build it's for, so Hyper-V isolation is the safe choice.".into());
    };
    let named = |b: u32| release_name(b).map_or_else(|| format!("build {b}"), |r| format!("{r} (build {b})"));
    if build > host.build {
        return (Fit::No, format!("It's built for {}, newer than this PC's build {}. Windows can't run newer images.", named(build), host.build));
    }
    if build == host.build {
        return (Fit::Process, format!("It's built for this PC's build, {build}, so it runs with process isolation."));
    }
    // Microsoft's exceptions to the matching build: 20348 images on Windows 11 and Windows Server
    // 2025, and 26100 images on Windows 11 24H2 and later.
    let process = match build {
        20348 => host.build >= 22000,
        26100 => !host.server && host.build >= 26100,
        _ => false,
    };
    if process {
        return (Fit::Process, format!("It's built for {}, which Windows runs with process isolation on this PC's build {}.", named(build), host.build));
    }
    (Fit::Hyperv, format!("It's built for {}. This PC's build is {}, so it runs only with Hyper-V isolation.", named(build), host.build))
}

/// An image's OS, read for this PC.
pub fn image_os(host: &HostFacts, os: &str, os_version: Option<&str>, arch: Option<&str>) -> ImageOs {
    let build = os_version.and_then(build_of);
    let (fit, reason) = fit(host, os, arch, build);
    ImageOs {
        os: os.to_string(),
        os_version: os_version.map(str::to_string).filter(|v| !v.is_empty()),
        arch: arch.map(str::to_string).filter(|a| !a.is_empty()),
        build,
        release: build.and_then(release_name),
        fit,
        reason,
    }
}

/// What `docker image inspect` printed for each image with `INSPECT_FORMAT`: its ID, OS, OS
/// version and architecture.
pub const INSPECT_FORMAT: &str = "{{.Id}}|{{.Os}}|{{.OsVersion}}|{{.Architecture}}";

pub fn read_inspect(out: &str) -> Vec<(String, String, String, String)> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.trim().splitn(4, '|');
            let id = parts.next()?.trim();
            (!id.is_empty()).then(|| {
                (
                    id.to_string(),
                    parts.next().unwrap_or_default().trim().to_string(),
                    parts.next().unwrap_or_default().trim().to_string(),
                    parts.next().unwrap_or_default().trim().to_string(),
                )
            })
        })
        .collect()
}

/// An image ID, with or without `sha256:`.
fn valid_id(id: &str) -> bool {
    let hex = id.strip_prefix("sha256:").unwrap_or(id);
    (12..=64).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// An image's OS, OS version and architecture, by ID.
type Seen = HashMap<String, (String, String, String)>;

/// An image's OS never changes, so what inspect said is kept by ID.
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
/// At most this many IDs on one command line, well under Windows' 32,767 characters.
const BATCH: usize = 150;
/// The Images page asks for at most this many at once.
pub const MAX_IDS: usize = 2_000;

/// The OS of each image, by the ID asked with. Images inspect couldn't read are left out.
pub async fn images_os(backend: &Backend, host: &HostFacts, ids: &[String]) -> EngineResult<BTreeMap<String, ImageOs>> {
    if ids.len() > MAX_IDS {
        return Err(EngineError::InvalidInput(format!("Quayside reads the OS of up to {MAX_IDS} images at once.")));
    }
    if let Some(bad) = ids.iter().find(|id| !valid_id(id)) {
        let shown: String = bad.chars().filter(|c| !c.is_control()).take(80).collect();
        return Err(EngineError::InvalidInput(format!("“{shown}” isn't an image ID.")));
    }
    let missing: Vec<String> = {
        let seen = SEEN.lock_safe();
        ids.iter().filter(|id| seen.as_ref().is_none_or(|s| !s.contains_key(*id))).cloned().collect()
    };
    for batch in missing.chunks(BATCH) {
        let mut args = crate::engine::strings(&["image", "inspect", "--format", INSPECT_FORMAT]);
        args.extend(batch.iter().cloned());
        // An image removed in the meantime fails the whole call; what it printed for the rest still counts.
        let out = crate::engine::cli::capture(&backend.exe, &backend.argv(args), QUERY_TIMEOUT).await?;
        if !out.success && out.stdout.trim().is_empty() {
            return Err(crate::engine::cli::command_error(&out.stderr, &out.stdout));
        }
        let mut seen = SEEN.lock_safe();
        let seen = seen.get_or_insert_with(HashMap::new);
        for (full, os, version, arch) in read_inspect(&out.stdout) {
            for id in batch.iter().filter(|id| full.trim_start_matches("sha256:").starts_with(id.trim_start_matches("sha256:"))) {
                seen.insert(id.clone(), (os.clone(), version.clone(), arch.clone()));
            }
        }
    }
    let seen = SEEN.lock_safe();
    Ok(ids
        .iter()
        .filter_map(|id| {
            let (os, version, arch) = seen.as_ref()?.get(id)?;
            Some((id.clone(), image_os(host, os, Some(version.as_str()), Some(arch.as_str()))))
        })
        .collect())
}
