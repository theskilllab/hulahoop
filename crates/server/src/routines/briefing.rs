//! The text a routine firing hands Lumi, and the title of its report. Pure:
//! no database.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

/// What a firing's message is made of.
pub struct Briefing<'a> {
    pub name: &'a str,
    /// The schedule as a person reads it (`Schedule::told`).
    pub schedule: &'a str,
    /// The name of the person the routine acts for.
    pub person: &'a str,
    pub now: DateTime<Utc>,
    pub zone: Tz,
    pub prompt: &'a str,
    /// The earlier reports as `(title, body)`, oldest first.
    pub earlier: &'a [(String, String)],
}

/// The report's title: the routine's name and the day in `zone`.
pub fn report_title(_name: &str, _now: DateTime<Utc>, _zone: Tz) -> String {
    todo!("report_title is not built yet")
}

/// The message Lumi is given when the routine fires.
pub fn firing_message(_briefing: &Briefing) -> String {
    todo!("firing_message is not built yet")
}
