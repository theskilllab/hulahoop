//! Reading values back as the database stores them.

use anyhow::{anyhow, Result};
use chrono::{DateTime, NaiveDateTime, Utc};

/// A stored timestamp read as sqlx read the column before: RFC 3339, or
/// SQLite's own `YYYY-MM-DD HH:MM:SS` taken as UTC. Anything else is an
/// error naming `what` was read.
pub(crate) fn stored_time(text: &str, what: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .map(|time| time.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f").map(|time| time.and_utc())
        })
        .map_err(|_| anyhow!("{what} is not a time: {text:?}"))
}

/// A negative limit means no limit to SQLite, as it did to the queries the
/// SeaORM ones replaced.
pub(crate) fn row_limit(limit: i64) -> Option<u64> {
    u64::try_from(limit).ok()
}
