//! MCP Apps (the `io.modelcontextprotocol/ui` extension): views a host shows in its chat for some
//! tools' results. Each view is one HTML document with its style and script inline and no network;
//! it reads the result the host hands it and may call the same read tool again to refresh. Hosts
//! without the extension get the same text results and never see the views.

use rmcp::model::{ClientCapabilities, MetaObject, Resource, ResourceContents, Tool};
use serde_json::{Value, json};

pub const EXTENSION: &str = "io.modelcontextprotocol/ui";
pub const MIME: &str = "text/html;profile=mcp-app";

/// The shared head (theme, host messaging) followed by one view's own part.
macro_rules! view {
    ($file:literal) => {
        concat!(include_str!("apps/head.html"), include_str!(concat!("apps/", $file)))
    };
}

struct View {
    uri: &'static str,
    name: &'static str,
    title: &'static str,
    description: &'static str,
    html: &'static str,
    tools: &'static [&'static str],
}

const VIEWS: &[View] = &[
    View {
        uri: "ui://quayside/stats",
        name: "stats-view",
        title: "Container stats",
        description: "CPU and memory per container, against its limits.",
        html: view!("stats.html"),
        tools: &["get_container_stats"],
    },
    View { uri: "ui://quayside/insights", name: "insights-view", title: "Insights", description: "What Quayside noticed, worst first.", html: view!("insights.html"), tools: &["get_insights"] },
    View { uri: "ui://quayside/app", name: "app-view", title: "App", description: "An app's services, their state and what each waits for.", html: view!("app.html"), tools: &["get_app"] },
    View {
        uri: "ui://quayside/file-change",
        name: "file-change-view",
        title: "File change",
        description: "The lines an edit added and removed.",
        html: view!("file-change.html"),
        tools: &["edit_app_file", "undo_app_file_edit"],
    },
];

/// Whether the client said it shows MCP Apps views of this kind.
pub fn supported(capabilities: &ClientCapabilities) -> bool {
    capabilities
        .extensions
        .as_ref()
        .and_then(|e| e.get(EXTENSION))
        .and_then(|settings| settings.get("mimeTypes"))
        .and_then(Value::as_array)
        .is_some_and(|types| types.iter().any(|t| t.as_str() == Some(MIME)))
}

/// The view for a tool's results, if it has one.
pub fn view_for(tool: &str) -> Option<&'static str> {
    VIEWS.iter().find(|v| v.tools.contains(&tool)).map(|v| v.uri)
}

/// Points the tools that have a view at it, for a client that shows views.
pub fn decorate(mut tools: Vec<Tool>) -> Vec<Tool> {
    for tool in &mut tools {
        if let Some(uri) = view_for(&tool.name) {
            let mut meta = tool.meta.take().unwrap_or_default();
            meta.0.insert("ui".into(), json!({ "resourceUri": uri }));
            tool.meta = Some(meta);
        }
    }
    tools
}

pub fn resources() -> Vec<Resource> {
    VIEWS.iter().map(|v| Resource::new(v.uri, v.name).with_title(v.title).with_description(v.description).with_mime_type(MIME)).collect()
}

/// A view's document, with metadata saying it reaches no other origin.
pub fn read(uri: &str) -> Option<ResourceContents> {
    let view = VIEWS.iter().find(|v| v.uri == uri)?;
    let csp = json!({ "connectDomains": [], "resourceDomains": [], "frameDomains": [], "baseUriDomains": [] });
    let Value::Object(meta) = json!({ "ui": { "csp": csp, "prefersBorder": true } }) else { unreachable!() };
    Some(ResourceContents::text(view.html, uri).with_mime_type(MIME).with_meta(MetaObject(meta)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui_client() -> ClientCapabilities {
        let mut capabilities = ClientCapabilities::default();
        let Value::Object(settings) = json!({ "mimeTypes": [MIME] }) else { unreachable!() };
        capabilities.extensions = Some([(EXTENSION.to_string(), settings)].into());
        capabilities
    }

    #[test]
    fn only_clients_that_show_views_get_them() {
        assert!(supported(&ui_client()));
        assert!(!supported(&ClientCapabilities::default()));
        let mut other = ClientCapabilities::default();
        let Value::Object(settings) = json!({ "mimeTypes": ["text/uri-list"] }) else { unreachable!() };
        other.extensions = Some([(EXTENSION.to_string(), settings)].into());
        assert!(!supported(&other));
    }

    #[test]
    fn views_go_on_the_intended_tools_and_each_resolves() {
        let tools = decorate(super::super::tools::catalog());
        let mut with_view: Vec<&str> = tools.iter().filter(|t| t.meta.is_some()).map(|t| t.name.as_ref()).collect();
        with_view.sort_unstable();
        assert_eq!(with_view, ["edit_app_file", "get_app", "get_container_stats", "get_insights", "undo_app_file_edit"]);
        for tool in tools.iter().filter(|t| t.meta.is_some()) {
            let uri = tool.meta.as_ref().unwrap().0["ui"]["resourceUri"].as_str().unwrap();
            assert!(read(uri).is_some(), "{} points at {uri}, which doesn't resolve", tool.name);
        }
        for view in VIEWS {
            for tool in view.tools {
                assert!(super::super::tools::spec(tool).is_some(), "{} names a tool that doesn't exist: {tool}", view.uri);
            }
        }
        assert!(super::super::tools::catalog().iter().all(|t| t.meta.is_none()), "the plain catalog carries no view metadata");
    }

    #[test]
    fn each_view_reads_back_as_an_mcp_app_that_reaches_nothing() {
        let listed = resources();
        assert_eq!(listed.len(), VIEWS.len());
        for resource in &listed {
            assert!(resource.uri.starts_with("ui://quayside/"));
            let contents = serde_json::to_value(read(&resource.uri).unwrap()).unwrap();
            assert_eq!(contents["uri"], resource.uri.as_str());
            assert_eq!(contents["mimeType"], MIME);
            let csp = &contents["_meta"]["ui"]["csp"];
            for key in ["connectDomains", "resourceDomains", "frameDomains", "baseUriDomains"] {
                assert_eq!(csp[key], json!([]), "{} {key}", resource.uri);
            }
            assert!(contents["text"].as_str().unwrap().starts_with("<!DOCTYPE html>"));
        }
        assert!(read("ui://quayside/nothing").is_none());
    }

    #[test]
    fn views_never_write_html_or_reach_the_network() {
        for view in VIEWS {
            let html = view.html;
            assert!(html.len() < 15 * 1024, "{} is {} bytes", view.uri, html.len());
            assert!(html.contains("ui/initialize") && html.contains("</html>"), "{}", view.uri);
            for sink in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function", "<link", "<img", "<iframe", "src=", "@import", "url("] {
                assert!(!html.contains(sink), "{} uses {sink}", view.uri);
            }
            let urls = html.replace("http://www.w3.org/2000/svg", "");
            assert!(!urls.contains("http://") && !urls.contains("https://") && !urls.contains("//cdn"), "{} names an external URL", view.uri);
        }
    }
}
