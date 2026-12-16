//! The `prepared` event's payload and the run log's line, from laps given
//! as numbers so nothing sleeps.

use super::*;
use serde_json::json;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The description's example: a repository run with setup and no
/// reference repositories.
fn repository_run() -> Prepared {
    Prepared::from_laps(&[
        (Step::Fetch, ms(2100)),
        (Step::Checkout, ms(800)),
        (Step::Environment, ms(3000)),
        (Step::Setup, ms(7900)),
        (Step::Home, ms(400)),
    ])
}

#[test]
fn the_line_names_each_step_that_ran_in_seconds_with_one_decimal() {
    assert_eq!(
        repository_run().line(),
        "Prepared in 14.2 s: fetch 2.1 s, checkout 0.8 s, environment 3.0 s, setup 7.9 s, home 0.4 s."
    );
}

#[test]
fn a_scratch_run_s_line_names_only_environment_and_home() {
    let scratch = Prepared::from_laps(&[(Step::Environment, ms(3000)), (Step::Home, ms(400))]);
    assert_eq!(
        scratch.line(),
        "Prepared in 3.4 s: environment 3.0 s, home 0.4 s."
    );
}

#[test]
fn the_payload_leaves_out_steps_with_no_lap_and_totals_the_rest() {
    assert_eq!(
        repository_run().payload(),
        json!({
            "ms": { "fetch": 2100, "checkout": 800, "environment": 3000, "setup": 7900, "home": 400 },
            "total_ms": 14200,
        })
    );
}

/// Every step can appear; `ms` is a JSON object, whose key order serde
/// does not keep, so only the order of the log line is pinned.
#[test]
fn the_payload_names_all_six_steps_when_all_ran() {
    let all = Prepared::from_laps(&[
        (Step::Fetch, ms(1)),
        (Step::References, ms(2)),
        (Step::Checkout, ms(3)),
        (Step::Environment, ms(4)),
        (Step::Setup, ms(5)),
        (Step::Home, ms(6)),
    ]);
    assert_eq!(
        all.payload(),
        json!({
            "ms": { "fetch": 1, "references": 2, "checkout": 3, "environment": 4, "setup": 5, "home": 6 },
            "total_ms": 21,
        })
    );
    assert_eq!(
        all.line(),
        "Prepared in 0.0 s: fetch 0.0 s, references 0.0 s, checkout 0.0 s, environment 0.0 s, setup 0.0 s, home 0.0 s."
    );
}
