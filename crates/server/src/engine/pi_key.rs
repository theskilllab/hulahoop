//! The refusal a Pi launch gets when no connected connector serves its model.
//! Pi has no login of its own, so a run without one would only fail later,
//! inside the harness, with a message that names nothing a person can add.

use super::{Engine, RunCompletion};
use crate::connectors::{for_pi_provider, pi_provider_of, ENTRIES};
use crate::model::Run;
use anyhow::Result;
use serde_json::json;
use uuid::Uuid;

/// Why a Pi launch cannot start: no connected connector serves its model.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{}", self.message())]
pub struct MissingProviderKey {
    /// The model the agent asked for; empty when it named none.
    pub model: String,
}

impl MissingProviderKey {
    /// The sentence a person reads on the failed run: which connector to add.
    pub fn message(&self) -> String {
        let model = &self.model;
        let serving = pi_provider_of(model)
            .map(for_pi_provider)
            .unwrap_or_default();
        if serving.is_empty() {
            let all: Vec<&str> = ENTRIES
                .iter()
                .filter(|entry| entry.pi_provider.is_some())
                .map(|entry| entry.name)
                .collect();
            return format!(
                "Pi cannot run {model}: no connector serves its provider. Pick a model served by {}, or connect one in Connectors.",
                listed(&all)
            );
        }
        let names: Vec<&str> = serving.iter().map(|entry| entry.name).collect();
        format!(
            "Pi cannot run {model}: no {} is connected. Connect one in Connectors, then start the run again.",
            names.join(" or ")
        )
    }
}

/// `a`, `a or b`, `a, b or c`.
fn listed(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    }
}

impl Engine {
    /// Fail a claimed run that was never handed to a runner. It goes through
    /// the same path as a run that failed while working, so its task, comment
    /// and metrics follow the usual rules.
    pub(crate) async fn fail_before_start(&self, run_id: Uuid, reason: &str) -> Result<Run> {
        let completion: RunCompletion =
            serde_json::from_value(json!({ "status": "failed", "error": reason }))?;
        self.complete_run(run_id, completion).await
    }
}
