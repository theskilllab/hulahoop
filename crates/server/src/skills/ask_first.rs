//! The section a turn's next try is given when its previous try was stopped
//! for using more than the memory a turn starts with, without asking for
//! build room.

use crate::engine::Engine;
use crate::model::Run;
use crate::services::RunService;
use anyhow::Result;
use hulahoop_core::StopKind;

/// Tells the agent its previous try was stopped over its allowance, and to
/// ask for build room before anything heavy.
pub const ASK_FIRST: &str = "# Your previous try was stopped\n\nThe previous try of this turn used more than the memory a turn starts with, without asking for build room, and was stopped. Call ask_for_build_room and wait for granted before you build, run tests or start anything else heavy.";

impl Engine {
    /// `prompt` with [`ASK_FIRST`] appended when the task's run before `run`
    /// stopped over its allowance; a retry a person starts is told too.
    pub(crate) async fn told_to_ask_first(&self, prompt: String, run: &Run) -> Result<String> {
        let before = RunService::new(&self.db).stopped_before(run).await?;
        if before != Some(StopKind::OverAllowance) {
            return Ok(prompt);
        }
        Ok(format!("{prompt}\n\n{ASK_FIRST}\n"))
    }
}
