//! Asks a real decision model which of 30 saved notes would inform Lumi's
//! answer to "cut 0.1.6", in one request: the shape `Engine::lumi_notes`
//! sends. No agent run holds a decision key, so this is ignored by default; a
//! person runs it:
//!
//! ```sh
//! HULAHOOP_DECISION_LIVE_KEY=… cargo test -p hulahoop-server --test lumi_notes_live -- --ignored --nocapture
//! ```
//!
//! `HULAHOOP_DECISION_LIVE_MODEL` names another model than the default. The
//! model is reached through OpenRouter. If 30 questions do not come back, the
//! task's plan says to lower `PICK_CANDIDATES` and change nothing else.

use hulahoop_server::decision::{self, Model, Source};
use std::env;
use std::time::Duration;

/// A live request is given longer than a question's 4 seconds: the trial
/// waits for an answer rather than going on without one.
const LIVE_TIMEOUT: Duration = Duration::from_secs(60);

const QUESTION: &str = "cut 0.1.6";

/// The one note the question needs, though it shares no word with it.
const NEEDED: &str = "Reza reviews release notes before every tag";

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

/// 30 candidates as `(kind, title, first line)`: the needed note and 29 that
/// have nothing to do with releases.
fn candidates() -> Vec<(String, String, String)> {
    let mut all = vec![(
        "preference".to_string(),
        NEEDED.to_string(),
        "Ask him in the release thread and wait for his yes before tagging.".to_string(),
    )];
    let others = [
        "Lunch is at noon",
        "The office plants are watered on Fridays",
        "Rosa answers on a phone",
        "The billing service owns invoices",
        "Dark mode is the default",
        "Use British spelling in docs",
        "The design team meets on Tuesdays",
        "Screenshots go in the assets folder",
        "Bo is on leave in March",
        "The staging database is reset nightly",
        "Error messages say what to do next",
        "Tasks are written as outcomes",
        "The coffee machine is on floor two",
        "Support tickets are answered within a day",
        "The logo is never stretched",
        "Payments use the sandbox in tests",
        "Interviews are on Thursdays",
        "The wiki is read-only",
        "Fonts come from the design tokens",
        "Onboarding takes a week",
        "The printer needs a badge",
        "Charts use the neutral palette",
        "Meeting notes go in the shared drive",
        "Holidays are booked a month ahead",
        "The mobile app ships through TestFlight",
        "Accessibility checks run on every screen",
        "Invoices are sent on the first Monday",
        "The team retro is fortnightly",
        "Parking is by the north gate",
    ];
    for title in others {
        all.push(("fact".to_string(), title.to_string(), format!("{title}.")));
    }
    assert_eq!(all.len(), 30);
    all
}

#[tokio::test]
#[ignore = "calls a real decision model; needs HULAHOOP_DECISION_LIVE_KEY"]
async fn the_real_model_answers_thirty_note_questions_in_one_request() {
    let model = live_model();
    let candidates = candidates();
    let questions = decision::note_questions(&candidates);
    assert_eq!(questions.as_object().unwrap().len(), 30);
    let asked = model
        .ask(QUESTION, questions)
        .await
        .unwrap_or_else(|error| panic!("the request failed: {error:#}"));
    let mut yes = Vec::new();
    for (at, (_, title, _)) in candidates.iter().enumerate() {
        let key = format!("n{}", at + 1);
        if let Some(reading) = asked.answers.get(&key) {
            if reading.is("yes") {
                yes.push(format!("{key} {title} ({:.2})", reading.probability));
            }
        }
    }
    println!(
        "model {}, {} ms, cost {:?}; yes: {yes:#?}",
        asked.model, asked.latency_ms, asked.cost_usd
    );
    assert_eq!(asked.answers.len(), 30, "every question came back");
    assert!(
        yes.iter().any(|line| line.contains(NEEDED)),
        "the needed note is a yes"
    );
}
