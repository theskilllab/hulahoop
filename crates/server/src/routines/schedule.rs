//! When a routine runs: daily or weekly at a time of day, in the workspace's
//! time zone. Pure: no database.

use anyhow::{anyhow, bail, Result};
use chrono::{
    DateTime, Datelike, Days, Duration, LocalResult, NaiveDateTime, NaiveTime, TimeZone, Utc,
    Weekday,
};
use chrono_tz::Tz;

/// The weekdays as a person writes them, Monday first.
const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Mon),
    ("tuesday", Weekday::Tue),
    ("wednesday", Weekday::Wed),
    ("thursday", Weekday::Thu),
    ("friday", Weekday::Fri),
    ("saturday", Weekday::Sat),
    ("sunday", Weekday::Sun),
];

/// How many minutes past a skipped local time are tried: two days is far
/// more than any clock change.
const MINUTES_TRIED: u32 = 2880;

/// How often a routine runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Every {
    Daily,
    Weekly(Weekday),
}

/// A routine's schedule: how often, and at what local time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub every: Every,
    pub at: NaiveTime,
}

impl Schedule {
    /// From what a person or Lumi wrote. Refuses with the sentences below.
    pub fn parse(every: &str, at: &str, weekday: Option<&str>) -> Result<Self> {
        let weekly = match every.trim().to_lowercase().as_str() {
            "daily" => false,
            "weekly" => true,
            _ => bail!("a routine runs daily or weekly"),
        };
        let at = time_of_day(at.trim())?;
        if !weekly {
            return Ok(Self {
                every: Every::Daily,
                at,
            });
        }
        let written = weekday.map(str::trim).unwrap_or_default();
        if written.is_empty() {
            bail!("a weekly routine needs its weekday");
        }
        let day = WEEKDAYS
            .iter()
            .find(|(name, _)| *name == written.to_lowercase())
            .ok_or_else(|| anyhow!("{written} is not a weekday; write it in full, like monday"))?;
        Ok(Self {
            every: Every::Weekly(day.1),
            at,
        })
    }

    /// From a stored row (`weekday` 1..7).
    pub fn stored(every: &str, at: &str, weekday: Option<i64>) -> Result<Self> {
        let name = weekday
            .and_then(|number| usize::try_from(number - 1).ok())
            .and_then(|index| WEEKDAYS.get(index))
            .map(|(name, _)| *name);
        Self::parse(every, at, name)
    }

    /// The first time strictly after `now` the schedule names, in `zone`.
    pub fn next_after(&self, now: DateTime<Utc>, zone: Tz) -> Result<DateTime<Utc>> {
        let today = now.with_timezone(&zone).date_naive();
        for offset in 0..=8 {
            let date = today + Days::new(offset);
            if matches!(self.every, Every::Weekly(day) if day != date.weekday()) {
                continue;
            }
            let instant = instant_of(date.and_time(self.at), zone)?;
            if instant > now {
                return Ok(instant);
            }
        }
        bail!("no next run found for {}", self.told())
    }

    /// "Daily at 18:00" / "Weekly on Monday at 09:00".
    pub fn told(&self) -> String {
        match self.every {
            Every::Daily => format!("Daily at {}", self.at_text()),
            Every::Weekly(_) => {
                let name = self.weekday_name().unwrap_or_default();
                let (first, rest) = name.split_at(name.len().min(1));
                let day = format!("{}{rest}", first.to_uppercase());
                format!("Weekly on {day} at {}", self.at_text())
            }
        }
    }

    /// "daily" or "weekly".
    pub fn every_name(&self) -> &'static str {
        match self.every {
            Every::Daily => "daily",
            Every::Weekly(_) => "weekly",
        }
    }

    /// "HH:MM", zero-padded.
    pub fn at_text(&self) -> String {
        self.at.format("%H:%M").to_string()
    }

    /// 1 (Monday) to 7, `None` when daily.
    pub fn weekday_number(&self) -> Option<i64> {
        match self.every {
            Every::Daily => None,
            Every::Weekly(day) => Some(i64::from(day.number_from_monday())),
        }
    }

    /// "monday" .. "sunday", `None` when daily.
    pub fn weekday_name(&self) -> Option<&'static str> {
        let number = self.weekday_number()?;
        WEEKDAYS
            .get(usize::try_from(number - 1).ok()?)
            .map(|(name, _)| *name)
    }
}

/// `H:MM` or `HH:MM`, 24-hour.
fn time_of_day(written: &str) -> Result<NaiveTime> {
    let refused =
        || anyhow!("{written} is not a time of day; write it as HH:MM, 24-hour, like 18:00");
    let (hour, minute) = written.split_once(':').ok_or_else(refused)?;
    let digits = |part: &str, lengths: &[usize]| {
        lengths.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !digits(hour, &[1, 2]) || !digits(minute, &[2]) {
        return Err(refused());
    }
    NaiveTime::from_hms_opt(hour.parse()?, minute.parse()?, 0).ok_or_else(refused)
}

/// The instant a local time stands for in `zone`: the earlier of two when the
/// clocks go back, the next minute that exists when they skip it.
fn instant_of(local: NaiveDateTime, zone: Tz) -> Result<DateTime<Utc>> {
    for minutes in 0..=MINUTES_TRIED {
        let tried = local + Duration::minutes(i64::from(minutes));
        match zone.from_local_datetime(&tried) {
            LocalResult::Single(instant) | LocalResult::Ambiguous(instant, _) => {
                return Ok(instant.with_timezone(&Utc))
            }
            LocalResult::None => {}
        }
    }
    bail!("{local} does not exist in {zone}")
}

/// The zone a stored name stands for; `None` or a name this build does not know reads as UTC.
pub fn zone_named(name: Option<&str>) -> Tz {
    name.and_then(|name| name.parse().ok()).unwrap_or(Tz::UTC)
}

/// The zone a person wrote, or the refusal. Trimmed; the stored form is `Tz::name()`.
pub fn zone_given(name: &str) -> Result<Tz> {
    let name = name.trim();
    name.parse().map_err(|_| {
        anyhow!("{name} is not a time zone this server knows; use an IANA name like Asia/Jakarta")
    })
}
