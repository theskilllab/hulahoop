//! The CI line of a release's commit, as GitHub reports it now. It is shown
//! beside the draft and never stored, and it never blocks publishing.

use super::ReleaseRead;
use crate::engine::Engine;
use crate::pulls::upkeep::github_said;
use crate::pulls::{ci_state, CiState};
use hulahoop_core::checks::is_failing_conclusion;
use serde_json::Value;

/// What the checks on a release's commit say.
#[derive(Debug, Clone)]
pub struct ReleaseCi {
    pub state: CiState,
    /// The first check that failed, when the state is failing.
    pub failed_check: Option<String>,
    /// Why GitHub's answer is missing, when it could not be read.
    pub problem: Option<String>,
}

impl ReleaseCi {
    fn unknown(problem: String) -> Self {
        Self {
            state: CiState::None,
            failed_check: None,
            problem: Some(problem),
        }
    }
}

impl Engine {
    /// Never fails: a read GitHub refuses is `state: None` with `problem`.
    pub async fn release_ci(&self, read: &ReleaseRead) -> ReleaseCi {
        let repo = match Engine::release_repo(&read.repo) {
            Ok(repo) => repo,
            Err(error) => return ReleaseCi::unknown(format!("{error:#}")),
        };
        let commit = &read.release.target_commit;
        let checks = self
            .read_github(&repo, |github| {
                let (owner, name, sha) = (repo.owner.clone(), repo.name.clone(), commit.clone());
                async move {
                    let runs = github.check_runs(&owner, &name, &sha).await?;
                    let combined = github.combined_status(&owner, &name, &sha).await?;
                    Ok((runs, combined))
                }
            })
            .await;
        match checks {
            Ok((runs, combined)) => {
                let state = ci_state(&runs, &combined);
                ReleaseCi {
                    state,
                    failed_check: (state == CiState::Failing)
                        .then(|| failed_check(&runs, &combined))
                        .flatten(),
                    problem: None,
                }
            }
            Err(error) => ReleaseCi::unknown(format!(
                "GitHub would not show the checks: {}",
                github_said(&error)
            )),
        }
    }
}

/// The first failing check run's name, else the first failed commit status's
/// context.
fn failed_check(check_runs: &[Value], combined: &Value) -> Option<String> {
    let run = check_runs.iter().find(|run| {
        run["conclusion"]
            .as_str()
            .is_some_and(is_failing_conclusion)
    });
    if let Some(run) = run {
        return run["name"].as_str().map(str::to_string);
    }
    combined["statuses"]
        .as_array()?
        .iter()
        .find(|status| matches!(status["state"].as_str(), Some("failure" | "error")))
        .and_then(|status| status["context"].as_str())
        .map(str::to_string)
}
