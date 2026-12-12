//! The schedule maths: what a person writes, and when it next runs.

use crate::routines::schedule::{zone_given, zone_named, Every, Schedule};
use chrono::{DateTime, Utc, Weekday};
use chrono_tz::Tz;

/// Each row is `every at weekday zone now expected`, `-` for no weekday.
fn check(rows: &str) {
    for row in rows.lines().map(str::trim).filter(|row| !row.is_empty()) {
        let [every, at, weekday, zone, now, expected] = row
            .split_whitespace()
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let weekday = Some(weekday).filter(|day| *day != "-");
        let schedule = Schedule::parse(every, at, weekday).unwrap();
        let now: DateTime<Utc> = now.parse().unwrap();
        let next = schedule.next_after(now, zone.parse().unwrap()).unwrap();
        assert_eq!(next, expected.parse::<DateTime<Utc>>().unwrap(), "{row}");
    }
}

/// Daily: before the time today gives today; at exactly the time, or after
/// it, gives tomorrow, because the next run is strictly after `now`.
#[test]
fn a_daily_schedule_runs_today_until_its_time_and_tomorrow_from_it() {
    check(
        "daily 18:00 - UTC 2026-12-14T10:00:00Z 2026-12-14T18:00:00Z
         daily 18:00 - UTC 2026-12-14T18:00:00Z 2026-12-15T18:00:00Z
         daily 18:00 - UTC 2026-12-14T20:00:00Z 2026-12-15T18:00:00Z
         daily 00:00 - UTC 2026-12-31T23:59:59Z 2027-01-01T00:00:00Z",
    );
}

/// Weekly: the same three cases a week apart, and a `now` on another
/// weekday gives the coming one. 14 December 2026 is a Monday.
#[test]
fn a_weekly_schedule_runs_on_its_weekday_this_week_or_next() {
    check(
        "weekly 09:00 monday UTC 2026-12-14T08:00:00Z 2026-12-14T09:00:00Z
         weekly 09:00 monday UTC 2026-12-14T09:00:00Z 2026-12-21T09:00:00Z
         weekly 09:00 monday UTC 2026-12-14T10:00:00Z 2026-12-21T09:00:00Z
         weekly 09:00 monday UTC 2026-12-17T12:00:00Z 2026-12-21T09:00:00Z
         weekly 09:00 sunday UTC 2026-12-14T09:00:00Z 2026-12-20T09:00:00Z",
    );
}

/// East and west of UTC the local date differs from the UTC date, and the
/// local one decides: in Jakarta (UTC+7) 20:00 UTC on Monday is already
/// Tuesday; in Los Angeles (UTC-8 in December) 03:00 UTC on Tuesday is
/// still Monday.
#[test]
fn the_local_date_decides_east_and_west_of_utc() {
    check(
        "daily 06:00 - Asia/Jakarta 2026-12-14T20:00:00Z 2026-12-14T23:00:00Z
         weekly 06:00 tuesday Asia/Jakarta 2026-12-14T20:00:00Z 2026-12-14T23:00:00Z
         weekly 06:00 monday Asia/Jakarta 2026-12-14T20:00:00Z 2026-12-20T23:00:00Z
         daily 22:00 - America/Los_Angeles 2026-12-15T03:00:00Z 2026-12-15T06:00:00Z
         weekly 22:00 monday America/Los_Angeles 2026-12-15T03:00:00Z 2026-12-15T06:00:00Z
         weekly 22:00 tuesday America/Los_Angeles 2026-12-15T03:00:00Z 2026-12-16T06:00:00Z",
    );
}

/// On 29 March 2026 Berlin's clocks jump from 02:00 to 03:00, so 02:30 does
/// not exist: the routine runs at the next minute that does, 03:00 local
/// (01:00 UTC), and is not skipped for the day.
#[test]
fn a_time_the_clocks_skip_runs_at_the_next_minute_that_exists() {
    check(
        "daily 02:30 - Europe/Berlin 2026-03-28T23:00:00Z 2026-03-29T01:00:00Z
         daily 02:30 - Europe/Berlin 2026-03-29T01:00:00Z 2026-03-30T00:30:00Z",
    );
}

/// On 25 October 2026 Berlin's clocks go back from 03:00 to 02:00, so 02:30
/// happens twice: the routine runs at the first (00:30 UTC), and the run
/// after that is 26 October, not the second 02:30 (01:30 UTC).
#[test]
fn a_time_that_happens_twice_runs_once_at_the_first() {
    check(
        "daily 02:30 - Europe/Berlin 2026-10-24T22:00:00Z 2026-10-25T00:30:00Z
         daily 02:30 - Europe/Berlin 2026-10-25T00:30:00Z 2026-10-26T01:30:00Z",
    );
}

/// How a schedule is told to a person, for both shapes.
#[test]
fn a_schedule_is_told_in_words() {
    let daily = Schedule::parse("daily", "18:00", None).unwrap();
    assert_eq!(daily.told(), "Daily at 18:00");
    let weekly = Schedule::parse("weekly", "9:05", Some("monday")).unwrap();
    assert_eq!(weekly.told(), "Weekly on Monday at 09:05");
}

/// What is written is trimmed and lower-cased; `9:00` is `09:00`; a daily
/// routine's weekday is dropped without being checked; a stored row reads
/// back as the schedule it was written from.
#[test]
fn parse_reads_what_a_person_writes() {
    let daily = Schedule::parse(" Daily ", " 9:00 ", Some("blursday")).unwrap();
    assert_eq!(daily.every, Every::Daily);
    assert_eq!(
        (daily.every_name(), daily.at_text()),
        ("daily", "09:00".into())
    );
    assert_eq!((daily.weekday_number(), daily.weekday_name()), (None, None));
    assert_eq!(daily, Schedule::stored("daily", "09:00", None).unwrap());

    let weekly = Schedule::parse("WEEKLY", "23:59", Some(" Sunday ")).unwrap();
    assert_eq!(weekly.every, Every::Weekly(Weekday::Sun));
    assert_eq!(
        (weekly.every_name(), weekly.at_text()),
        ("weekly", "23:59".into())
    );
    assert_eq!(
        (weekly.weekday_number(), weekly.weekday_name()),
        (Some(7), Some("sunday"))
    );
    assert_eq!(
        weekly,
        Schedule::stored("weekly", "23:59", Some(7)).unwrap()
    );

    let monday = Schedule::parse("weekly", "0:00", Some("monday")).unwrap();
    assert_eq!(
        (monday.weekday_number(), monday.at_text()),
        (Some(1), "00:00".into())
    );
}

/// Each refusal, with its exact sentence. `every` is checked before `at`,
/// and `at` before the weekday. Each row is `every|at|weekday|sentence`,
/// `-` for no weekday and `@` for the value as written, trimmed.
#[test]
fn parse_refuses_with_its_sentences() {
    let not_a_time = "@ is not a time of day; write it as HH:MM, 24-hour, like 18:00";
    let rows = [
        ("hourly", "25:00", "-", "a routine runs daily or weekly", ""),
        ("", "18:00", "-", "a routine runs daily or weekly", ""),
        ("daily", "25:00", "-", not_a_time, "25:00"),
        ("daily", "18:60", "-", not_a_time, "18:60"),
        ("daily", "18:5", "-", not_a_time, "18:5"),
        ("daily", "1800", "-", not_a_time, "1800"),
        ("daily", "123:00", "-", not_a_time, "123:00"),
        ("weekly", " 6pm ", "blursday", not_a_time, "6pm"),
        (
            "weekly",
            "09:00",
            "-",
            "a weekly routine needs its weekday",
            "",
        ),
        (
            "weekly",
            "09:00",
            "  ",
            "a weekly routine needs its weekday",
            "",
        ),
        (
            "weekly",
            "09:00",
            " Mon ",
            "@ is not a weekday; write it in full, like monday",
            "Mon",
        ),
    ];
    for (every, at, weekday, sentence, written) in rows {
        let weekday = Some(weekday).filter(|day| *day != "-");
        let refused = Schedule::parse(every, at, weekday).unwrap_err();
        assert_eq!(
            refused.to_string(),
            sentence.replace('@', written),
            "{every:?} {at:?}"
        );
    }
}

/// No stored zone, or one this build does not know, reads as UTC; a zone a
/// person writes is trimmed and stored by its name, or refused.
#[test]
fn zones_read_as_utc_when_unknown_and_are_refused_when_written_wrong() {
    assert_eq!(zone_named(None), Tz::UTC);
    assert_eq!(zone_named(Some("Mars/Olympus_Mons")), Tz::UTC);
    assert_eq!(zone_named(Some("Asia/Jakarta")), Tz::Asia__Jakarta);
    assert_eq!(zone_given(" Asia/Jakarta ").unwrap().name(), "Asia/Jakarta");
    assert_eq!(
        zone_given(" Mars/Olympus_Mons ").unwrap_err().to_string(),
        "Mars/Olympus_Mons is not a time zone this server knows; use an IANA name like Asia/Jakarta"
    );
}
