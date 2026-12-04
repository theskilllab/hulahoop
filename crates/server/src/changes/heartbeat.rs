//! A quiet live connection still says it is there.
//!
//! A network can drop a connection without telling either end: a proxy recycles
//! it, a laptop sleeps. The app then waits on a socket that looks open. So a
//! connection with nothing to report sends an empty change now and then, and an
//! app that hears nothing for longer than that knows to reconnect. The app
//! sends nothing of its own.
//!
//! The empty change is an ordinary `WorkspaceChange` that names no table, so
//! an app released before this reloads nothing for it.

use super::WorkspaceChange;
use futures::{stream, Stream, StreamExt};
use std::time::Duration;
use tokio::time;

/// How long a connection stays quiet before it says it is still there.
pub const QUIET: Duration = Duration::from_secs(30);

/// `changes`, with an empty change after every `quiet` stretch without one.
/// It ends when `changes` ends.
pub fn add<S>(changes: S, quiet: Duration) -> impl Stream<Item = WorkspaceChange> + Send + 'static
where
    S: Stream<Item = WorkspaceChange> + Send + 'static,
{
    stream::unfold(Box::pin(changes), move |mut changes| async move {
        // Giving up on `next` loses nothing: the stream keeps what it was
        // waiting on and the following call picks it up.
        match time::timeout(quiet, changes.next()).await {
            Ok(Some(change)) => Some((change, changes)),
            Ok(None) => None,
            Err(_) => Some((WorkspaceChange::default(), changes)),
        }
    })
}

#[cfg(test)]
mod tests;
