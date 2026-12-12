//! A repository's onboarding: what its onboarding run records, the proof the
//! run did, and the mark that lets the repository's other tasks start.

use super::settings::{self, Field};
use super::RepoService;
use crate::db::now_rfc3339;
use anyhow::Result;
use serde::Serialize;
use uuid::Uuid;

/// What a run found out about how its repository is set up. An empty command
/// means there is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The runner environment's name (`flake`, `host`).
    pub environment: String,
    /// Shell text run before an agent starts.
    pub setup: String,
    /// Shell text run on the tree after an agent ends.
    pub format: String,
    /// Repository-relative files the commands depend on.
    pub files: Vec<String>,
}

/// A value the run found that was not recorded, because a person set the
/// field: the field's name and the value it keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub field: &'static str,
    pub value: String,
}

impl RepoService<'_> {
    /// Mark the repository onboarded, once: its other tasks may start runs.
    pub async fn mark_onboarded(&self, id: Uuid) -> Result<()> {
        sqlx::query("update repos set onboarded_at = ? where id = ? and onboarded_at is null")
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Fetched repositories with files that have no onboarding task yet.
    pub async fn awaiting_onboarding_task(&self) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select r.id from repos r
             where r.fetched_at is not null and r.base_empty = 0
               and not exists (select 1 from issues i where i.onboards_repo_id = r.id)
             order by r.created_at",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Record what run `run_id` found, replacing what an earlier run or the
    /// upgrade recorded. A field a person set is kept, and returned. The
    /// commands' files are written unless both commands were kept.
    pub async fn record_found(&self, id: Uuid, found: &Found, run_id: Uuid) -> Result<Vec<Kept>> {
        let values = [
            (Field::Environment, found.environment.clone()),
            (
                Field::Setup,
                settings::cleaned_command(Field::Setup, &found.setup)?,
            ),
            (
                Field::Format,
                settings::cleaned_command(Field::Format, &found.format)?,
            ),
        ];
        let mut tx = self.db.pool.begin().await?;
        let mut kept = Vec::new();
        for (field, value) in values {
            if let Some(value) =
                settings::replace_by_run(&mut tx, id, field, &value, run_id).await?
            {
                kept.push(Kept {
                    field: field.name(),
                    value,
                });
            }
        }
        let commands_kept = kept
            .iter()
            .filter(|kept| kept.field != "environment")
            .count();
        if commands_kept < 2 {
            sqlx::query(
                "update repos set command_files = ?, commands_recorded_at = ? where id = ?",
            )
            .bind(found.files.join("\n"))
            .bind(now_rfc3339())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(kept)
    }

    /// Whether the environment and both commands each carry a recording that
    /// is a person's or a run's of task `issue_id`: the proof that the task's
    /// onboarding run recorded them.
    pub async fn recorded_for_task(&self, repo_id: Uuid, issue_id: Uuid) -> Result<bool> {
        let proven: i64 = sqlx::query_scalar(
            "select count(*) from repo_recordings rr
             left join runs r on r.id = rr.run_id
             where rr.repo_id = ? and rr.field in ('environment', 'setup', 'format')
               and (rr.set_by = 'person' or (rr.set_by = 'run' and r.issue_id = ?))",
        )
        .bind(repo_id)
        .bind(issue_id)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(proven == 3)
    }
}
