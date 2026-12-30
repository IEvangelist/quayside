//! A Marketplace extension's details page: what its image's labels say (the long description,
//! screenshots, links and changelog Docker Desktop's Marketplace shows), read from the registry
//! without pulling the image.
//!
//! The labels hold HTML. Quayside never renders it: `blocks` turns it into headings, paragraphs
//! and list items of plain text. Screenshots point at any host, so they're shown from Docker's own
//! copy on `desktop.docker.com`, the one host the window loads remote images from.

use std::{collections::BTreeMap, time::Duration};

use serde::Serialize;
use serde_json::Value;

use crate::engine::error::{EngineError, EngineResult};

/// The most blocks a description or changelog keeps.
const MAX_BLOCKS: usize = 200;
/// The longest one block's text may be, in characters.
const MAX_TEXT: usize = 4000;
const MAX_SCREENSHOTS: usize = 12;
const MAX_LINKS: usize = 12;
/// The longest reading the labels may take.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// The tag the labels came from.
    pub tag: String,
    pub title: Option<String>,
    pub vendor: Option<String>,
    pub summary: Option<String>,
    pub details: Vec<Block>,
    pub changelog: Vec<Block>,
    pub screenshots: Vec<Screenshot>,
    pub links: Vec<LinkOut>,
    pub publisher_url: Option<String>,
    /// Where its source lives (`org.opencontainers.image.source`).
    pub source: Option<String>,
    /// The Extensions SDK version it asks for, like `>= 0.3.0`.
    pub api_version: Option<String>,
    pub categories: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Block {
    pub kind: BlockKind,
    pub text: String,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum BlockKind {
    Heading,
    Paragraph,
    Item,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    /// Docker's copy on `desktop.docker.com`.
    pub url: String,
    pub alt: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkOut {
    pub title: String,
    pub url: String,
}

/// HTML as plain-text blocks: each heading, paragraph and list item its own, inline markup dropped.
pub fn blocks(html: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text = String::new();
    // The innermost heading or list item the text is in.
    let mut within: Vec<BlockKind> = Vec::new();
    let mut skipping: Option<String> = None;
    let flush = |text: &mut String, within: &[BlockKind], out: &mut Vec<Block>| {
        let words = super::decode(text).split_whitespace().collect::<Vec<_>>().join(" ");
        text.clear();
        if !words.is_empty() && out.len() < MAX_BLOCKS {
            out.push(Block { kind: within.last().copied().unwrap_or(BlockKind::Paragraph), text: words.chars().take(MAX_TEXT).collect() });
        }
    };
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        if skipping.is_none() {
            text.push_str(&rest[..lt]);
        }
        let Some(gt) = rest[lt..].find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        if let Some(skipped) = &skipping {
            if closing && *skipped == name {
                skipping = None;
            }
            continue;
        }
        if !closing && (name == "script" || name == "style") {
            skipping = Some(name);
            continue;
        }
        let kind = match name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(BlockKind::Heading),
            "li" => Some(BlockKind::Item),
            "p" | "div" | "br" | "ul" | "ol" | "table" | "tr" | "blockquote" | "pre" | "hr" => None,
            _ => continue,
        };
        flush(&mut text, &within, &mut out);
        match (kind, closing) {
            (Some(kind), false) => within.push(kind),
            (Some(kind), true) if within.last() == Some(&kind) => {
                within.pop();
            }
            _ => {}
        }
    }
    if skipping.is_none() {
        text.push_str(rest);
    }
    flush(&mut text, &within, &mut out);
    out
}

/// Docker's copy of an image a label points at, which it keeps on `desktop.docker.com` under the
/// extension's repository and the original host:
/// `https://s3.example.com/a/b.png` → `https://desktop.docker.com/extensions/<ns>_<name>/s3_example_com/a/b.png`.
pub fn mirror(repository: &str, url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let path_ok =
        !path.is_empty() && !path.split('/').any(|s| s == ".." || s == ".") && path.chars().all(|c| c.is_ascii_alphanumeric() || "-._~/%+@(),".contains(c));
    if !host_ok || !path_ok {
        return None;
    }
    if host.eq_ignore_ascii_case("desktop.docker.com") {
        return Some(format!("https://desktop.docker.com/{path}"));
    }
    Some(format!("https://desktop.docker.com/extensions/{}/{}/{path}", repository.replace('/', "_"), host.replace('.', "_")))
}

fn web(url: &str) -> Option<String> {
    let url = url.trim();
    (url.starts_with("https://") || url.starts_with("http://")).then(|| url.to_string()).filter(|u| u.len() <= 2048 && !u.chars().any(char::is_whitespace))
}

/// What an extension's labels say, for its page.
pub fn listing(repository: &str, tag: &str, labels: &BTreeMap<String, String>) -> Listing {
    let label = |key: &str| labels.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    let json = |key: &str| label(key).and_then(|v| serde_json::from_str::<Value>(v).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let field = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default().to_string();
    let screenshots = json("com.docker.extension.screenshots")
        .iter()
        .filter_map(|s| Some(Screenshot { url: mirror(repository, &field(s, "url"))?, alt: field(s, "alt") }))
        .take(MAX_SCREENSHOTS)
        .collect();
    let links = json("com.docker.extension.additional-urls")
        .iter()
        .filter_map(|l| {
            let url = web(&field(l, "url"))?;
            let title = Some(field(l, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| url.clone());
            Some(LinkOut { title, url })
        })
        .take(MAX_LINKS)
        .collect();
    Listing {
        tag: tag.to_string(),
        title: label("org.opencontainers.image.title").map(str::to_string),
        vendor: label("org.opencontainers.image.vendor").map(str::to_string),
        summary: label("org.opencontainers.image.description").map(str::to_string),
        details: label("com.docker.extension.detailed-description").map(blocks).unwrap_or_default(),
        changelog: label("com.docker.extension.changelog").map(blocks).unwrap_or_default(),
        screenshots,
        links,
        publisher_url: label("com.docker.extension.publisher-url").and_then(web),
        source: label("org.opencontainers.image.source").and_then(web),
        api_version: label("com.docker.desktop.extension.api.version").map(str::to_string),
        categories: label("com.docker.extension.categories")
            .map(|c| c.split(',').map(str::trim).filter(|c| !c.is_empty()).map(str::to_string).collect())
            .unwrap_or_default(),
    }
}

/// `docker/disk-usage-extension`: a Docker Hub repository, as the catalog names it.
pub fn repository(image: &str) -> EngineResult<String> {
    let image = image.trim();
    let segment = |s: &str| {
        s.len() <= 255
            && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
    };
    match image.split_once('/') {
        Some((namespace, name)) if segment(namespace) && segment(name) => Ok(image.to_string()),
        _ => Err(EngineError::InvalidInput("That isn't an extension in Docker Hub's catalog.".into())),
    }
}

async fn labels(repository: &str, tag: &str) -> EngineResult<BTreeMap<String, String>> {
    let resolved = tokio::time::timeout(TIMEOUT, crate::layers::remote::resolve(&format!("{repository}:{tag}"), None))
        .await
        .map_err(|_| EngineError::Timeout(TIMEOUT.as_secs()))??;
    Ok(resolved.config.config.as_ref().map(|c| crate::layers::archive::RunConfig::from_value(c).labels).unwrap_or_default())
}

/// The tag Docker Hub updated last, for an extension with no `latest`.
async fn newest_tag(repository: &str) -> Option<String> {
    let page: Value = crate::hub::client_with(Duration::from_secs(10))
        .ok()?
        .get(format!("{}/repositories/{repository}/tags", crate::hub::HUB))
        .query(&[("page_size", "1"), ("ordering", "last_updated")])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    page.pointer("/results/0/name").and_then(Value::as_str).map(str::to_string)
}

/// A Marketplace extension's details, from the labels of the image Install would pull (`latest`,
/// or the newest tag when it has none).
#[crate::telemetry::command]
pub async fn extension_listing(image: String) -> EngineResult<Listing> {
    let repository = repository(&image)?;
    match labels(&repository, "latest").await {
        Ok(found) => Ok(listing(&repository, "latest", &found)),
        Err(first) => {
            let Some(tag) = newest_tag(&repository).await.filter(|t| t != "latest") else { return Err(first) };
            Ok(listing(&repository, &tag, &labels(&repository, &tag).await?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(blocks: &[Block]) -> Vec<(BlockKind, &str)> {
        blocks.iter().map(|b| (b.kind, b.text.as_str())).collect()
    }

    #[test]
    fn blocks_keep_headings_paragraphs_and_items_apart() {
        // Disk Usage's own label, as Docker Hub serves it.
        let html = "<p>Disk Usage displays and categorizes the disk space used by Docker.</p>     <h3 id=who-might-find-it-useful->Who might find it useful?</h3>     <ul>     <li><p>If you need more <strong>visibility</strong>.</p>     </li>     <li>Unused images</li>     </ul>     ";
        assert_eq!(
            kinds(&blocks(html)),
            vec![
                (BlockKind::Paragraph, "Disk Usage displays and categorizes the disk space used by Docker."),
                (BlockKind::Heading, "Who might find it useful?"),
                (BlockKind::Item, "If you need more visibility."),
                (BlockKind::Item, "Unused images"),
            ]
        );
    }

    #[test]
    fn blocks_drop_scripts_and_decode_text_without_markup() {
        let html = "Plain &amp; simple<br>next line<script>alert('x')</script><style>p{}</style><img src=x onerror=alert(1)> tail &lt;b&gt;";
        assert_eq!(kinds(&blocks(html)), vec![(BlockKind::Paragraph, "Plain & simple"), (BlockKind::Paragraph, "next line tail <b>")]);
        assert_eq!(blocks("<p>unclosed <a href"), vec![Block { kind: BlockKind::Paragraph, text: "unclosed".into() }]);
        assert!(blocks("").is_empty());
    }

    #[test]
    fn screenshots_come_from_dockers_copy() {
        assert_eq!(
            mirror("docker/disk-usage-extension", "https://docker-extension-screenshots.s3.amazonaws.com/disk-usage-extension/1-disk-usage.png").as_deref(),
            Some(
                "https://desktop.docker.com/extensions/docker_disk-usage-extension/docker-extension-screenshots_s3_amazonaws_com/disk-usage-extension/1-disk-usage.png"
            )
        );
        assert_eq!(mirror("a/b", "https://desktop.docker.com/extensions/x/y.png?v=1").as_deref(), Some("https://desktop.docker.com/extensions/x/y.png"));
        for bad in [
            "http://example.com/a.png",
            "https://example.com/",
            "https://user@example.com/a.png",
            "https://example.com/../a.png",
            "https://example.com/a b.png",
            "javascript:alert(1)",
        ] {
            assert_eq!(mirror("a/b", bad), None, "{bad}");
        }
    }

    #[test]
    fn listing_reads_the_labels_docker_desktop_shows() {
        let labels: BTreeMap<String, String> = [
            ("org.opencontainers.image.title", "Portainer"),
            ("org.opencontainers.image.vendor", "Portainer Inc."),
            ("com.docker.extension.screenshots", r#"[{"alt": "one", "url": "https://assets.example.com/1.png"}, {"alt": "bad", "url": "ftp://x/2.png"}]"#),
            (
                "com.docker.extension.additional-urls",
                r#"[{"title":"Docs","url":"https://docs.portainer.io"},{"title":"Bad","url":"javascript:alert(1)"},{"url":"https://example.com/support"}]"#,
            ),
            ("com.docker.extension.changelog", "<ul><li>Fixed a bug.</li></ul>"),
            ("com.docker.extension.categories", "utility-tools, container-orchestration,"),
            ("com.docker.extension.publisher-url", "javascript:alert(1)"),
            ("org.opencontainers.image.source", "https://github.com/portainer/portainer"),
            ("com.docker.extension.detailed-description", "   "),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let l = listing("portainer/portainer-docker-extension", "2.45.6", &labels);
        assert_eq!((l.tag.as_str(), l.title.as_deref(), l.vendor.as_deref()), ("2.45.6", Some("Portainer"), Some("Portainer Inc.")));
        assert_eq!(
            l.screenshots,
            vec![Screenshot {
                url: "https://desktop.docker.com/extensions/portainer_portainer-docker-extension/assets_example_com/1.png".into(),
                alt: "one".into()
            }]
        );
        assert_eq!(
            l.links,
            vec![
                LinkOut { title: "Docs".into(), url: "https://docs.portainer.io".into() },
                LinkOut { title: "https://example.com/support".into(), url: "https://example.com/support".into() }
            ]
        );
        assert_eq!(kinds(&l.changelog), vec![(BlockKind::Item, "Fixed a bug.")]);
        assert_eq!(l.categories, vec!["utility-tools", "container-orchestration"]);
        assert_eq!((l.publisher_url, l.source.as_deref()), (None, Some("https://github.com/portainer/portainer")));
        assert!(l.details.is_empty());
        assert_eq!(listing("a/b", "latest", &BTreeMap::new()).screenshots, vec![]);
    }

    #[test]
    fn only_a_hub_repository_is_read() {
        assert_eq!(repository(" docker/disk-usage-extension ").unwrap(), "docker/disk-usage-extension");
        for bad in ["", "disk-usage", "docker/disk:latest", "ghcr.io/a/b", "Docker/X", "a/b c", "../b"] {
            assert!(repository(bad).is_err(), "{bad}");
        }
    }
}
