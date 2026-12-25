//! What the server remembers between syncs: who asked for one, App tokens and the rate limit.

use std::collections::HashMap;
use std::mem;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use std::time::Instant as StdInstant;

use chrono::{DateTime, Utc};
use tokio::sync;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::moments::moment;

/// What wakes the background sync before its interval is up, and which
/// repositories it should look at when it does.
#[derive(Default)]
pub struct SyncSignal {
    pub(super) wake: Notify,
    pub(super) pending: Mutex<Pending>,
    /// One sync at a time: the button and the timer would otherwise write the
    /// same rows twice.
    pub(super) running: sync::Mutex<()>,
    /// Wakes the conflict check loop: a merge or a sync may have opened one.
    pub(super) checks: Notify,
}

#[derive(Default)]
pub(super) struct Pending {
    pub(super) all: bool,
    pub(super) repos: Vec<Uuid>,
}

impl SyncSignal {
    /// The repositories asked for since the last sync; `None` means all.
    pub(super) fn take(&self) -> Option<Vec<Uuid>> {
        let mut pending = match self.pending.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let taken = mem::take(&mut *pending);
        if taken.all || taken.repos.is_empty() {
            None
        } else {
            Some(taken.repos)
        }
    }
}

/// What the server remembers about GitHub between calls: installation tokens
/// (GitHub mints them for an hour; minting one per call burns rate limit) and
/// when a rate limit lifts, so the sync stops asking until then.
#[derive(Default)]
pub struct GithubCache {
    app_tokens: Mutex<HashMap<(String, String), (String, StdInstant)>>,
    rate_limited_until: Mutex<Option<DateTime<Utc>>>,
}

/// An installation token is good for an hour; ten minutes are left as margin.
const APP_TOKEN_TTL: Duration = Duration::from_secs(50 * 60);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl GithubCache {
    pub(super) fn app_token(&self, owner: &str, name: &str) -> Option<String> {
        let tokens = locked(&self.app_tokens);
        tokens
            .get(&(owner.to_string(), name.to_string()))
            .filter(|(_, minted)| minted.elapsed() < APP_TOKEN_TTL)
            .map(|(token, _)| token.clone())
    }

    pub(super) fn keep_app_token(&self, owner: &str, name: &str, token: &str) {
        locked(&self.app_tokens).insert(
            (owner.to_string(), name.to_string()),
            (token.to_string(), StdInstant::now()),
        );
    }

    /// When the current rate limit lifts, if one is in force.
    pub(super) fn rate_limited(&self) -> Option<DateTime<Utc>> {
        let mut until = locked(&self.rate_limited_until);
        if until.is_some_and(|at| at <= Utc::now()) {
            *until = None;
        }
        *until
    }

    pub(super) fn limit_until(&self, at: DateTime<Utc>) {
        *locked(&self.rate_limited_until) = Some(at);
    }
}

/// The sentence a person reads for a rate limit.
pub(super) fn rate_limit_reason(until: DateTime<Utc>) -> String {
    format!(
        "GitHub's rate limit was reached; syncing again after {}",
        moment(until)
    )
}
