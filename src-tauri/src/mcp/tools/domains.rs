//! The local domains tool: which name opens which container, and at what address, as Settings >
//! Local domains and the Ports page show them. It only reads; trusting the certificate authority
//! stays with the user, since the system asks them first.

use serde_json::{Value, json};

use super::{Ctx, NoArgs, Stop};

pub(super) async fn list(_ctx: &Ctx, _: NoArgs) -> Result<Value, Stop> {
    let status = crate::domains::status();
    let names: Vec<Value> = status
        .routes
        .iter()
        .map(|r| {
            json!({
                "name": r.route.name,
                "url": r.url,
                "container": r.route.container,
                "app": r.route.app,
                "service": r.route.service,
                "port": r.route.container_port,
                "hostPort": r.route.host_port,
            })
        })
        .collect();
    let at = |port: Option<u16>| port.map(|p| format!("127.0.0.1:{p}"));
    Ok(json!({
        "engine": status.engine,
        "names": names,
        "http": at(status.http.port),
        "https": at(status.https.port),
        "httpsTrusted": status.trusted,
        "unsupported": status.unsupported,
        "conflicts": status.conflicts,
        "problems": status.problems,
    }))
}
