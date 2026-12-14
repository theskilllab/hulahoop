//! Who may reach a note through the app: another person's private note is
//! answered as if it did not exist.

use super::{engine, signed_in};
use crate::services::MemoryService;
use async_graphql::Context;
use uuid::Uuid;

/// Fails with "Memory not found" when the note is someone else's private
/// note, so a member can neither change it nor learn that it exists.
pub(super) async fn visible(ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<()> {
    let user = signed_in(ctx)?;
    if MemoryService::new(&engine(ctx).db)
        .hidden_from(id, user)
        .await?
    {
        return Err(async_graphql::Error::new("Memory not found"));
    }
    Ok(())
}
