//! Newer tags for the catalog's images. Each template is pinned to a tag Quayside tested; a registry
//! may have a newer one of the same kind since. "The same kind" is the same shape once its digits are
//! blanked, as `scripts/templates-refresh.mjs` decides it: `18.7-alpine` moves to `18.8-alpine` or
//! `19.0-alpine`, never to `19.0` or `18.8-bookworm`.
//!
//! A check lists each repository's tags through `hub::list_tags` (Docker Hub, Quay, MCR and any OCI
//! registry, with saved sign-ins and mirrors), a few at once, and keeps the answer for six hours in
//! memory, so opening the Templates page again doesn't contact a registry. It runs only when someone
//! asks, or when Settings > Images checks for updates on its own; the window decides that.

use std::{
    future::Future,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use serde::Serialize;
use tokio::sync::Semaphore;

use super::catalog::{self, Template};
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

/// How long an answer stands before a check asks the registries again.
pub const TTL_MS: u64 = 6 * 60 * 60 * 1000;
/// Repositories read at once.
const AT_ONCE: usize = 4;
/// The longest one repository's tags may take.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest tag a registry accepts.
const MAX_TAG: usize = 128;

/// A template whose image has a newer tag of the same kind.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewerTag {
    pub template: String,
    /// The tag Quayside tested.
    pub current: String,
    pub newer: String,
    /// The newer image as people read it: `postgres:19.0-alpine`.
    pub image: String,
    /// Its first number differs: a new major version.
    pub major: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NewerTags {
    pub checked_ms: u64,
    /// Only the templates with a newer tag.
    pub templates: Vec<NewerTag>,
    /// Templates whose registry couldn't be read.
    pub failed: Vec<String>,
}

static CACHE: LazyLock<Mutex<Option<NewerTags>>> = LazyLock::new(Default::default);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

/// A tag's shape (each run of digits as `#`) and the numbers in it, or None when it has no digits.
pub fn tag_shape(tag: &str) -> Option<(String, Vec<u64>)> {
    let mut shape = String::with_capacity(tag.len());
    let mut numbers = Vec::new();
    let mut digits = String::new();
    for c in tag.chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            numbers.push(digits.parse::<u64>().ok()?);
            shape.push('#');
            digits.clear();
        }
        if c != '\0' {
            shape.push(c);
        }
    }
    (!numbers.is_empty()).then_some((shape, numbers))
}

/// The newest of `candidates` shaped like `current` whose numbers are higher, or None.
pub fn newer_tag<'a>(current: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let (shape, mine) = tag_shape(current)?;
    let mut best: Option<(&str, Vec<u64>)> = None;
    for tag in candidates {
        let Some((theirs, numbers)) = tag_shape(tag) else { continue };
        let floor = best.as_ref().map_or(&mine, |(_, n)| n);
        if theirs == shape && numbers > *floor {
            best = Some((tag, numbers));
        }
    }
    best.map(|(tag, _)| tag)
}

fn first_number(tag: &str) -> Option<u64> {
    tag_shape(tag).and_then(|(_, n)| n.first().copied())
}

/// `docker.io/library/postgres:18.7-alpine@sha256:…` as its repository and tag.
pub fn split_reference(reference: &str) -> Option<(&str, &str)> {
    let unpinned = reference.split('@').next().unwrap_or(reference);
    let colon = unpinned.rfind(':')?;
    (colon > unpinned.rfind('/').unwrap_or(0)).then(|| (&unpinned[..colon], &unpinned[colon + 1..]))
}

/// Whether `tag` could name an image's tag.
fn tag_ok(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= MAX_TAG
        && tag.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// The image a launch of `t` runs: its pinned image, or the same repository at `tag` when someone
/// chose a newer tag. Only a newer tag of the same kind will do.
pub fn launch_image(t: &Template, tag: Option<&str>) -> EngineResult<Option<String>> {
    let Some(tag) = tag else { return Ok(t.image.clone()) };
    let Some((repository, pinned)) = t.image.as_deref().and_then(split_reference) else {
        return Err(EngineError::InvalidInput(format!("{} runs as an app, so it launches with the versions Quayside tested.", t.name)));
    };
    if !tag_ok(tag) {
        return Err(EngineError::InvalidInput(format!("{} isn't an image tag.", catalog::visible(tag))));
    }
    if newer_tag(pinned, [tag]) != Some(tag) {
        return Err(EngineError::InvalidInput(format!("{} launches with {pinned} or a newer tag like it, not {}.", t.name, catalog::visible(tag))));
    }
    Ok(Some(format!("{repository}:{tag}")))
}

/// What `t`'s repository's `tags` offer over its pinned tag, if anything.
pub fn newer_for(t: &Template, tags: &[String]) -> Option<NewerTag> {
    let (repository, current) = split_reference(t.image.as_deref()?)?;
    let newer = newer_tag(current, tags.iter().map(String::as_str))?;
    Some(NewerTag {
        template: t.id.clone(),
        current: current.to_string(),
        newer: newer.to_string(),
        image: catalog::display_image(&format!("{repository}:{newer}")),
        major: first_number(current) != first_number(newer),
    })
}

/// Checks every single-image template with `lookup`, which lists a repository's tags, a few at once.
pub async fn check_with<F, Fut>(templates: &'static [Template], lookup: F) -> NewerTags
where
    F: Fn(String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = EngineResult<Vec<String>>> + Send + 'static,
{
    let lookup = Arc::new(lookup);
    let gate = Arc::new(Semaphore::new(AT_ONCE));
    let mut reads = tokio::task::JoinSet::new();
    for (i, t) in templates.iter().enumerate() {
        let Some((repository, _)) = t.image.as_deref().and_then(split_reference) else { continue };
        let (lookup, gate, repository) = (lookup.clone(), gate.clone(), repository.to_string());
        reads.spawn(crate::telemetry::propagate(async move {
            let _turn = gate.acquire_owned().await;
            let tags = match tokio::time::timeout(LOOKUP_TIMEOUT, lookup(repository)).await {
                Ok(Ok(tags)) => Some(tags),
                _ => None,
            };
            (i, tags)
        }));
    }
    let mut found = reads.join_all().await;
    found.sort_by_key(|(i, _)| *i);
    let mut out = NewerTags { checked_ms: now_ms(), ..Default::default() };
    for (i, tags) in found {
        let t = &templates[i];
        match tags {
            Some(tags) => out.templates.extend(newer_for(t, &tags)),
            None => out.failed.push(t.id.clone()),
        }
    }
    out
}

/// The catalog's newer tags, from the last six hours' answer unless `force`.
pub async fn check(force: bool) -> EngineResult<NewerTags> {
    let kept = CACHE.lock_safe().clone();
    if !force && let Some(kept) = kept.filter(|k| now_ms().saturating_sub(k.checked_ms) < TTL_MS) {
        return Ok(kept);
    }
    let templates = &catalog::catalog()?.templates;
    let lookup = |repository: String| async move { crate::hub::list_tags(&repository).await.map(|tags| tags.into_iter().map(|t| t.name).collect()) };
    let found = crate::telemetry::step("templates.newer", "List the catalog's newer tags", check_with(templates, lookup)).await;
    let singles = templates.iter().filter(|t| !t.is_stack()).count();
    // A check that reached no registry (offline) is asked again next time.
    if found.failed.len() < singles {
        *CACHE.lock_safe() = Some(found.clone());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates::catalog::find;

    #[test]
    fn picks_the_newest_tag_of_the_same_shape() {
        assert_eq!(newer_tag("13.6.5", ["13", "13.6", "13.6.5", "17.0.0", "17.0.1", "17.0.1-amd64", "latest"]), Some("17.0.1"));
        assert_eq!(newer_tag("18.7-alpine", ["18.8", "18.8-bookworm", "18.8-alpine", "19.0-alpine", "19beta1-alpine", "18.10-alpine"]), Some("19.0-alpine"));
        assert_eq!(newer_tag("v1.35.1", ["v1.36.0", "1.40.0", "v1.4.9"]), Some("v1.36.0"));
        assert_eq!(newer_tag("4.4.2-management-alpine", ["4.4.10-management-alpine", "4.4.9-management-alpine"]), Some("4.4.10-management-alpine"));
        assert_eq!(newer_tag("17.0.1", ["17.0.0", "13.6.5", "17.0.1"]), None);
        assert_eq!(newer_tag("vnext-latest", ["vnext-latest", "vnext-2"]), None, "a tag with no digits has no newer one");
    }

    #[test]
    fn a_major_version_is_a_new_first_number() {
        let pg = find("postgres").unwrap();
        let tags = ["18.8-alpine".to_string()];
        let minor = newer_for(pg, &tags).unwrap();
        assert_eq!((minor.newer.as_str(), minor.image.as_str(), minor.major), ("18.8-alpine", "postgres:18.8-alpine", false));
        let major = newer_for(pg, &["19.0-alpine".to_string()]).unwrap();
        assert!(major.major);
        assert_eq!(newer_for(pg, &[pg_tag(pg)]), None);
    }

    fn pg_tag(t: &Template) -> String {
        split_reference(t.image.as_deref().unwrap()).unwrap().1.to_string()
    }

    #[test]
    fn launches_a_newer_tag_of_the_same_kind_only() {
        let pg = find("postgres").unwrap();
        let pinned = pg_tag(pg);
        assert_eq!(launch_image(pg, None).unwrap(), pg.image.clone());
        let newer = launch_image(pg, Some("99.0-alpine")).unwrap().unwrap();
        assert_eq!(newer, "docker.io/library/postgres:99.0-alpine");
        assert!(!newer.contains('@'), "a newer tag isn't pinned");
        for bad in
            ["1.0-alpine", pinned.as_str(), "99.0", "99.0-bookworm", "latest", "99.0-alpine;rm", "-99.0-alpine", "", &format!("9{}", "9".repeat(MAX_TAG))]
        {
            assert!(matches!(launch_image(pg, Some(bad)), Err(EngineError::InvalidInput(_))), "{bad}");
        }
        let stack = find("postgres-pgadmin").unwrap();
        let e = launch_image(stack, Some("99.0")).unwrap_err();
        assert!(e.to_string().contains("app"), "{e}");
    }

    #[tokio::test]
    async fn a_registry_that_fails_leaves_out_only_its_templates() {
        let templates = &catalog::catalog().unwrap().templates;
        let found = check_with(templates, |repository: String| async move {
            match repository.as_str() {
                "docker.io/library/postgres" => Ok(vec!["18.7-alpine".into(), "19.0-alpine".into(), "19.0".into()]),
                "mcr.microsoft.com/aspire/dashboard" => Err(EngineError::Io("offline".into())),
                _ => Ok(Vec::new()),
            }
        })
        .await;
        assert_eq!(found.templates.iter().map(|n| (n.template.as_str(), n.newer.as_str(), n.major)).collect::<Vec<_>>(), [("postgres", "19.0-alpine", true)]);
        assert_eq!(found.failed, ["aspire-dashboard"]);
        assert!(found.checked_ms > 0);
    }

    #[test]
    fn splits_references_at_the_tag() {
        assert_eq!(split_reference("docker.io/library/postgres:18.7-alpine@sha256:abc"), Some(("docker.io/library/postgres", "18.7-alpine")));
        assert_eq!(split_reference("localhost:5000/app"), None);
        assert_eq!(split_reference("localhost:5000/app:1.2"), Some(("localhost:5000/app", "1.2")));
    }
}
