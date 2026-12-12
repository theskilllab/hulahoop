//! Asks a real decision model how eight closing messages ended (the five of
//! 2026-12-10, a plain question, HUL-223's planning turn and a plan that was
//! not written), each with what its turn was for and produced, and checks
//! each against the stop rule. No agent
//! run holds a decision key, so this is ignored by default; a person runs it:
//!
//! ```sh
//! HULAHOOP_DECISION_LIVE_KEY=… cargo test -p hulahoop-server --test turn_wording_live -- --ignored --nocapture
//! ```
//!
//! `HULAHOOP_DECISION_LIVE_MODEL` names another model than the default. The
//! model is reached through OpenRouter.

use hulahoop_server::decision::{self, Model, Reading, Source, TurnFacts};
use std::env;
use std::time::Duration;
use turn_endings::{Case, CASES};

#[path = "fixtures/turn_endings.rs"]
mod turn_endings;

/// A closing message is read longer here than in a turn: the trial waits for
/// an answer rather than going on without one.
const LIVE_TIMEOUT: Duration = Duration::from_secs(60);

fn live_model() -> Model {
    let key = env::var("HULAHOOP_DECISION_LIVE_KEY")
        .expect("set HULAHOOP_DECISION_LIVE_KEY to an OpenRouter key");
    let model = env::var("HULAHOOP_DECISION_LIVE_MODEL")
        .unwrap_or_else(|_| decision::DEFAULT_MODEL.to_string());
    Model {
        source: Source::OpenRouter,
        base: decision::api_base(),
        key,
        model,
        timeout: LIVE_TIMEOUT,
        input_price: None,
    }
}

fn facts(case: &Case) -> TurnFacts {
    TurnFacts {
        purpose: case.purpose.map(str::to_string),
        changed_files: case.changed_files,
        plan: case.plan,
        no_repository: false,
    }
}

fn shown(reading: Option<&Reading>) -> String {
    reading.map_or("no answer".to_string(), |reading| {
        format!("{} {:.2}", reading.answer, reading.probability)
    })
}

#[tokio::test]
#[ignore = "calls a real decision model; needs HULAHOOP_DECISION_LIVE_KEY"]
async fn the_real_model_stops_only_the_turns_that_must_wait() {
    let model = live_model();
    let mut wrong = Vec::new();
    for case in &CASES {
        let name = case.name;
        let asked = model
            .ask(case.message, decision::turn_questions(&facts(case)))
            .await
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        let ending = asked.answers.get("ending");
        let needs = asked.answers.get("needs_person");
        let stop = decision::reads_as_stop(ending, needs);
        let verdict = match stop {
            Some((kind, probability)) => format!("stop on {kind} ({probability:.2})"),
            None => "go on".to_string(),
        };
        println!(
            "{name}: ending {}; needs {}; {verdict}",
            shown(ending),
            shown(needs)
        );
        if stop.is_some() != case.must_stop {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "read wrongly: {wrong:?}");
}
