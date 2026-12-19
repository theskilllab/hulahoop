//! Reads over a task's earlier runs: how many were attempts at the work,
//! what another agent said, when the last one started.

use super::rows::julianday;
use super::{count_of, RunService};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{RunRemedies, Runs};
use hulahoop_entity::run_remedies;
use hulahoop_entity::runs::Column;
use sea_orm::sea_query::{Expr, ExprTrait, Func, Order, Query};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

impl RunService<'_> {
    /// How many runs on a task since `since` were attempts at the work: not
    /// cancelled by a person, not lost to the runner or the server, and not
    /// started again by Hulahoop itself as the remedy of a failure.
    pub async fn attempts_since(&self, issue_id: Uuid, since: &str) -> Result<i64> {
        let remedies = Query::select()
            .column(run_remedies::Column::NextRunId)
            .from(RunRemedies)
            .and_where(Expr::col(run_remedies::Column::NextRunId).is_not_null())
            .to_owned();
        let category = Func::coalesce([Expr::col(Column::FailureCategory), Expr::val("")]);
        let count = Runs::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::CreatedAt.gte(since))
            .filter(Column::Status.ne("cancelled"))
            .filter(Expr::from(category).ne("runner"))
            .filter(Column::Id.not_in_subquery(remedies))
            .count(&self.db.orm)
            .await?;
        Ok(i64::try_from(count)?)
    }

    /// The runs `attempts_since` leaves out: `(cancelled by a person, lost to
    /// the runner or the server)`. A cancelled run counts as cancelled only.
    pub async fn not_attempts_since(&self, issue_id: Uuid, since: &str) -> Result<(i64, i64)> {
        let cancelled = Expr::col(Column::Status).eq("cancelled");
        let lost = Expr::col(Column::Status)
            .ne("cancelled")
            .and(Expr::col(Column::FailureCategory).eq("runner"));
        let counts = Runs::find()
            .select_only()
            .expr(count_of(cancelled))
            .expr(count_of(lost))
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::CreatedAt.gte(since))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        counts.ok_or_else(|| anyhow!("a sum over runs gave no row"))
    }

    /// The closing message of the newest successful run by another agent on a
    /// task between two moments. The outer `None` says there was no such run.
    pub async fn summary_by_another(
        &self,
        issue_id: Uuid,
        agent_id: Uuid,
        after: DateTime<Utc>,
        before: DateTime<Utc>,
    ) -> Result<Option<Option<String>>> {
        Ok(Runs::find()
            .select_only()
            .column(Column::Summary)
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::AgentId.ne(agent_id))
            .filter(Column::Status.eq("succeeded"))
            .filter(Column::CreatedAt.gt(after.to_rfc3339()))
            .filter(Column::CreatedAt.lt(before.to_rfc3339()))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// When the latest other run on a task started, as stored.
    pub async fn last_start_before(&self, issue_id: Uuid, run_id: Uuid) -> Result<Option<String>> {
        let started: Option<Option<String>> = Runs::find()
            .select_only()
            .column(Column::StartedAt)
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::Id.ne(run_id))
            .filter(Column::StartedAt.is_not_null())
            .order_by(julianday(Expr::col(Column::StartedAt)), Order::Desc)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(started.flatten())
    }
}
