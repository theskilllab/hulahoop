//! One more try for a turn its harness cut off.
//!
//! A harness that quits on an error (a refused request, a dropped connection)
//! ends the run, and a new run starts the turn from nothing: the conversation
//! is gone and so are the edits nobody handed over. Started once more in the
//! same session, the turn keeps both and usually simply finishes.
//!
//! A harness that ended on an expired sign-in gets a try of its own besides:
//! another run may have refreshed the sign-in and cancelled the one this
//! harness read, and a new process reads the current one the login watcher
//! put in the home.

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

/// Which further tries a turn has used: each kind at most once.
#[derive(Default)]
struct Tries {
    general: bool,
    sign_in: bool,
}

impl Tries {
    /// Takes the try that fits how the last pass ended, or `None` when it is
    /// used up. An expired session takes its own try first, so a turn that
    /// was also refused once still has one.
    fn take(&mut self, outcome: &Outcome, signs_in: bool) -> Option<bool> {
        if outcome.session_expired && signs_in && !self.sign_in {
            self.sign_in = true;
            return Some(true);
        }
        if !self.general {
            self.general = true;
            return Some(false);
        }
        None
    }
}

impl Executor {
    /// Starts a turn once more, in the same harness session, when its harness
    /// quit by itself with an error; once more again when it quit on an
    /// expired sign-in, after a sync puts the current one in its home.
    ///
    /// A run the runner or the server stopped (for time, memory, disk, its
    /// output, or by a person) is not tried again: nothing about a second try
    /// would end differently. The last try's ending is the turn's ending, and
    /// each try's output follows the one before.
    pub(super) async fn try_again_if_cut_off(
        &self,
        run_id: &str,
        watch: &RunWatch,
        outcome: &mut Outcome,
        pass: &ReminderPass<'_>,
    ) {
        let mut tries = Tries::default();
        while outcome.quit && !watch.is_stopped() {
            let Some(sign_in) = tries.take(outcome, pass.login_sync.is_some()) else {
                return;
            };
            time::sleep(PAUSE).await;
            if sign_in {
                if let Some(login_sync) = pass.login_sync {
                    login_sync.now().await;
                }
            }
            if !self.start_again(run_id, watch, outcome, pass).await {
                return;
            }
        }
    }

    /// One more pass in the turn's session. Returns whether it ran.
    async fn start_again(
        &self,
        run_id: &str,
        watch: &RunWatch,
        outcome: &mut Outcome,
        pass: &ReminderPass<'_>,
    ) -> bool {
        let used = pass.started.elapsed().saturating_sub(outcome.waited);
        let minutes = pass.wall_clock_minutes - (used.as_secs() / 60) as i64;
        if minutes < LEAST_MINUTES || watch.is_stopped() {
            return false;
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
                return false;
            }
        };
        tracing::info!(run_id, error = ?outcome.error, "the harness quit; starting the turn once more in its session");
        let again = self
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
        match again {
            Ok(again) => {
                let mut lines = mem::take(&mut outcome.lines);
                lines.extend(again.lines);
                *outcome = Outcome {
                    lines,
                    tried_again: true,
                    waited: outcome.waited + again.waited,
                    ..again
                };
                true
            }
            Err(error) => {
                tracing::warn!(%error, run_id, "the second try could not run");
                false
            }
        }
    }
}
