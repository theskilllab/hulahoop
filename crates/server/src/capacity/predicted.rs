//! The needs one claim predicts, kept so a long queue reads each history once
//! and the claim loop and the count of running light turns agree.

use super::{default_need, Need};
use crate::engine::Engine;
use crate::model::Run;
use std::collections::HashMap;
use uuid::Uuid;

/// The needs predicted during one claim, by repository, agent and whether
/// the task's checkout exists.
pub(super) type Predicted = HashMap<(Option<Uuid>, Uuid, bool), Need>;

impl Engine {
    /// The need predicted for `run`, read from `cache` or predicted and
    /// kept there; the defaults when its history cannot be read.
    pub(super) async fn need_of(&self, run: &Run, cache: &mut Predicted) -> Need {
        let later_turn = match self.checkout_exists(run).await {
            Ok(exists) => exists,
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "could not tell whether a run's checkout exists");
                false
            }
        };
        // Runs of one repository by one agent at the same stage of their task
        // are predicted alike.
        let key = (run.repo_id, run.agent_id, later_turn);
        if let Some(need) = cache.get(&key) {
            return *need;
        }
        let need = match self
            .predict_for(run.repo_id, run.agent_id, later_turn)
            .await
        {
            Ok(need) => need,
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "could not predict a run's need; assuming the defaults");
                default_need(run.repo_id.is_none(), later_turn)
            }
        };
        cache.insert(key, need);
        need
    }
}
