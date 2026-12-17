//! The first words of a turn a person's comment started: the agent's first
//! text, sent once while the run still runs, which the server shows on the
//! task as the agent's reply to that comment.

use super::super::transcript::Transcript;
use super::super::Executor;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this run still owes its first words: set when the claim asks for
/// them, cleared once they are sent or the first pass is over, so a second
/// try or the reminder pass never sends them.
#[derive(Default)]
pub(in crate::exec) struct FirstWords(AtomicBool);

impl FirstWords {
    /// The claim asked for the run's first words.
    pub(in crate::exec) fn expect(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// True once, when the first words are still owed.
    fn take(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }

    /// The first pass is over: nothing is owed any more.
    pub(in crate::exec) fn forget(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Executor {
    /// Sends the agent's first kept text as the run's `first_words` event,
    /// once, when it is owed. The transcript is fed redacted lines, so the
    /// text is sent as kept. Best-effort, like the output lines.
    pub(super) async fn say_first_words(
        &self,
        run_id: &str,
        first_words: &FirstWords,
        transcript: &Transcript,
    ) {
        let Some(text) = transcript.first_text() else {
            return;
        };
        if !first_words.take() {
            return;
        }
        let _ = self
            .client
            .event(run_id, "first_words", json!({ "text": text }))
            .await;
    }
}
