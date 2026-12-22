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
    let cost =
        json!({ "multipliers": [{ "when": { "utc_days": { "in": ["sat"] } }, "factor": 0.5 }] });
    let peaks = peaks(&cost);
    assert_eq!(factor_at(&peaks, november(28, 0, 0)), 0.5);
    assert_eq!(factor_at(&peaks, november(28, 23, 59)), 0.5);
    assert_eq!(factor_at(&peaks, november(27, 12, 0)), 1.0);
}
