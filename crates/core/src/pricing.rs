//! Prices that depend on when a request was made.
//!
//! A provider can charge more for a model at busy hours. OpenCode Go publishes
//! that as `multipliers` on a model's cost: a factor, the UTC weekdays it
//! applies on, and one or more windows of the day. A harness that prices from
//! a flat table misses it, so the server applies it from each message's own
//! timestamp.

use serde_json::Value;

/// Hours when a model costs `factor` times its list price.
#[derive(Debug, Clone, PartialEq)]
pub struct Peak {
    /// Which UTC weekdays, Sunday first.
    days: [bool; 7],
    /// Windows of the day in minutes from 00:00 UTC, start included and end
    /// not. Empty means the whole day.
    windows: Vec<(u16, u16)>,
    factor: f64,
}

const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// `"06:30"` as minutes from midnight.
fn minutes(text: &str) -> Option<u16> {
    let (hours, mins) = text.split_once(':')?;
    let (hours, mins): (u16, u16) = (hours.parse().ok()?, mins.parse().ok()?);
    (hours <= 24 && mins < 60).then_some(hours * 60 + mins)
}

/// One window from a list of `utc_hours` bounds: `gte` opens it, `lt` closes it.
fn window(bounds: &[Value]) -> Option<(u16, u16)> {
    let mut start = 0;
    let mut end = 24 * 60;
    for bound in bounds {
        let hours = bound.as_object()?;
        // A condition on anything else is one this reader does not know.
        if hours.len() != 1 {
            return None;
        }
        let hours = hours.get("utc_hours")?.as_object()?;
        for (comparison, value) in hours {
            let at = minutes(value.as_str()?)?;
            match comparison.as_str() {
                "gte" => start = at,
                "lt" => end = at,
                _ => return None,
            }
        }
    }
    (start < end).then_some((start, end))
}

impl Peak {
    /// One entry of `multipliers`. `None` for a shape this reader does not
    /// know: an unknown condition is left out rather than guessed at, so a
    /// price is never raised on a misreading.
    fn parse(entry: &Value) -> Option<Peak> {
        let factor = entry.get("factor")?.as_f64()?;
        if !factor.is_finite() || factor <= 0.0 {
            return None;
        }
        let when = entry.get("when")?.as_object()?;
        let mut days = [true; 7];
        let mut windows = Vec::new();
        for (key, value) in when {
            match key.as_str() {
                "utc_days" => {
                    let named = value.get("in")?.as_array()?;
                    days = [false; 7];
                    for day in named {
                        let index = DAYS.iter().position(|known| Some(*known) == day.as_str())?;
                        days[index] = true;
                    }
                }
                // Any of these windows.
                "any" => {
                    for alternative in value.as_array()? {
                        let bounds = alternative.get("all")?.as_array()?;
                        windows.push(window(bounds)?);
                    }
                }
                // One window.
                "all" => windows.push(window(value.as_array()?)?),
                _ => return None,
            }
        }
        Some(Peak {
            days,
            windows,
            factor,
        })
    }

    fn applies(&self, unix_millis: i64) -> bool {
        let seconds = unix_millis.div_euclid(1000);
        let day = seconds.div_euclid(86_400);
        // 1970-01-01 was a Thursday.
        let weekday = (day + 4).rem_euclid(7) as usize;
        let minute = (seconds.rem_euclid(86_400) / 60) as u16;
        self.days[weekday]
            && (self.windows.is_empty()
                || self
                    .windows
                    .iter()
                    .any(|(start, end)| (*start..*end).contains(&minute)))
    }
}

/// The peak hours in a model's published `cost`, from its `multipliers`.
pub fn peaks(cost: &Value) -> Vec<Peak> {
    cost.get("multipliers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Peak::parse)
        .collect()
}

/// What a request at `unix_millis` costs relative to list price: 1 outside
/// every peak, the product of the factors of the peaks it falls in otherwise.
pub fn factor_at(peaks: &[Peak], unix_millis: i64) -> f64 {
    peaks
        .iter()
        .filter(|peak| peak.applies(unix_millis))
        .map(|peak| peak.factor)
        .product()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// DeepSeek V4.1 Flash on OpenCode Go, as published on 2026-11-28.
    fn deepseek() -> Value {
        json!({
            "text": { "input": { "price": 0.15, "cache": { "read": 0.003 } }, "output": { "price": 0.6 } },
            "multipliers": [{
                "when": {
                    "utc_days": { "in": ["mon", "tue", "wed", "thu", "fri"] },
                    "any": [
                        { "all": [{ "utc_hours": { "gte": "01:00" } }, { "utc_hours": { "lt": "04:00" } }] },
                        { "all": [{ "utc_hours": { "gte": "06:00" } }, { "utc_hours": { "lt": "10:00" } }] }
                    ]
                },
                "factor": 2
            }]
        })
    }

    /// Milliseconds since the epoch for a UTC time in November 2026.
    fn november(day: i64, hour: i64, minute: i64) -> i64 {
        // 2026-11-01T00:00:00Z.
        const NOVEMBER_FIRST: i64 = 1_793_491_200;
        (NOVEMBER_FIRST + (day - 1) * 86_400 + hour * 3600 + minute * 60) * 1000
    }

    #[test]
    fn a_weekday_inside_a_window_costs_double() {
        let peaks = peaks(&deepseek());
        assert_eq!(peaks.len(), 1);
        // Friday 20 November 2026.
        assert_eq!(factor_at(&peaks, november(20, 7, 15)), 2.0);
        assert_eq!(factor_at(&peaks, november(20, 1, 0)), 2.0);
        assert_eq!(factor_at(&peaks, november(20, 9, 59)), 2.0);
    }

    #[test]
    fn outside_the_windows_and_at_the_weekend_it_is_list_price() {
        let peaks = peaks(&deepseek());
        // The same Friday, between and after the windows.
        assert_eq!(factor_at(&peaks, november(20, 0, 59)), 1.0);
        assert_eq!(factor_at(&peaks, november(20, 4, 0)), 1.0);
        assert_eq!(factor_at(&peaks, november(20, 10, 0)), 1.0);
        assert_eq!(factor_at(&peaks, november(20, 15, 0)), 1.0);
        // Saturday 28 and Sunday 22 November, inside what would be a window.
        assert_eq!(factor_at(&peaks, november(28, 7, 15)), 1.0);
        assert_eq!(factor_at(&peaks, november(22, 2, 0)), 1.0);
    }

    #[test]
    fn a_model_with_no_multipliers_is_always_list_price() {
        let qwen = json!({ "text": { "input": { "price": 0.15 }, "output": { "price": 0.47 } } });
        assert_eq!(peaks(&qwen), Vec::new());
        assert_eq!(factor_at(&[], november(20, 7, 15)), 1.0);
    }

    #[test]
    fn a_condition_this_reader_does_not_know_raises_nothing() {
        for when in [
            json!({ "region": { "in": ["eu"] } }),
            json!({ "utc_days": { "in": ["someday"] } }),
            json!({ "any": [{ "all": [{ "utc_hours": { "between": "01:00" } }] }] }),
            json!({ "any": [{ "all": [{ "utc_hours": { "gte": "01:00" }, "tier": "pro" }] }] }),
        ] {
            let cost = json!({ "multipliers": [{ "when": when, "factor": 3 }] });
            assert_eq!(peaks(&cost), Vec::new(), "{cost}");
        }
        // A factor that is not a positive number is not a price either.
        let cost = json!({ "multipliers": [{ "when": {}, "factor": -1 }] });
        assert_eq!(peaks(&cost), Vec::new());
    }

    #[test]
    fn days_alone_cover_the_whole_day() {
        let cost = json!({ "multipliers": [{ "when": { "utc_days": { "in": ["sat"] } }, "factor": 0.5 }] });
        let peaks = peaks(&cost);
        assert_eq!(factor_at(&peaks, november(28, 0, 0)), 0.5);
        assert_eq!(factor_at(&peaks, november(28, 23, 59)), 0.5);
        assert_eq!(factor_at(&peaks, november(27, 12, 0)), 1.0);
    }
}
