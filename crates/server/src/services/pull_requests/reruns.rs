//! The workflow runs a person asked GitHub to run again from the app, kept
//! until GitHub shows the re-run, so a reading taken in between is not
//! stored as passing.

use super::PullRequestService;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::PullRequestReruns;
use hulahoop_entity::pull_request_reruns::{ActiveModel, Column, Model};
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

/// One workflow run whose re-run GitHub accepted and has not shown yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RememberedRerun {
    pub run_id: i64,
    /// The run's attempt when it was listed as failed.
    pub attempt: i64,
    /// The head the re-run was asked on.
    pub head_sha: String,
    pub asked_at: DateTime<Utc>,
}

impl TryFrom<Model> for RememberedRerun {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Self {
            run_id: row.run_id,
            attempt: row.attempt,
            head_sha: row.head_sha,
            asked_at: stored_time(&row.asked_at, "a re-run's asked_at")?,
        })
    }
}

impl PullRequestService<'_> {
    /// Remembers that GitHub accepted a re-run of workflow run `run`
    /// (`(id, attempt)`). Asking again for the same run replaces its head,
    /// attempt and time.
    pub async fn remember_rerun(
        &self,
        repo_id: Uuid,
        number: i64,
        head_sha: &str,
        run: (i64, i64),
        at: DateTime<Utc>,
    ) -> Result<()> {
        let (run_id, attempt) = run;
        let row = ActiveModel {
            repo_id: Set(repo_id),
            number: Set(number),
            run_id: Set(run_id),
            head_sha: Set(head_sha.to_string()),
            attempt: Set(attempt),
            asked_at: Set(at.to_rfc3339()),
        };
        PullRequestReruns::insert(row)
            .on_conflict(
                OnConflict::columns([Column::RepoId, Column::Number, Column::RunId])
                    .update_columns([Column::HeadSha, Column::Attempt, Column::AskedAt])
                    .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The re-runs remembered for one pull request, by run id.
    pub async fn reruns_of(&self, repo_id: Uuid, number: i64) -> Result<Vec<RememberedRerun>> {
        PullRequestReruns::find()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .order_by_asc(Column::RunId)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(RememberedRerun::try_from)
            .collect()
    }

    /// Forgets the re-runs of the workflow runs `run_ids`.
    pub async fn forget_reruns(&self, repo_id: Uuid, number: i64, run_ids: &[i64]) -> Result<()> {
        if run_ids.is_empty() {
            return Ok(());
        }
        PullRequestReruns::delete_many()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .filter(Column::RunId.is_in(run_ids.iter().copied()))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Drops the rows asked on another head than `head`: they belong to an
    /// older commit.
    pub async fn forget_reruns_of_other_heads(
        &self,
        repo_id: Uuid,
        number: i64,
        head: &str,
    ) -> Result<()> {
        PullRequestReruns::delete_many()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .filter(Column::HeadSha.ne(head))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}
