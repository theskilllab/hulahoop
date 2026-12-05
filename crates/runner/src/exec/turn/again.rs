//! One more try for a turn its harness cut off.
//!
//! A harness that quits on an error (a refused request, a dropped connection)
//! ends the run, and a new run starts the turn from nothing: the conversation
//! is gone and so are the edits nobody handed over. Started once more in the
//! same session, the turn keeps both and usually simply finishes.

use super::*;
use std::mem;

/// How long the runner waits before the second try, for whatever refused the
/// harness to pass.
const PAUSE: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(20)
};

/// A second try with less of the turn's wall clock left than this is not started.
const LEAST_MINUTES: i64 = 1;

impl Executor {
    /// Starts a turn once more, in the same harness session, when its harness
    /// quit by itself with an error.
    ///
    /// A run the runner or the server stopped (for time, memory, disk, its
    /// output, or by a person) is not tried again: nothing about a second try
    /// would end differently. The second try's ending is the turn's ending,
    /// and its output follows the first's.
    pub(super) async fn try_again_if_cut_off(
        &self,
        run_id: &str,
        watch: &RunWatch,
        outcome: &mut Outcome,
        pass: &ReminderPass<'_>,
    ) {
        if !outcome.quit || watch.is_stopped() {
            return;
        }
        time::sleep(PAUSE).await;
        let used = (pass.started.elapsed().as_secs() / 60) as i64;
        let minutes = pass.wall_clock_minutes - used;
        if minutes < LEAST_MINUTES || watch.is_stopped() {
            return;
        }
        let message = adapter::cut_off_message();
        let session = adapter::Session {
            id: run_id,
            home: pass.home,
            pass: adapter::Pass::Again,
        };
        let invocation = match adapter::invocation(
            pass.adapter,
            pass.model,
            pass.prompt_file,
            &message,
            Some(pass.tools),
            Some(&session),
        ) {
            // The first pass already found the program inside the sandbox.
            Ok(invocation) => adapter::Invocation {
                program: pass.first.program.clone(),
                ..invocation
            },
            Err(error) => {
                tracing::warn!(%error, run_id, "could not build the second try");
                return;
            }
        };
        tracing::info!(run_id, error = ?outcome.error, "the harness quit; starting the turn once more in its session");
        let second = self
            .spawn_and_stream(
                run_id,
                pass.workdir,
                pass.artifact_dir,
                &invocation,
                pass.system_prompt,
                &message,
                pass.env,
                minutes,
                pass.live_diff.clone(),
                pass.redactor,
                watch,
                pass.confine,
            )
            .await;
        match second {
            Ok(second) => {
                let mut lines = mem::take(&mut outcome.lines);
                lines.extend(second.lines);
                *outcome = Outcome {
                    lines,
                    tried_again: true,
                    ..second
                };
            }
            Err(error) => tracing::warn!(%error, run_id, "the second try could not run"),
        }
    }
}
