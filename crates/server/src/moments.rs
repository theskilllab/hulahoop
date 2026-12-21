//! How a moment is written into a sentence a person reads.
//!
//! A sentence a person reads never holds a clock time: it holds the moment
//! as a token, and the app words it in the clock of the device showing it
//! (`apps/desktop/src/moments.ts`). Stored text then reads right on any
//! device, in any zone. Agents and Lumi read the token as a UTC instant.

use chrono::{DateTime, SecondsFormat, Utc};

/// The moment `at` as a token for a sentence a person reads:
/// `{at:2026-12-21T14:32:00Z}`, UTC to the second. The app's pattern reads
/// exactly this form, so write every such moment with this function.
pub(crate) fn moment(at: DateTime<Utc>) -> String {
    format!("{{at:{}}}", at.to_rfc3339_opts(SecondsFormat::Secs, true))
}

#[cfg(test)]
mod tests;
