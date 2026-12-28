//! Docker API requests to Podman. Its Docker API lists the default network as `bridge`, as Docker
//! does, but container creation and `network connect` only know it by its own name, `podman`.
//! Clients that name the default network (Testcontainers for Go) get Podman's.

use http::{Method, Request, Response, Uri, header};
use hyper::body::Incoming;
use serde_json::Value;

use super::proxy::{self, Body, Conn};

const DOCKER_DEFAULT: &str = "bridge";
const PODMAN_DEFAULT: &str = "podman";

pub async fn handle(conn: &Conn, req: Request<Incoming>) -> Response<Body> {
    let segments = proxy::segments(req.uri().path());
    let creates = req.method() == Method::POST && segments == ["containers", "create"];
    let connects = segments.len() >= 3 && segments[0] == "networks" && segments[1] == DOCKER_DEFAULT && matches!(segments[2].as_str(), "connect" | "disconnect");
    if !creates && !connects {
        return conn.forward(req).await;
    }
    let (mut parts, body) = req.into_parts();
    if connects {
        let path = parts.uri.path().replacen(&format!("/networks/{DOCKER_DEFAULT}/"), &format!("/networks/{PODMAN_DEFAULT}/"), 1);
        let uri = match parts.uri.query() {
            Some(q) => format!("{path}?{q}"),
            None => path,
        };
        parts.uri = uri.parse::<Uri>().unwrap_or(parts.uri);
        return conn.forward(Request::from_parts(parts, body)).await;
    }
    let mut body = match proxy::read_json(body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    if let Err(response) = super::distro::apply(conn, &mut body).await {
        return response;
    }
    // The proxy and certificates Settings > Network gives new containers, after the client's own
    // folders are read from its distro: the bundle's path is already the engine's.
    crate::engine::proxy::containers::add_to_body(&mut body, crate::engine::model::EngineKind::Podman, true).await;
    rewrite_create(&mut body);
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    let req = Request::from_parts(parts, proxy::full(serde_json::to_vec(&body).unwrap_or_default()));
    conn.send(req, None).await.unwrap_or_else(|e| proxy::error(http::StatusCode::BAD_GATEWAY, format!("Quayside couldn't reach the engine's API: {e}")))
}

/// The default network named `bridge` in a create's endpoints becomes Podman's.
pub fn rewrite_create(body: &mut Value) {
    if let Some(endpoints) = body.pointer_mut("/NetworkingConfig/EndpointsConfig").and_then(Value::as_object_mut)
        && !endpoints.contains_key(PODMAN_DEFAULT)
        && let Some(endpoint) = endpoints.remove(DOCKER_DEFAULT)
    {
        endpoints.insert(PODMAN_DEFAULT.into(), endpoint);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_default_bridge_becomes_podmans_network() {
        let mut body = json!({"HostConfig": {"NetworkMode": "bridge"}, "NetworkingConfig": {"EndpointsConfig": {"bridge": {"Aliases": ["a"]}, "shop": {}}}});
        rewrite_create(&mut body);
        assert_eq!(body["NetworkingConfig"]["EndpointsConfig"], json!({"podman": {"Aliases": ["a"]}, "shop": {}}));
        assert_eq!(body["HostConfig"]["NetworkMode"], "bridge");
    }
}
