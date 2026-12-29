//! The organization tool: whether the organization's policy lets Quayside pull an image on the
//! engine in use, and why not, so an agent picks an allowed image before it tries.

use serde::Deserialize;
use serde_json::Value;

use super::{Ctx, Stop};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CheckArgs {
    image: String,
}

pub(super) async fn check(ctx: &Ctx, a: CheckArgs) -> Result<Value, Stop> {
    let engine = ctx.host.backend().ok().map(|b| b.kind);
    let answer = crate::org::check(engine, &a.image)?;
    Ok(serde_json::to_value(answer).unwrap_or_default())
}
