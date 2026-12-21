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
use crate::engine::{wsl_path, wsl_path_in};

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
    let distro = conn.target.as_ref().ok().and_then(|t| t.cli.wsl_distro().map(str::to_string));
    rewrite_create(&mut body, distro.as_deref());
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    let req = Request::from_parts(parts, proxy::full(serde_json::to_vec(&body).unwrap_or_default()));
    conn.send(req, None).await.unwrap_or_else(|e| proxy::error(http::StatusCode::BAD_GATEWAY, format!("Quayside couldn't reach the engine's API: {e}")))
}

/// A Windows path as the distro sees it: `C:\src` is `/mnt/c/src`, and the distro's own
/// `\\wsl.localhost\<distro>\home\me` is `/home/me`. A path the distro can't reach is left for the
/// daemon to refuse.
fn in_distro(path: &str, distro: Option<&str>) -> String {
    match distro {
        Some(distro) => wsl_path_in(path, distro).unwrap_or_else(|_| path.to_string()),
        None => wsl_path(path),
    }
}

/// Windows paths in binds and bind mounts as the distro sees them.
pub fn rewrite_create(body: &mut Value, distro: Option<&str>) {
    if let Some(binds) = body.pointer_mut("/HostConfig/Binds").and_then(Value::as_array_mut) {
        for bind in binds.iter_mut() {
            if let Some((src, dst, opts)) = bind.as_str().and_then(split_bind).filter(|(src, ..)| is_windows_path(src)) {
                let opts = if opts.is_empty() { String::new() } else { format!(":{opts}") };
                *bind = Value::String(format!("{}:{dst}{opts}", in_distro(&src, distro)));
            }
        }
    }
    if let Some(mounts) = body.pointer_mut("/HostConfig/Mounts").and_then(Value::as_array_mut) {
        for mount in mounts.iter_mut().filter(|m| m.get("Type").and_then(Value::as_str) == Some("bind")) {
            if let Some(src) = mount.get("Source").and_then(Value::as_str).filter(|s| is_windows_path(s)).map(|s| in_distro(s, distro)) {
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
        rewrite_create(&mut body, Some("Ubuntu"));
        assert_eq!(body["HostConfig"]["Binds"], json!(["/mnt/c/src/app:/app:ro", "data:/data", "/var/run/docker.sock:/var/run/docker.sock"]));
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], "/mnt/d/cache");
        assert_eq!(body["HostConfig"]["Mounts"][1]["Source"], "v");

        let mut own = json!({"HostConfig": {"Binds": [r"\\wsl.localhost\Ubuntu\home\me\app:/app"], "Mounts": [{"Type": "bind", "Source": r"\\wsl$\Ubuntu\srv", "Target": "/srv"}]}});
        rewrite_create(&mut own, Some("Ubuntu"));
        assert_eq!(own["HostConfig"]["Binds"], json!(["/home/me/app:/app"]), "the distro's own folders are paths inside it");
        assert_eq!(own["HostConfig"]["Mounts"][0]["Source"], "/srv");
    }
}
