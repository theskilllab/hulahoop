//! A Pi launch with no provider key is refused at claim, before any harness
//! starts. Both claim handlers need to tell that refusal from a real error.

use crate::engine::MissingProviderKey;

/// The refusal's message, when building a spec failed because no connector
/// serves a Pi agent's model.
pub(super) fn refusal(error: &anyhow::Error) -> Option<String> {
    error
        .downcast_ref::<MissingProviderKey>()
        .map(MissingProviderKey::message)
}
