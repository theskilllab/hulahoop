//! A schema for unit tests that are not about who is asking.

use super::{schema_builder, HulahoopSchema};
use crate::auth::CurrentUser;
use crate::engine::Engine;
use std::sync::Arc;

/// The schema as the machine account calls it: a member of every workspace
/// the tests seed. For tests that are not about who is asking.
pub(crate) async fn schema_as_owner(engine: Arc<Engine>) -> HulahoopSchema {
    let id = engine.db.local_user_id().await.unwrap();
    schema_builder(engine).data(CurrentUser { id }).finish()
}
