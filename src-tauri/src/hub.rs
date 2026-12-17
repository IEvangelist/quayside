//! Docker Hub search and tags, for finding images to pull. This is Docker Hub's public API, so it
//! works the same whichever engine is selected; other registries are pulled by exact name.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::engine::error::{EngineError, EngineResult};

const HUB: &str = "https://hub.docker.com/v2";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubRepository {
    /// What to pull: `redis` for official images, `bitnami/redis` otherwise.
    pub name: String,
    pub description: String,
    pub stars: u64,
    pub pulls: u64,
    pub official: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HubTag {
    pub name: String,
    pub updated: Option<String>,
    pub size_bytes: Option<u64>,
    pub platforms: Vec<String>,
}

#[derive(Deserialize)]
struct SearchPage {
    #[serde(default)]
    results: Vec<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    repo_name: String,
    #[serde(default)]
    short_description: Option<String>,
    #[serde(default)]
    star_count: u64,
    #[serde(default)]
    pull_count: u64,
    #[serde(default)]
    is_official: bool,
}

#[derive(Deserialize)]
struct TagsPage {
    #[serde(default)]
    results: Vec<TagResult>,
}

#[derive(Deserialize)]
struct TagResult {
    name: String,
    #[serde(default)]
    last_updated: Option<String>,
    #[serde(default)]
    full_size: Option<u64>,
    #[serde(default)]
    images: Vec<TagImage>,
}

#[derive(Deserialize)]
struct TagImage {
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    architecture: Option<String>,
    #[serde(default)]
    variant: Option<String>,
}

fn client() -> EngineResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(concat!("Berth/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| EngineError::Io(e.to_string()))
}

fn offline(e: reqwest::Error) -> EngineError {
    EngineError::Command {
        message: "Couldn't reach Docker Hub. Check your connection, or type the full image name to pull it.".into(),
        detail: Some(e.to_string()),
    }
}

pub fn repositories(page: &str) -> Vec<HubRepository> {
    serde_json::from_str::<SearchPage>(page)
        .map(|p| {
            p.results
                .into_iter()
                .map(|r| HubRepository {
                    name: r.repo_name.trim_start_matches("library/").to_string(),
                    description: r.short_description.unwrap_or_default().trim().to_string(),
                    stars: r.star_count,
                    pulls: r.pull_count,
                    official: r.is_official,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn tags(page: &str) -> Vec<HubTag> {
    serde_json::from_str::<TagsPage>(page)
        .map(|p| {
            p.results
                .into_iter()
                .map(|t| {
                    let mut platforms: Vec<String> = t
                        .images
                        .iter()
                        .filter_map(|i| {
                            let (os, arch) = (i.os.as_deref()?, i.architecture.as_deref()?);
                            (os != "unknown").then(|| match i.variant.as_deref().filter(|v| !v.is_empty()) {
                                Some(v) => format!("{os}/{arch}/{v}"),
                                None => format!("{os}/{arch}"),
                            })
                        })
                        .collect();
                    platforms.sort();
                    platforms.dedup();
                    HubTag { name: t.name, updated: t.last_updated, size_bytes: t.full_size, platforms }
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tauri::command]
pub async fn hub_search(query: String) -> EngineResult<Vec<HubRepository>> {
    let query = query.trim();
    if query.len() < 2 {
        return Ok(Vec::new());
    }
    let response = client()?.get(format!("{HUB}/search/repositories/")).query(&[("query", query), ("page_size", "12")]).send().await.map_err(offline)?;
    let body = response.error_for_status().map_err(offline)?.text().await.map_err(offline)?;
    Ok(rank(repositories(&body), query))
}

/// Exact matches first, then official images, then popularity; Hub's own order favors recency.
pub fn rank(mut list: Vec<HubRepository>, query: &str) -> Vec<HubRepository> {
    let q = query.to_lowercase();
    list.sort_by_key(|r| (r.name != q, !r.official, !r.name.ends_with(&format!("/{q}")) && r.name != q, std::cmp::Reverse(r.pulls)));
    list
}

#[tauri::command]
pub async fn hub_tags(repository: String) -> EngineResult<Vec<HubTag>> {
    let repository = repository.trim().trim_start_matches("docker.io/");
    if repository.is_empty() || !repository.chars().all(|c| c.is_ascii_alphanumeric() || "._-/".contains(c)) {
        return Err(EngineError::InvalidInput("That isn't a Docker Hub repository name.".into()));
    }
    let path = if repository.contains('/') { repository.to_string() } else { format!("library/{repository}") };
    let response =
        client()?.get(format!("{HUB}/repositories/{path}/tags")).query(&[("page_size", "25"), ("ordering", "last_updated")]).send().await.map_err(offline)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    let body = response.error_for_status().map_err(offline)?.text().await.map_err(offline)?;
    Ok(tags(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_results_drop_the_library_prefix() {
        let page = r#"{"results":[{"repo_name":"redis","short_description":"Redis is a data store","star_count":13000,"pull_count":1000000000,"is_official":true},{"repo_name":"bitnami/redis","star_count":300,"pull_count":5}]}"#;
        let r = repositories(page);
        assert_eq!(r[0].name, "redis");
        assert!(r[0].official);
        assert_eq!(r[1].name, "bitnami/redis");
        assert_eq!(r[1].description, "");
    }

    #[test]
    fn exact_and_official_matches_rank_first() {
        let repo = |name: &str, official: bool, pulls: u64| HubRepository { name: name.into(), description: String::new(), stars: 0, pulls, official };
        let ranked = rank(vec![repo("mcp/redis", false, 10), repo("redis/redis-stack", false, 500), repo("redis", true, 1_000_000)], "redis");
        let names: Vec<_> = ranked.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["redis", "mcp/redis", "redis/redis-stack"]);
    }

    #[test]
    fn tags_list_platforms() {
        let page = r#"{"results":[{"name":"8","last_updated":"2026-12-01T00:00:00Z","full_size":4000,"images":[{"os":"linux","architecture":"amd64"},{"os":"linux","architecture":"arm64","variant":"v8"},{"os":"unknown","architecture":"unknown"}]}]}"#;
        let t = tags(page);
        assert_eq!(t[0].platforms, ["linux/amd64", "linux/arm64/v8"]);
        assert_eq!(t[0].size_bytes, Some(4000));
    }
}
