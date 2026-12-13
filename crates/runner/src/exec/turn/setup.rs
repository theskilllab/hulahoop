//! What a failed setup command means for the turn.
//!
//! An agent can repair only what is in the tree. Where the tree has
//! conflicts or holds the task's own work, the failure may be the work's
//! doing and the agent is the one who can fix it, so it starts and is told.
//! A tree identical to the base holds nothing of the task's, and a missing
//! program or a setup that ran out of time is the machine's or the
//! repository's problem: there the run ends before the agent.

use super::super::commands::{InTree, SetupFailure};
use super::*;
use tokio::sync;

/// What the turn knows when it settles its setup command's result.
pub(super) struct SetupTurn<'a> {
    pub run_id: &'a str,
    pub spec: &'a Value,
    pub watch: &'a RunWatch,
    /// The recorded setup command.
    pub command: &'a str,
    /// The files the carry left in conflict.
    pub conflicts: &'a [String],
    pub checkout: &'a Path,
    pub vcs: &'a Vcs,
    /// What the task's work is measured from when the spec names no
    /// landing bookmark: the turn's start revision.
    pub start: &'a str,
    pub mirror: &'a Vcs,
    pub mirror_turn: &'a sync::Mutex<()>,
    pub scaffold: &'a mut Option<String>,
}

/// Whether the agent starts after setup failed as `failure`: only when a
/// change to the tree could make it pass, and the tree holds something of
/// the task's that could have broken it.
pub(super) fn agent_starts(failure: &SetupFailure, conflicts: &[String], holds_work: bool) -> bool {
    failure.repairable && (!conflicts.is_empty() || holds_work)
}

/// What the agent is told when it starts after setup failed.
pub(super) fn setup_note(command: &str, failure: &SetupFailure, conflicts: &[String]) -> String {
    let next = if conflicts.is_empty() {
        "The task's own changes may have broken it: find what did and fix it, then run the setup command yourself."
    } else {
        "Resolve the conflicts above first, then run the setup command yourself."
    };
    format!(
        "\n\nBefore this turn the loop ran the repository's setup command, `{command}`, and it did not pass:\n\n{}\n\n{next} If it still fails for a reason outside the task's work, end the turn with `ask_question`.",
        failure.reason
    )
}

/// What the run's log says when the agent starts after setup failed.
const STARTS_ANYWAY: &str = "The setup command failed; the agent starts anyway, since the checkout holds conflicts or the task's work it may fix.";

impl Executor {
    /// Runs the setup command and settles its result: the note for the
    /// agent's message when the agent starts (empty when setup passed), or
    /// `None` when the run has ended and been reported.
    pub(super) async fn run_setup(
        &self,
        in_tree: &InTree<'_>,
        turn: SetupTurn<'_>,
    ) -> Result<Option<String>> {
        if turn.command.trim().is_empty() {
            return Ok(Some(String::new()));
        }
        // Measured before setup runs, so what setup writes into the tree is
        // not taken for the task's work.
        let holds_work = turn.conflicts.is_empty() && holds_work(&turn).await;
        let failure = in_tree.setup(turn.command)?;
        turn.watch.go_on()?;
        let Some(failure) = failure else {
            return Ok(Some(String::new()));
        };
        if agent_starts(&failure, turn.conflicts, holds_work) {
            self.client
                .event(turn.run_id, "stderr", json!({ "line": STARTS_ANYWAY }))
                .await
                .ok();
            return Ok(Some(setup_note(turn.command, &failure, turn.conflicts)));
        }
        // The scaffolding goes before the server hears, since it starts the
        // task's next turn at once.
        if let Some(merge) = turn.scaffold.take() {
            let _turn = turn.mirror_turn.lock().await;
            let _ = turn.mirror.abandon(&merge);
        }
        self.post_completion(
            turn.run_id,
            turn.watch
                .meter
                .attach(ended_before_agent(StopKind::Setup, &failure.reason)),
        )
        .await?;
        Ok(None)
    }
}

/// Whether the checkout differs from where the task lands: the newest
/// landing bookmark, else the turn's start. An error while asking counts as
/// no work.
async fn holds_work(turn: &SetupTurn<'_>) -> bool {
    let _turn = turn.mirror_turn.lock().await;
    let landing = turn.spec["repo_base_bookmark"]
        .as_str()
        .filter(|bookmark| !bookmark.is_empty())
        .and_then(|bookmark| turn.vcs.newest_base(bookmark))
        .unwrap_or_else(|| turn.start.to_string());
    turn.vcs
        .changed_paths(turn.checkout, &landing)
        .is_ok_and(|paths| !paths.is_empty())
}

#[cfg(test)]
mod tests;
