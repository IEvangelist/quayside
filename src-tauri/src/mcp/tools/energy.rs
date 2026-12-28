//! The energy tool: watts each engine's processes and the active engine's busiest containers use,
//! as Energy estimates sees them. A Labs feature's tool, listed only while `energy` is on.

use serde_json::Value;

use super::{Ctx, Stop};

pub(super) async fn get(ctx: &Ctx) -> Result<Value, Stop> {
    let backend = ctx.host.backend().ok();
    Ok(crate::energy::report(backend.as_ref()).await?)
}
