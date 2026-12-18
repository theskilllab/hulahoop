//! What the two pull request actions write straight into the cache, without
//! waiting for a sync to read it back.

use super::PullRequestService;
use crate::db::now_rfc3339;
use anyhow::Result;
use hulahoop_entity::prelude::PullRequests;
use hulahoop_entity::pull_requests::Column;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

impl PullRequestService<'_> {
    /// Marks CI as running on a pull request whose failed checks GitHub was
    /// just asked to run again. `running` is the stored word for running,
    /// which the caller owns.
    pub async fn mark_ci_running(&self, repo_id: Uuid, number: i64, running: &str) -> Result<()> {
        PullRequests::update_many()
            .col_expr(Column::CiState, Expr::val(running))
            .col_expr(Column::CiCheckedAt, Expr::val(now_rfc3339()))
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Number.eq(number))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}
