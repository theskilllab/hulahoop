//! The task that onboards a repository: filed once per repository, by the
//! server, and run outside the workflow document.

use super::IssueService;
use crate::db::now_rfc3339;
use crate::model::{Issue, Repo};
use anyhow::Result;
use hulahoop_entity::issues::Column;
use hulahoop_entity::prelude::Issues;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

/// What a person reads on the onboarding task.
const BODY: &str = "An agent reads this repository, works out how to set it up and format the work, tries that, and records what worked with an onboarding note. Other tasks in the repository wait until it is done. If the agent cannot get the repository set up, its question appears in the Inbox.";

impl IssueService<'_> {
    /// File the task that onboards `repo`, in progress, under `number` and
    /// `issue_key`. Nothing is filed when the repository already has one, so
    /// two callers file one task: the check and the insert are one statement.
    /// The new task's id, when one was filed.
    pub async fn create_onboarding(
        &self,
        workspace_id: Uuid,
        repo: &Repo,
        number: i64,
        issue_key: &str,
    ) -> Result<Option<Uuid>> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        let onboarded = Query::select()
            .expr(Expr::val(1))
            .from(Issues)
            .and_where(Expr::col(Column::OnboardsRepoId).eq(repo.id))
            .to_owned();
        let values = Query::select()
            .exprs([
                Expr::val(id),
                Expr::val(workspace_id),
                Expr::val(repo.project_id),
                Expr::val(repo.id),
                Expr::val(repo.id),
                Expr::val(number),
                Expr::val(issue_key),
                Expr::val(format!("Onboard repository `{}`", repo.name)),
                Expr::val(BODY),
                Expr::val("in_progress"),
                Expr::val("medium"),
                Expr::val(now.as_str()),
                Expr::val(now.as_str()),
            ])
            .and_where(Expr::exists(onboarded).not())
            .to_owned();
        let insert = Query::insert()
            .into_table(Issues)
            .columns([
                Column::Id,
                Column::WorkspaceId,
                Column::ProjectId,
                Column::RepoId,
                Column::OnboardsRepoId,
                Column::Number,
                Column::IssueKey,
                Column::Title,
                Column::Body,
                Column::Status,
                Column::Priority,
                Column::CreatedAt,
                Column::UpdatedAt,
            ])
            .select_from(values)?
            .to_owned();
        let filed = self.db.orm.execute(&insert).await?.rows_affected();
        Ok((filed == 1).then_some(id))
    }

    /// The newest task that onboards the repository.
    pub async fn onboarding_of(&self, repo_id: Uuid) -> Result<Option<Issue>> {
        Issues::find()
            .filter(Column::OnboardsRepoId.eq(repo_id))
            .order_by_desc(Column::CreatedAt)
            .one(&self.db.orm)
            .await?
            .map(Issue::try_from)
            .transpose()
    }
}
