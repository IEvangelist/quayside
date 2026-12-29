//! Serves each extension's UI from an origin of its own, `http://<id>.localhost:<port>` on
//! 127.0.0.1 and [::1], so extensions keep their storage apart and can't reach Quayside's page.
//! HTML gets `window.ddClient` (`ddclient.js`) injected before anything else loads.

use std::{
    convert::Infallible,
    net::{Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    sync::Arc,
};

use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use tokio::{net::TcpListener, sync::OnceCell};

use crate::engine::error::{EngineError, EngineResult};

const SHIM: &str = include_str!("ddclient.js");
const SHIM_PATH: &str = "/__quayside/ddclient.js";

static PORT: OnceCell<u16> = OnceCell::const_new();

/// Listeners on 127.0.0.1 and [::1] at one port. WebView2 tries [::1] first for `*.localhost` and
/// waits about 300 ms before falling back when nothing answers there. A PC without IPv6 gets
/// 127.0.0.1 alone. Only loopback: anything wider brings up Windows' firewall prompt.
pub async fn bind_loopback() -> std::io::Result<(u16, Vec<TcpListener>)> {
    let mut last = None;
    for _ in 0..8 {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = v4.local_addr()?.port();
        match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
            Ok(v6) => return Ok((port, vec![v4, v6])),
            // Something holds that port on [::1]: try another.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => last = Some(e),
            Err(_) => return Ok((port, vec![v4])),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no port was free on both loopback addresses")))
}

/// What a server answers a request with, given the data folder.
pub type Respond = fn(&Path, &Request<Incoming>) -> Response<Full<Bytes>>;

/// Serves `respond` on 127.0.0.1 and [::1] at one port, and returns the port.
pub async fn serve_loopback(data_dir: &Path, respond: Respond) -> std::io::Result<u16> {
    let (port, listeners) = bind_loopback().await?;
    let data_dir = Arc::new(data_dir.to_path_buf());
    for listener in listeners {
        let data_dir = data_dir.clone();
        tauri::async_runtime::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let data_dir: Arc<PathBuf> = data_dir.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |req| {
                        let data_dir = data_dir.clone();
                        async move { Ok::<_, Infallible>(respond(&data_dir, &req)) }
                    });
                    let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                });
            }
        });
    }
    Ok(port)
}

/// The port the server listens on, starting it the first time.
pub async fn port(data_dir: &Path) -> EngineResult<u16> {
    PORT.get_or_try_init(|| async move { Ok::<u16, EngineError>(serve_loopback(data_dir, respond).await?) }).await.copied()
}

/// Where an extension's UI page is.
pub fn url(id: &str, port: u16, src: &str) -> String {
    format!("http://{id}.localhost:{port}/{}", src.trim_start_matches('/'))
}

/// `docker-disk-usage-extension.localhost:51234` → the extension's id.
pub fn id_from_host(host: &str) -> Option<&str> {
    let name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    let id = name.strip_suffix(".localhost")?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(id)
}

/// A request path as a file under the UI folder, refusing anything that climbs out of it.
pub fn file_for(path: &str) -> Option<String> {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let decoded = percent_decode(path)?;
    let mut parts = Vec::new();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains('\\') || p.contains(':') => return None,
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn content_type(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The page with the shim's script first in `<head>`, so `window.ddClient` exists before the
/// extension's own scripts run.
pub fn inject(html: &str) -> String {
    inject_script(html, SHIM_PATH)
}

/// The page with a script first in `<head>`, before the page's own scripts.
pub fn inject_script(html: &str, src: &str) -> String {
    let tag = format!("<script src=\"{src}\"></script>");
    let lower = html.to_ascii_lowercase();
    match lower.find("<head").and_then(|at| lower[at..].find('>').map(|end| at + end + 1)) {
        Some(at) => format!("{}{tag}{}", &html[..at], &html[at..]),
        None => format!("{tag}{html}"),
    }
}

fn reply(status: StatusCode, kind: &str, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        // Only Quayside's own window can show an extension.
        .header("Content-Security-Policy", "frame-ancestors http://tauri.localhost tauri://localhost http://localhost:1420")
        .body(Full::new(body.into()))
        .unwrap_or_default()
}

/// The file a request asks for under the UI folder; `/` is the page metadata.json names, which
/// goes through the same check as any request.
pub fn page_file(path: &str, ui_src: Option<&str>) -> Option<String> {
    let file = file_for(path)?;
    if !file.is_empty() {
        return Some(file);
    }
    let page = file_for(ui_src.unwrap_or("index.html"))?;
    Some(if page.is_empty() { "index.html".into() } else { page })
}

fn respond(data_dir: &Path, req: &Request<Incoming>) -> Response<Full<Bytes>> {
    let host = req.headers().get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
    let Some(ext) = id_from_host(host).and_then(|id| super::get(data_dir, id).ok()) else {
        return reply(StatusCode::NOT_FOUND, "text/plain", "No such extension.");
    };
    if req.method() != hyper::Method::GET && req.method() != hyper::Method::HEAD {
        return reply(StatusCode::METHOD_NOT_ALLOWED, "text/plain", "Extension files are read-only.");
    }
    let path = req.uri().path();
    if path == SHIM_PATH {
        let info = serde_json::json!({
            "id": ext.id,
            "image": ext.image,
            "platform": if cfg!(windows) { "win32" } else if cfg!(target_os = "macos") { "darwin" } else { "linux" },
            "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
            "hostname": "localhost",
        });
        return reply(StatusCode::OK, "text/javascript; charset=utf-8", format!("const EXTENSION = {info};\n{SHIM}"));
    }
    if path == "/__quayside/icon" {
        return match ext.icon.as_deref().and_then(|i| std::fs::read(super::dir(data_dir, &ext.id).join(i)).ok()) {
            Some(bytes) => reply(StatusCode::OK, content_type(ext.icon.as_deref().unwrap_or_default()), bytes),
            None => reply(StatusCode::NOT_FOUND, "text/plain", "No icon."),
        };
    }
    let Some(file) = page_file(path, ext.ui.as_ref().map(|u| u.src.as_str())) else {
        return reply(StatusCode::BAD_REQUEST, "text/plain", "Bad path.");
    };
    let ui = super::dir(data_dir, &ext.id).join("ui");
    let full = ui.join(&file);
    // A link inside the UI folder mustn't lead out of it.
    let inside = matches!((ui.canonicalize(), full.canonicalize()), (Ok(root), Ok(f)) if f.starts_with(&root));
    if !inside {
        return reply(StatusCode::NOT_FOUND, "text/plain", "Not found.");
    }
    match std::fs::read(&full) {
        Ok(bytes) if content_type(&file).starts_with("text/html") => reply(StatusCode::OK, content_type(&file), inject(&String::from_utf8_lossy(&bytes))),
        Ok(bytes) => reply(StatusCode::OK, content_type(&file), bytes),
        Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", "Not found."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_name_extensions() {
        assert_eq!(id_from_host("docker-disk-usage-extension.localhost:51234"), Some("docker-disk-usage-extension"));
        assert_eq!(id_from_host("localhost:51234"), None);
        assert_eq!(id_from_host("evil.com.localhost:1"), None, "dots aren't in ids");
        assert_eq!(url("x", 5, "/index.html"), "http://x.localhost:5/index.html");
    }

    #[test]
    fn paths_stay_inside_the_ui_folder() {
        assert_eq!(file_for("/assets/app%20one.js?v=1").as_deref(), Some("assets/app one.js"));
        assert_eq!(file_for("/"), Some(String::new()));
        assert_eq!(file_for("/../extension.json"), None);
        assert_eq!(file_for("/%2e%2e/extension.json"), None);
        assert_eq!(file_for("/C:/Windows/win.ini"), None);
        assert_eq!(file_for("/a\\..\\b"), None);
    }

    #[test]
    fn the_default_page_stays_inside_the_ui_folder() {
        assert_eq!(page_file("/", Some("index.html#/home")).as_deref(), Some("index.html"));
        assert_eq!(page_file("/", None).as_deref(), Some("index.html"));
        assert_eq!(page_file("/", Some("index.html#/../../../../.ssh/id_rsa")).as_deref(), Some("index.html"));
        assert_eq!(page_file("/", Some("../../.ssh/id_rsa")), None);
        assert_eq!(page_file("/", Some("C:/Users/me/.ssh/id_rsa")), None);
        assert_eq!(page_file("/app.js", Some("../x")).as_deref(), Some("app.js"));
    }

    #[test]
    fn the_shim_loads_before_the_page() {
        assert_eq!(inject("<html><HEAD><title>x</title>"), "<html><HEAD><script src=\"/__quayside/ddclient.js\"></script><title>x</title>");
        assert_eq!(inject("<div>no head</div>"), "<script src=\"/__quayside/ddclient.js\"></script><div>no head</div>");
    }

    fn hello(_: &Path, _: &Request<Incoming>) -> Response<Full<Bytes>> {
        Response::new(Full::new(Bytes::from_static(b"hi")))
    }

    /// WebView2 asks [::1] first for `*.localhost`, and waits about 300 ms before it tries
    /// 127.0.0.1. Both answer at one port, each well within that.
    #[tokio::test]
    async fn both_loopback_addresses_answer_at_one_port() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let port = serve_loopback(Path::new("."), hello).await.unwrap();
        let mut addresses = vec![std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, port))];
        if std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
            addresses.push((Ipv6Addr::LOCALHOST, port).into());
        }
        for address in addresses {
            let mut times = Vec::new();
            for _ in 0..21 {
                let started = std::time::Instant::now();
                let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
                stream.write_all(b"GET / HTTP/1.1\r\nHost: hello.localhost\r\nConnection: close\r\n\r\n").await.unwrap();
                let mut reply = String::new();
                stream.read_to_string(&mut reply).await.unwrap();
                times.push(started.elapsed());
                assert!(reply.starts_with("HTTP/1.1 200") && reply.ends_with("hi"), "{address}: {reply}");
            }
            times.sort();
            let median = times[times.len() / 2];
            println!("{address}: a request on a new connection, median {median:?}");
            assert!(median < std::time::Duration::from_millis(100), "{address} took {median:?}");
        }
    }
}
