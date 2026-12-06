//! The task that onboards a repository: filed once per repository, by the
//! server, and run outside the workflow document.

use super::IssueService;
use crate::db::now_rfc3339;
use crate::model::{Issue, Repo};
use anyhow::Result;
use uuid::Uuid;

/// What a person reads on the onboarding task.
const BODY: &str = "An agent reads this repository, works out how to set it up and format the work, tries that, and records what worked with an onboarding note. Other tasks in the repository wait until it is done. If the agent cannot get the repository set up, its question appears in the Inbox.";

impl IssueService<'_> {
    /// File the task that onboards `repo`, in progress, under `number` and
    /// `issue_key`. Nothing is filed when the repository already has one, so
    /// two callers file one task. The new task's id, when one was filed.
    pub async fn create_onboarding(
        &self,
        workspace_id: Uuid,
        repo: &Repo,
        number: i64,
        issue_key: &str,
    ) -> Result<Option<Uuid>> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        let filed = sqlx::query(
            "insert into issues (id, workspace_id, project_id, repo_id, onboards_repo_id, number, issue_key, title, body, status, priority, created_at, updated_at)
             select ?, ?, ?, ?, ?, ?, ?, ?, ?, 'in_progress', 'medium', ?, ?
             where not exists (select 1 from issues where onboards_repo_id = ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(repo.project_id)
        .bind(repo.id)
        .bind(repo.id)
        .bind(number)
        .bind(issue_key)
        .bind(format!("Onboard repository `{}`", repo.name))
        .bind(BODY)
        .bind(&now)
        .bind(&now)
        .bind(repo.id)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok((filed == 1).then_some(id))
    }

    /// The newest task that onboards the repository.
    pub async fn onboarding_of(&self, repo_id: Uuid) -> Result<Option<Issue>> {
        Ok(sqlx::query_as::<_, Issue>(
            "select * from issues where onboards_repo_id = ? order by created_at desc limit 1",
        )
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}
