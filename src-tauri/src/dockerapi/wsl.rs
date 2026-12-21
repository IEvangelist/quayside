//! Docker API requests to Docker Engine in a WSL distro. The daemon is the real thing, but it runs
//! in Linux: folders from this PC in a create request (`C:\src:/app`) become the distro's
//! `/mnt/c/src`. Published ports already reach Windows through WSL's localhost forwarding.

use http::{Method, Request, Response, header};
use hyper::body::Incoming;
use serde_json::Value;

use super::{
    proxy::{self, Body, Conn},
    translate::{is_windows_path, split_bind},
};
use crate::engine::wsl_path;

pub async fn handle(conn: &Conn, req: Request<Incoming>) -> Response<Body> {
    let creates = req.method() == Method::POST && proxy::segments(req.uri().path()) == ["containers", "create"];
    if !creates {
        return conn.forward(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let mut body = match proxy::read_json(body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    rewrite_create(&mut body);
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    let req = Request::from_parts(parts, proxy::full(serde_json::to_vec(&body).unwrap_or_default()));
    conn.send(req, None).await.unwrap_or_else(|e| proxy::error(http::StatusCode::BAD_GATEWAY, format!("Quayside couldn't reach the engine's API: {e}")))
}

/// Windows paths in binds and bind mounts as the distro sees them.
pub fn rewrite_create(body: &mut Value) {
    if let Some(binds) = body.pointer_mut("/HostConfig/Binds").and_then(Value::as_array_mut) {
        for bind in binds.iter_mut() {
            if let Some((src, dst, opts)) = bind.as_str().and_then(split_bind).filter(|(src, ..)| is_windows_path(src)) {
                let opts = if opts.is_empty() { String::new() } else { format!(":{opts}") };
                *bind = Value::String(format!("{}:{dst}{opts}", wsl_path(&src)));
            }
        }
    }
    if let Some(mounts) = body.pointer_mut("/HostConfig/Mounts").and_then(Value::as_array_mut) {
        for mount in mounts.iter_mut().filter(|m| m.get("Type").and_then(Value::as_str) == Some("bind")) {
            if let Some(src) = mount.get("Source").and_then(Value::as_str).filter(|s| is_windows_path(s)).map(wsl_path) {
                mount["Source"] = Value::String(src);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn windows_folders_become_distro_paths() {
        let mut body = json!({"HostConfig": {
            "Binds": [r"C:\src\app:/app:ro", "data:/data", "/var/run/docker.sock:/var/run/docker.sock"],
            "Mounts": [{"Type": "bind", "Source": r"D:\cache", "Target": "/cache"}, {"Type": "volume", "Source": "v", "Target": "/v"}]
        }});
        rewrite_create(&mut body);
        assert_eq!(body["HostConfig"]["Binds"], json!(["/mnt/c/src/app:/app:ro", "data:/data", "/var/run/docker.sock:/var/run/docker.sock"]));
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], "/mnt/d/cache");
        assert_eq!(body["HostConfig"]["Mounts"][1]["Source"], "v");
    }
}
