//! The decision model's pick of shared notes: one yes-or-no question per
//! candidate, in one request. Any failure is a fallback, never an error, so a
//! question to Lumi never waits on the model's mistakes.

use std::cmp::Ordering;
use std::time::Instant;

use hulahoop_core::memory::one_line;

use super::{Pick, FIRST_LINE_CHARS, PICK_TIMEOUT, SHARED_MAX};
use crate::decision::{self, Asked, Model};
use crate::services::memories::LumiNote;

/// How much of the question the model is shown. It decides on the question,
/// not on the task around it, which keeps one request near 3,500 tokens.
const STATE_CHARS: usize = 4_000;

/// What the pick gave.
pub(super) struct Picked {
    /// Positions in the candidates, most probable first, at most
    /// [`SHARED_MAX`]; `None` when the pick failed and the search decides.
    pub chosen: Option<Vec<usize>>,
    /// How many candidates the model said yes to.
    pub yes: usize,
    pub pick: Pick,
}

/// What the model reads: the question, and what the person was looking at
/// when one is given, cut to its first [`STATE_CHARS`] characters.
pub(crate) fn state(question: &str, context: Option<&str>) -> String {
    let text = match context {
        Some(context) => format!("{question}\n\nLooking at: {context}"),
        None => question.to_string(),
    };
    text.chars().take(STATE_CHARS).collect()
}

/// A candidate as the model is asked about it: kind, title and first line.
fn asked_about(note: &LumiNote) -> (String, String, String) {
    let first_line = one_line(&note.body)
        .chars()
        .take(FIRST_LINE_CHARS)
        .collect();
    (note.kind.clone(), note.title.clone(), first_line)
}

/// Asks `model` which `candidates` would inform an answer to `state`.
pub(super) async fn pick(mut model: Model, state: &str, candidates: &[LumiNote]) -> Picked {
    model.timeout = model.timeout.min(PICK_TIMEOUT);
    let questions =
        decision::note_questions(&candidates.iter().map(asked_about).collect::<Vec<_>>());
    let started = Instant::now();
    let failed = |error: String| Picked {
        chosen: None,
        yes: 0,
        pick: Pick {
            model: model.model.clone(),
            latency_ms: started.elapsed().as_millis() as i64,
            cost_usd: None,
            error: Some(error),
        },
    };
    let asked = match model.ask(state, questions).await {
        Ok(asked) => asked,
        Err(error) => return failed(format!("{error:#}")),
    };
    if !(0..candidates.len()).any(|at| asked.answers.contains_key(&key(at))) {
        return failed("the decision model answered none of the questions".into());
    }
    chosen(&asked, candidates.len())
}

fn key(position: usize) -> String {
    format!("n{}", position + 1)
}

/// The yes-answers, most probable first; equal ones keep candidate order.
fn chosen(asked: &Asked, count: usize) -> Picked {
    let mut yes: Vec<(usize, f64)> = (0..count)
        .filter_map(|at| {
            let reading = asked.answers.get(&key(at))?;
            reading.is("yes").then_some((at, reading.probability))
        })
        .collect();
    yes.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    let said_yes = yes.len();
    Picked {
        chosen: Some(yes.into_iter().take(SHARED_MAX).map(|(at, _)| at).collect()),
        yes: said_yes,
        pick: Pick {
            model: asked.model.clone(),
            latency_ms: asked.latency_ms,
            cost_usd: asked.cost_usd,
            error: None,
        },
    }
}
