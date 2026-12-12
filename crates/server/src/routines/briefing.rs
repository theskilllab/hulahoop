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

/// How much of each earlier report rides in the message.
const EARLIER_REPORT_CHARS: usize = 3000;

/// The report's title: the routine's name and the day in `zone`.
pub fn report_title(name: &str, now: DateTime<Utc>, zone: Tz) -> String {
    format!("{name} · {}", now.with_timezone(&zone).format("%-d %b"))
}

/// The message Lumi is given when the routine fires.
pub fn firing_message(briefing: &Briefing) -> String {
    let local = briefing.now.with_timezone(&briefing.zone);
    let mut message = format!(
        "This is a routine firing, not a conversation: nobody is here to answer.\n\
         Routine \"{}\" ({}), asked for by {}. It is {} in {}.\n\n\
         ## What was asked\n\n{}\n",
        briefing.name,
        briefing.schedule,
        briefing.person,
        local.format("%Y-%m-%d %H:%M"),
        briefing.zone.name(),
        briefing.prompt,
    );
    if !briefing.earlier.is_empty() {
        message.push_str("\n## Earlier reports of this routine, oldest first\n");
        for (title, body) in briefing.earlier {
            let cut: String = body.chars().take(EARLIER_REPORT_CHARS).collect();
            message.push_str(&format!("\n### {title}\n\n{cut}\n"));
        }
    }
    message
}
