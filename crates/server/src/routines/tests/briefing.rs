//! The firing's message and the report's title, as pure text.

use crate::routines::briefing::{firing_message, report_title, Briefing};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;

const JAKARTA: Tz = Tz::Asia__Jakarta;

/// 20:00 UTC on 10 Dec is 03:00 on 11 Dec in Jakarta.
fn evening() -> DateTime<Utc> {
    "2026-12-10T20:00:00Z".parse().unwrap()
}

fn briefing(earlier: &[(String, String)]) -> String {
    firing_message(&Briefing {
        name: "Daily recap",
        schedule: "every day at 03:00",
        person: "Rosa Park",
        now: evening(),
        zone: JAKARTA,
        prompt: "Sum up what moved on the board.",
        earlier,
    })
}

#[test]
fn the_title_carries_the_day_in_the_workspaces_zone() {
    assert_eq!(
        report_title("Daily recap", evening(), JAKARTA),
        "Daily recap · 11 Dec"
    );
    assert_eq!(
        report_title("Daily recap", evening(), Tz::UTC),
        "Daily recap · 10 Dec"
    );
}

#[test]
fn without_earlier_reports_the_message_ends_with_what_was_asked() {
    assert_eq!(
        briefing(&[]).trim_end(),
        "This is a routine firing, not a conversation: nobody is here to answer.\n\
         Routine \"Daily recap\" (every day at 03:00), asked for by Rosa Park. \
         It is 2026-12-11 03:00 in Asia/Jakarta.\n\
         \n\
         ## What was asked\n\
         \n\
         Sum up what moved on the board."
    );
}

#[test]
fn earlier_reports_come_oldest_first_each_under_its_title() {
    let earlier = [
        (
            "Daily recap · 9 Dec".to_string(),
            "Three tasks moved.".to_string(),
        ),
        (
            "Daily recap · 10 Dec".to_string(),
            "Five tasks moved.".to_string(),
        ),
    ];
    let message = briefing(&earlier);
    let asked = "## What was asked\n\nSum up what moved on the board.\n\n";
    let first = "## Earlier reports of this routine, oldest first\n\n\
                 ### Daily recap · 9 Dec\n\nThree tasks moved.";
    let second = "### Daily recap · 10 Dec\n\nFive tasks moved.";
    let at = |part: &str| {
        message
            .find(part)
            .unwrap_or_else(|| panic!("{part:?} in {message}"))
    };
    assert!(at(asked) < at(first), "{message}");
    assert!(at(first) < at(second), "{message}");
}

#[test]
fn an_earlier_report_is_cut_to_3000_characters() {
    let long = "é".repeat(3000) + "THE CUT PART";
    let message = briefing(&[("Daily recap · 10 Dec".to_string(), long)]);
    assert!(message.contains(&"é".repeat(3000)), "kept whole up to 3000");
    assert!(!message.contains("THE CUT PART"), "{message}");
}
