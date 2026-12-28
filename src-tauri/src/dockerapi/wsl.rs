//! Docker API requests to Docker Engine, which is the real daemon. In a WSL distro it runs in
//! Linux, so folders from this PC in a create request (`C:\src:/app`) become the distro's
//! `/mnt/c/src`; published ports already reach Windows through WSL's localhost forwarding. On every
//! Docker Engine, a container that mounts the socket the client reached Quayside on gets the
//! daemon's own socket instead.

use http::{Method, Request, Response, header};
use hyper::body::Incoming;
use serde_json::Value;

use super::{
    proxy::{self, Body, Conn},
    translate::{is_windows_path, split_bind},
};
use crate::engine::{wsl_path, wsl_path_in};

/// `in_wsl`: the daemon runs in a WSL distro, so Windows paths need translating too.
pub async fn handle(conn: &Conn, req: Request<Incoming>, in_wsl: bool) -> Response<Body> {
    let segments = proxy::segments(req.uri().path());
    // A container with folders shared from a WSL distro gets them shared again, as WSL may have
    // restarted since.
    if req.method() == Method::POST && segments.len() == 3 && segments[0] == "containers" && matches!(segments[2].as_str(), "start" | "restart") {
        super::distro::reshare(conn, &segments[1]).await;
        return conn.forward(req).await;
    }
    let creates = req.method() == Method::POST && segments == ["containers", "create"];
    if !creates {
        return conn.forward(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let mut body = match proxy::read_json(body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    if let Err(response) = super::distro::apply(conn, &mut body).await {
        return response;
    }
    let distro = if in_wsl { conn.target.as_ref().ok().and_then(|t| t.cli.wsl_distro().map(str::to_string)) } else { None };
    // The proxy and certificates Settings > Network gives new containers, before Windows paths
    // are translated for the distro.
    let folders = conn.target.as_ref().map_or(true, |t| t.cli.folders_reach());
    crate::engine::proxy::containers::add_to_body(&mut body, crate::engine::model::EngineKind::Docker, folders).await;
    rewrite_create(&mut body, in_wsl, distro.as_deref());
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

/// Quayside's sockets in binds and bind mounts as the daemon's, and in WSL, Windows paths as the
/// distro sees them.
pub fn rewrite_create(body: &mut Value, in_wsl: bool, distro: Option<&str>) {
    if let Some(binds) = body.pointer_mut("/HostConfig/Binds").and_then(Value::as_array_mut) {
        for bind in binds.iter_mut() {
            let Some((src, dst, opts)) = bind.as_str().and_then(split_bind) else { continue };
            let opts = if opts.is_empty() { String::new() } else { format!(":{opts}") };
            if quayside_socket(&src) {
                *bind = Value::String(format!("{DAEMON_SOCKET}:{dst}{opts}"));
            } else if in_wsl && is_windows_path(&src) {
                *bind = Value::String(format!("{}:{dst}{opts}", in_distro(&src, distro)));
            }
        }
    }
    if let Some(mounts) = body.pointer_mut("/HostConfig/Mounts").and_then(Value::as_array_mut) {
        for mount in mounts.iter_mut().filter(|m| m.get("Type").and_then(Value::as_str) == Some("bind")) {
            let Some(src) = mount.get("Source").and_then(Value::as_str) else { continue };
            let src = if quayside_socket(src) {
                DAEMON_SOCKET.to_string()
            } else if in_wsl && is_windows_path(src) {
                in_distro(src, distro)
            } else {
                continue;
            };
            mount["Source"] = Value::String(src);
        }
    }
}

/// Where the daemon serves its API, as a path it can mount; Testcontainers' default too.
const DAEMON_SOCKET: &str = "/var/run/docker.sock";

/// Clients mount the socket in `DOCKER_HOST` into containers that drive Docker, like Testcontainers'
/// Ryuk. The daemon can't mount a Windows pipe, and Quayside's socket answers only this user, not
/// the root a container runs as.
fn quayside_socket(src: &str) -> bool {
    if src.starts_with(r"\\.\pipe\") || src.starts_with("//./pipe/") {
        return true;
    }
    #[cfg(unix)]
    {
        // Rootless Docker has no /var/run/docker.sock, and its containers' root is this user, whom
        // Quayside's socket answers.
        let private = crate::mcp::pipe::private_path("docker.sock");
        src.ends_with(".sock") && std::path::Path::new(src).parent() == private.parent() && (cfg!(target_os = "macos") || std::path::Path::new(DAEMON_SOCKET).exists())
    }
    #[cfg(not(unix))]
    {
        false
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
        rewrite_create(&mut body, true, Some("Ubuntu"));
        assert_eq!(body["HostConfig"]["Binds"], json!(["/mnt/c/src/app:/app:ro", "data:/data", "/var/run/docker.sock:/var/run/docker.sock"]));
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], "/mnt/d/cache");
        assert_eq!(body["HostConfig"]["Mounts"][1]["Source"], "v");

        let mut own = json!({"HostConfig": {"Binds": [r"\\wsl.localhost\Ubuntu\home\me\app:/app"], "Mounts": [{"Type": "bind", "Source": r"\\wsl$\Ubuntu\srv", "Target": "/srv"}]}});
        rewrite_create(&mut own, true, Some("Ubuntu"));
        assert_eq!(own["HostConfig"]["Binds"], json!(["/home/me/app:/app"]), "the distro's own folders are paths inside it");
        assert_eq!(own["HostConfig"]["Mounts"][0]["Source"], "/srv");
    }

    #[test]
    fn quaysides_sockets_become_the_daemons() {
        #[cfg(unix)]
        let own = crate::mcp::pipe::private_path("quayside-docker.sock").display().to_string();
        #[cfg(not(unix))]
        let own = "//./pipe/quayside-docker".to_string();
        let mut body = json!({"HostConfig": {
            "Binds": [format!("{own}:/var/run/docker.sock:rw"), "/srv/app.sock:/app.sock"],
            "Mounts": [{"Type": "bind", "Source": r"\\.\pipe\docker_engine", "Target": "/var/run/docker.sock"}]
        }});
        rewrite_create(&mut body, false, None);
        assert_eq!(body["HostConfig"]["Binds"], json!(["/var/run/docker.sock:/var/run/docker.sock:rw", "/srv/app.sock:/app.sock"]));
        assert_eq!(body["HostConfig"]["Mounts"][0]["Source"], "/var/run/docker.sock");
    }
}
