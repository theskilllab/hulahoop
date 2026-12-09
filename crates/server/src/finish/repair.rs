//! Tasks that reached Done before every finish recorded its merge, or by a
//! route that still does not (an agent's handover to Done, a merge from the
//! pull request screen while the task sat elsewhere). Each start asks GitHub
//! once about each of them.

use crate::db;
use crate::engine::Engine;
use crate::github::MergeState;
use crate::services::issues::MissedMerge;
use crate::services::IssueService;
use anyhow::Result;

impl Engine {
    /// Records the merge of every Done task whose pull request merged and
    /// whose merge was never recorded. The repository's base is left alone:
    /// it has moved on since. A task GitHub answered for is not asked about
    /// again; one GitHub could not be asked about is asked at the next start.
    pub async fn repair_missed_merges(&self) -> Result<()> {
        for missed in IssueService::new(&self.db).missed_merges().await? {
            let answer = self
                .pull_merge_state(missed.repo_id, missed.pr_number)
                .await;
            match answer {
                Ok(state) => self.repair_one(&missed, state).await?,
                Err(error) => tracing::warn!(
                    issue = %missed.issue_key,
                    "could not ask GitHub whether pull request #{} merged: {error:#}",
                    missed.pr_number
                ),
            }
        }
        Ok(())
    }

    async fn repair_one(&self, missed: &MissedMerge, state: MergeState) -> Result<()> {
        let issues = IssueService::new(&self.db);
        if !state.merged {
            tracing::info!(issue = %missed.issue_key, "pull request #{} did not merge", missed.pr_number);
            return issues.mark_merge_checked(missed.id).await;
        }
        let Some(revision) = state.merge_commit_sha else {
            tracing::warn!(
                issue = %missed.issue_key,
                "github reports #{} merged but names no revision",
                missed.pr_number
            );
            return Ok(());
        };
        let merged_at = state.merged_at.unwrap_or_else(db::now_rfc3339);
        issues
            .record_missed_merge(missed.id, &revision, &merged_at)
            .await?;
        tracing::info!(issue = %missed.issue_key, "recorded the merge it missed");
        Ok(())
    }
}
