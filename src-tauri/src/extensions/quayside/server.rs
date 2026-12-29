//! Serves each Quayside extension's files from an origin of its own, `http://<id>.localhost:<port>`
//! on 127.0.0.1 and [::1], with the SDK's client (`sdk.js`) injected before the page's own scripts.
//! A page may load only its own files and reaches the network only through `quayside.net.fetch`,
//! which the bridge checks against the hosts it was granted: its Content-Security-Policy allows
//! nothing else.

use std::path::Path;

use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, Response, StatusCode, body::Incoming};
use serde_json::json;
use tokio::sync::OnceCell;

use super::registry::{self, Installed};
use crate::{
    engine::error::{EngineError, EngineResult},
    extensions::server::{content_type, id_from_host, inject_script, page_file, serve_loopback},
};

const SDK: &str = include_str!("sdk.js");
pub const SDK_PATH: &str = "/__quayside/sdk.js";
pub const ICON_PATH: &str = "__quayside/icon";
/// Only Quayside's own window can show an extension, and the page can't reach beyond its origin.
pub const CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
connect-src 'self'; media-src 'self' blob:; worker-src 'self' blob:; object-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'self'; \
frame-ancestors http://tauri.localhost tauri://localhost http://localhost:1420";

static PORT: OnceCell<u16> = OnceCell::const_new();

/// The port the server listens on, starting it the first time.
pub async fn port(data_dir: &Path) -> EngineResult<u16> {
    PORT.get_or_try_init(|| async move { Ok::<u16, EngineError>(serve_loopback(data_dir, respond).await?) }).await.copied()
}

/// The origin an extension's pages, and the messages they send, come from.
pub fn origin(id: &str, port: u16) -> String {
    format!("http://{id}.localhost:{port}")
}

pub fn url(id: &str, port: u16, path: &str) -> String {
    format!("{}/{}", origin(id, port), path.trim_start_matches('/'))
}

fn reply(status: StatusCode, kind: &str, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("Content-Security-Policy", CSP)
        .body(Full::new(body.into()))
        .unwrap_or_default()
}

/// The SDK's client, with which extension it's serving.
fn sdk_for(ext: &Installed) -> String {
    let info = json!({ "id": ext.id(), "name": ext.manifest.name, "version": ext.manifest.version });
    format!("window.__QUAYSIDE__ = {info};\n{SDK}")
}

fn respond(data_dir: &Path, req: &Request<Incoming>) -> Response<Full<Bytes>> {
    if !super::enabled() {
        return reply(StatusCode::NOT_FOUND, "text/plain", "Quayside extensions are off.");
    }
    let host = req.headers().get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
    let get = req.method() == hyper::Method::GET || req.method() == hyper::Method::HEAD;
    answer(data_dir, host, get, req.uri().path())
}

/// What the server answers for a request to `host` at `path`. The extension must be installed and
/// turned on, and only its own folder is served.
pub fn answer(data_dir: &Path, host: &str, get: bool, path: &str) -> Response<Full<Bytes>> {
    let Some(ext) = id_from_host(host).and_then(|id| registry::find(data_dir, id)) else {
        return reply(StatusCode::NOT_FOUND, "text/plain", "No such extension.");
    };
    if !ext.enabled {
        return reply(StatusCode::NOT_FOUND, "text/plain", "This extension is turned off.");
    }
    if !get {
        return reply(StatusCode::METHOD_NOT_ALLOWED, "text/plain", "Extension files are read-only.");
    }
    if path == SDK_PATH {
        return reply(StatusCode::OK, "text/javascript; charset=utf-8", sdk_for(&ext));
    }
    let root = ext.root(data_dir);
    if path.trim_start_matches('/') == ICON_PATH {
        return match ext.manifest.icon.as_deref().and_then(|i| inside(&root, i)).and_then(|f| std::fs::read(f).ok()) {
            Some(bytes) => reply(StatusCode::OK, content_type(ext.manifest.icon.as_deref().unwrap_or_default()), bytes),
            None => reply(StatusCode::NOT_FOUND, "text/plain", "No icon."),
        };
    }
    let Some(file) = page_file(path, Some(&ext.manifest.ui.entry)) else {
        return reply(StatusCode::BAD_REQUEST, "text/plain", "Bad path.");
    };
    let Some(full) = inside(&root, &file) else {
        return reply(StatusCode::NOT_FOUND, "text/plain", "Not found.");
    };
    match std::fs::read(&full) {
        Ok(bytes) if content_type(&file).starts_with("text/html") => {
            reply(StatusCode::OK, content_type(&file), inject_script(&String::from_utf8_lossy(&bytes), SDK_PATH))
        }
        Ok(bytes) => reply(StatusCode::OK, content_type(&file), bytes),
        Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", "Not found."),
    }
}

/// A file under the extension's folder, when it's there and no link leads it out of the folder.
fn inside(root: &Path, file: &str) -> Option<std::path::PathBuf> {
    let root = root.canonicalize().ok()?;
    let full = root.join(file).canonicalize().ok()?;
    (full.starts_with(&root) && full.is_file()).then_some(full)
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;
    use crate::extensions::quayside::registry::{Installed, Registry, Source};

    fn installed(dir: &Path, enabled: bool) -> Installed {
        let mut registry: Registry = crate::persist::fixtures::load("v0.12.0/quayside-extensions.json");
        let mut hello = registry.extensions.remove(0);
        hello.source = Source::Folder { path: dir.display().to_string() };
        hello.enabled = enabled;
        hello
    }

    fn setup(name: &str, enabled: bool) -> std::path::PathBuf {
        let data = std::env::temp_dir().join(format!("quayside-qext-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let folder = data.join("hello");
        std::fs::create_dir_all(folder.join("assets")).unwrap();
        std::fs::write(folder.join("index.html"), "<!doctype html><html><head><title>Hello</title></head><body>hi</body></html>").unwrap();
        std::fs::write(folder.join("assets/app.js"), "console.log(1)").unwrap();
        std::fs::write(folder.join("icon.svg"), "<svg/>").unwrap();
        std::fs::write(data.join("secret.txt"), "nope").unwrap();
        registry::put(&data, installed(&folder, enabled));
        data
    }

    fn text(response: Response<Full<Bytes>>) -> (StatusCode, String, Option<String>) {
        let status = response.status();
        let csp = response.headers().get("Content-Security-Policy").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body = tauri::async_runtime::block_on(response.into_body().collect()).unwrap().to_bytes();
        (status, String::from_utf8_lossy(&body).into_owned(), csp)
    }

    #[test]
    fn pages_get_the_sdk_first_and_a_policy_that_keeps_them_in() {
        let data = setup("pages", true);
        let (status, body, csp) = text(answer(&data, "hello.localhost:5123", true, "/"));
        assert_eq!(status, StatusCode::OK);
        assert!(body.starts_with("<!doctype html><html><head><script src=\"/__quayside/sdk.js\"></script><title>"), "{body}");
        let csp = csp.unwrap();
        assert!(csp.contains("connect-src 'self'") && csp.contains("frame-ancestors http://tauri.localhost"), "{csp}");
        let (_, sdk, _) = text(answer(&data, "hello.localhost:5123", true, SDK_PATH));
        assert!(sdk.starts_with("window.__QUAYSIDE__ = {\"id\":\"hello\""), "{}", &sdk[..80]);
        assert_eq!(text(answer(&data, "hello.localhost:5123", true, "/assets/app.js")).1, "console.log(1)");
        assert_eq!(text(answer(&data, "hello.localhost:5123", true, "/__quayside/icon")).1, "<svg/>");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn only_the_extensions_folder_is_served() {
        let data = setup("folder", true);
        for path in ["/../secret.txt", "/%2e%2e/secret.txt", "/C:/Windows/win.ini", "/missing.html"] {
            assert_ne!(text(answer(&data, "hello.localhost:5123", true, path)).0, StatusCode::OK, "{path}");
        }
        assert_eq!(text(answer(&data, "other.localhost:5123", true, "/")).0, StatusCode::NOT_FOUND, "an extension that isn't installed");
        assert_eq!(text(answer(&data, "evil.com:5123", true, "/")).0, StatusCode::NOT_FOUND);
        assert_eq!(text(answer(&data, "hello.localhost:5123", false, "/")).0, StatusCode::METHOD_NOT_ALLOWED);
        let _ = std::fs::remove_dir_all(&data);
        let off = setup("off", false);
        let (status, body, _) = text(answer(&off, "hello.localhost:5123", true, "/"));
        assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, "This extension is turned off."));
        let _ = std::fs::remove_dir_all(&off);
    }

    #[test]
    fn urls_and_origins_name_the_extension() {
        assert_eq!(origin("hello", 5123), "http://hello.localhost:5123");
        assert_eq!(url("hello", 5123, "/index.html"), "http://hello.localhost:5123/index.html");
        assert_eq!(url("hello", 5123, ICON_PATH), "http://hello.localhost:5123/__quayside/icon");
    }
}
