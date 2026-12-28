//! The WSL tool: every WSL disk with what it takes on the drive against what it holds, and the
//! memory WSL's VMs hold, as the Storage page shows them. It only reads; compacting and giving
//! memory back stay with the user on the Storage page.

use serde_json::Value;

use super::{Ctx, Stop};

pub(super) async fn storage(ctx: &Ctx) -> Result<Value, Stop> {
    let look = crate::wsldoctor::Look::with(ctx.host.backend().ok().as_ref());
    let breakdown = crate::wsldoctor::breakdown(&look, true).await?;
    Ok(crate::wsldoctor::summary(&breakdown))
}
