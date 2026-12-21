//! How a moment is written into a sentence a person reads.

use chrono::{DateTime, Utc};

/// The moment `at` as a token for a sentence a person reads.
pub(crate) fn moment(at: DateTime<Utc>) -> String {
    let _ = at;
    todo!("write the token the plan fixes: {{at:<RFC 3339, seconds, Z>}}")
}

#[cfg(test)]
mod tests;
