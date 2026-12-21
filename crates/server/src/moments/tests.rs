//! The token a moment is written as: the app's regex reads exactly this.

use super::moment;
use chrono::{DateTime, Utc};

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn a_moment_is_its_utc_instant_to_the_second_in_braces() {
    assert_eq!(
        moment(instant("2026-12-21T14:32:07.5Z")),
        "{at:2026-12-21T14:32:07Z}"
    );
}

#[test]
fn a_moment_in_another_zone_is_written_in_utc() {
    assert_eq!(
        moment(instant("2026-12-22T00:10:00+07:00")),
        "{at:2026-12-21T17:10:00Z}"
    );
}
