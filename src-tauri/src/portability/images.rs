//! Which processors an image comes for, as its registry lists them, for a remote engine whose host
//! runs another processor than this computer. Quayside asks a registry only when someone chooses
//! Check Images on a Portability tab: four images at a time, each with a time limit, and what it
//! learns is kept for an hour. The check reads what's kept and never waits on a registry.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    engine::error::{EngineError, EngineResult},
    layers::oci::PlatformOs,
    locks::LockExt,
};

/// How long a lookup stands.
const KEPT_FOR: Duration = Duration::from_secs(60 * 60);
/// Lookups in flight at once.
const AT_ONCE: usize = 4;
/// How long one image's lookup may take.
const EACH: Duration = Duration::from_secs(20);
/// The most images one request looks up, and the most kept.
const MOST: usize = 64;
const KEPT: usize = 512;

/// Each image looked up, with when and the platforms its registry listed.
type Known = HashMap<String, (Instant, Vec<String>)>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// One image's platforms, or why they couldn't be read.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Looked {
    pub image: String,
    /// `linux/amd64`, `linux/arm64`; empty when they couldn't be read.
    pub platforms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Every image's platforms known now, for the check.
pub fn known() -> HashMap<String, Vec<String>> {
    let now = Instant::now();
    KNOWN
        .lock_safe()
        .as_ref()
        .map(|m| m.iter().filter(|(_, (at, _))| now.duration_since(*at) < KEPT_FOR).map(|(k, (_, p))| (k.clone(), p.clone())).collect())
        .unwrap_or_default()
}

fn remember(image: &str, platforms: &[String]) {
    let mut known = KNOWN.lock_safe();
    let map = known.get_or_insert_with(HashMap::new);
    if map.len() >= KEPT {
        let now = Instant::now();
        map.retain(|_, (at, _)| now.duration_since(*at) < KEPT_FOR);
        if map.len() >= KEPT {
            map.clear();
        }
    }
    map.insert(image.to_string(), (Instant::now(), platforms.to_vec()));
}

/// The platforms an image's index lists, as `os/architecture`, each once.
pub fn platforms_of(list: &[PlatformOs]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in list.iter().filter(|p| !p.os.is_empty() && !p.architecture.is_empty()) {
        let platform = format!("{}/{}", p.os.to_ascii_lowercase(), crate::engine::remote::info::oci_arch(&p.architecture));
        if !out.contains(&platform) {
            out.push(platform);
        }
    }
    out
}

/// A reference worth asking a registry about: printable, without spaces, and not too long.
fn usable(image: &str) -> bool {
    !image.is_empty() && image.len() <= 255 && !image.starts_with('-') && image.chars().all(|c| c.is_ascii_graphic())
}

/// Looks each image up in its registry, a few at a time, keeping what it finds.
pub async fn look_up(images: Vec<String>) -> Vec<Looked> {
    let limit = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut lookups = tokio::task::JoinSet::new();
    for (n, image) in images.into_iter().enumerate() {
        let limit = limit.clone();
        lookups.spawn(crate::telemetry::propagate(async move {
            let _turn = limit.acquire_owned().await;
            let found = tokio::time::timeout(EACH, crate::layers::oci::platforms_os(&image)).await;
            let looked = match found {
                Ok(Ok(list)) => {
                    let platforms = platforms_of(&list);
                    remember(&image, &platforms);
                    Looked { image, platforms, error: None }
                }
                Ok(Err(e)) => Looked { image, platforms: Vec::new(), error: Some(e.to_string()) },
                Err(_) => Looked { image, platforms: Vec::new(), error: Some(format!("Its registry didn't answer within {} seconds.", EACH.as_secs())) },
            };
            (n, looked)
        }));
    }
    let mut out: Vec<(usize, Looked)> = lookups.join_all().await;
    out.sort_by_key(|(n, _)| *n);
    out.into_iter().map(|(_, l)| l).collect()
}

/// Check Images: asks each image's registry which platforms it comes for. The images come from
/// the window, so each is checked before anything is asked.
#[crate::telemetry::command]
pub async fn portability_image_platforms(images: Vec<String>) -> EngineResult<Vec<Looked>> {
    let wanted = wanted(&images)?;
    Ok(look_up(wanted).await)
}

/// The images to look up, each once, after checking each one the window sent.
fn wanted(images: &[String]) -> EngineResult<Vec<String>> {
    let mut wanted: Vec<String> = Vec::new();
    for image in images.iter().map(|i| i.trim()) {
        if !usable(image) {
            return Err(EngineError::InvalidInput(format!(
                "{} isn't an image reference.",
                image.chars().filter(|c| !c.is_control()).take(80).collect::<String>()
            )));
        }
        if !wanted.iter().any(|w| w == image) {
            wanted.push(image.to_string());
        }
    }
    if wanted.len() > MOST {
        return Err(EngineError::InvalidInput(format!("Quayside looks up at most {MOST} images at once.")));
    }
    Ok(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn platform(os: &str, architecture: &str) -> PlatformOs {
        PlatformOs { platform: format!("{os}/{architecture}"), os: os.into(), architecture: architecture.into(), os_version: None }
    }

    #[test]
    fn an_index_reads_as_its_platforms_once_each() {
        let list = [platform("linux", "amd64"), platform("linux", "arm64"), platform("linux", "arm64"), platform("windows", "amd64"), platform("", "amd64")];
        assert_eq!(platforms_of(&list), ["linux/amd64", "linux/arm64", "windows/amd64"]);
    }

    #[test]
    fn what_was_looked_up_is_kept_for_the_check() {
        remember("quayside-test/only-amd64:1", &["linux/amd64".to_string()]);
        assert_eq!(known().get("quayside-test/only-amd64:1").map(Vec::as_slice), Some(&["linux/amd64".to_string()][..]));
    }

    #[test]
    fn references_from_the_window_are_checked_first() {
        for bad in ["", "--help", "nginx latest", &"a".repeat(300)] {
            assert!(wanted(&[bad.to_string()]).is_err(), "{bad:?}");
        }
        let many: Vec<String> = (0..=MOST).map(|n| format!("img{n}")).collect();
        assert!(wanted(&many).is_err());
        assert_eq!(wanted(&[" nginx:1.29 ".into(), "nginx:1.29".into(), "redis:8".into()]).unwrap(), ["nginx:1.29", "redis:8"], "each once");
    }
}
