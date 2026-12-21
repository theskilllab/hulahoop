//! Push notifications: the server tells the relay what is new in a
//! workspace's Inbox, one neutral message per event. An event is a new Inbox
//! item, or a task that was open at the last look and is Done now; the first
//! look at a workspace only takes its baseline.

use rule::{Item, Kind};
use std::collections::{HashMap, HashSet};
use std::env;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

pub(crate) mod message;
mod relay;
pub(crate) mod rule;
mod send;
mod watch;

/// The relay a server sends through when nothing names one: none, so a
/// server sends nothing until its owner chooses a relay.
pub const DEFAULT_PUSH_RELAY: &str = "";

/// How long one request to the relay may take. The state's lock is held
/// meanwhile, so this is also how long a registration may wait.
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);

/// The relay's address: `HULAHOOP_PUSH_RELAY`, else [`DEFAULT_PUSH_RELAY`],
/// without a trailing `/`.
pub fn relay_address() -> String {
    let address = env::var("HULAHOOP_PUSH_RELAY").unwrap_or_else(|_| DEFAULT_PUSH_RELAY.into());
    address.trim_end_matches('/').to_string()
}

/// What the watcher remembers of each workspace between looks.
pub(crate) struct State {
    /// Held from a look's first read to its last send, so sends are serial
    /// and two events never both register with the relay.
    pub(crate) seen: AsyncMutex<HashMap<Uuid, Seen>>,
    client: reqwest::Client,
}

impl Default for State {
    fn default() -> Self {
        let client = reqwest::Client::builder()
            .timeout(RELAY_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            seen: AsyncMutex::default(),
            client,
        }
    }
}

/// One workspace at the last look: what waited in its Inbox, and which
/// tasks were open.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    items: HashSet<(Item, Kind)>,
    unfinished: HashSet<Uuid>,
}

#[cfg(test)]
mod tests;
