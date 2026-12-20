//! The moments of an agent's turns that give a line in its activity log: one
//! statement, built with the query builder, read row by row.

use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{Agents, Issues, RunnerJobs, Runs};
use hulahoop_entity::{agents, issues, runner_jobs, runs};
use sea_orm::sea_query::{
    Alias, CommonTableExpression, Expr, ExprTrait, Func, JoinType, Order, Query, SelectStatement,
    UnionType, WithClause, WithQuery,
};
use sea_orm::ConnectionTrait;
use uuid::Uuid;

/// The statuses of a run whose turn is over.
const ENDED: [&str; 4] = ["succeeded", "failed", "timed_out", "cancelled"];

/// A moment of a turn that gives a line: its start, its end or a push of
/// its head to a pull request.
#[derive(Debug)]
pub(super) struct Moment {
    pub arm: String,
    pub at: DateTime<Utc>,
    pub run_id: Uuid,
    pub job_id: Option<Uuid>,
    pub pr_number: Option<i64>,
    pub first: bool,
}

/// The agent's moments older than `before`, newest first, at most `limit`.
pub(super) async fn read<C: ConnectionTrait>(
    connection: &C,
    agent: Uuid,
    workspace: Uuid,
    before: Option<DateTime<Utc>>,
    limit: i64,
) -> Result<Vec<Moment>> {
    let rows = connection
        .query_all(&statement(agent, workspace, before, limit)?)
        .await?;
    rows.iter()
        .map(|row| {
            let at: String = row.try_get_by_index(1)?;
            let first: i64 = row.try_get_by_index(5)?;
            Ok(Moment {
                arm: row.try_get_by_index(0)?,
                at: stored_time(&at, "a moment's time")?,
                run_id: row.try_get_by_index(2)?,
                job_id: row.try_get_by_index(3)?,
                pr_number: row.try_get_by_index(4)?,
                first: first != 0,
            })
        })
        .collect()
}

/// The agent's started runs in its workspace, then one row per moment. A
/// pull request belongs to the agent whose run's head was pushed; the job
/// names that run by its hyphenated id, `runs.id` is the 16 bytes.
fn statement(
    agent: Uuid,
    workspace: Uuid,
    before: Option<DateTime<Utc>>,
    limit: i64,
) -> Result<WithQuery> {
    let mine = CommonTableExpression::new()
        .query(mine(agent, workspace))
        .columns(["id", "issue_id", "started_at", "finished_at", "status"].map(Alias::new))
        .table_name(mine_table())
        .to_owned();
    let all = starts()
        .union(UnionType::All, ends())
        .union(UnionType::All, pulls())
        .to_owned();
    let moments = CommonTableExpression::new()
        .query(all)
        .columns(["arm", "at", "run_id", "job_id", "pr_number", "first", "tie"].map(Alias::new))
        .table_name(moments_table())
        .to_owned();
    let at = || Expr::col((moments_table(), Alias::new("at")));
    let mut outer = Query::select()
        .columns(
            ["arm", "at", "run_id", "job_id", "pr_number", "first"]
                .map(|name| (moments_table(), Alias::new(name))),
        )
        .from(moments_table())
        .to_owned();
    if let Some(before) = before {
        outer.and_where(julianday(at()).lt(julianday(Expr::val(before.to_rfc3339()))));
    }
    outer
        .order_by_expr(julianday(at()), Order::Desc)
        .order_by((moments_table(), Alias::new("tie")), Order::Desc)
        .limit(u64::try_from(limit)?);
    Ok(outer.with(WithClause::new().cte(mine).cte(moments).to_owned()))
}

fn mine_table() -> Alias {
    Alias::new("mine")
}

fn moments_table() -> Alias {
    Alias::new("moments")
}

/// A column of the `mine` table.
fn mine_col(name: &str) -> Expr {
    Expr::col((mine_table(), Alias::new(name)))
}

/// The agent's started runs whose task is in the workspace.
fn mine(agent: Uuid, workspace: Uuid) -> SelectStatement {
    Query::select()
        .columns([
            (Runs, runs::Column::Id),
            (Runs, runs::Column::IssueId),
            (Runs, runs::Column::StartedAt),
            (Runs, runs::Column::FinishedAt),
            (Runs, runs::Column::Status),
        ])
        .from(Runs)
        .join(
            JoinType::InnerJoin,
            Issues,
            Expr::col((Issues, issues::Column::Id)).equals((Runs, runs::Column::IssueId)),
        )
        .join(
            JoinType::InnerJoin,
            Agents,
            Expr::col((Agents, agents::Column::Id)).equals((Runs, runs::Column::AgentId)),
        )
        .and_where(Expr::col((Runs, runs::Column::AgentId)).eq(agent))
        .and_where(Expr::col((Agents, agents::Column::WorkspaceId)).eq(workspace))
        .and_where(Expr::col((Issues, issues::Column::WorkspaceId)).eq(workspace))
        .and_where(Expr::col((Runs, runs::Column::StartedAt)).is_not_null())
        .to_owned()
}

/// A run's start.
fn starts() -> SelectStatement {
    Query::select()
        .expr(Expr::val("start"))
        .expr(mine_col("started_at"))
        .expr(mine_col("id"))
        .expr(Expr::null())
        .expr(Expr::null())
        .expr(Expr::val(0))
        .expr(joined(hex(mine_col("id")), Expr::val(":start")))
        .from(mine_table())
        .to_owned()
}

/// A run's end, once its turn is over.
fn ends() -> SelectStatement {
    Query::select()
        .expr(Expr::val("end"))
        .expr(mine_col("finished_at"))
        .expr(mine_col("id"))
        .expr(Expr::null())
        .expr(Expr::null())
        .expr(Expr::val(0))
        .expr(joined(hex(mine_col("id")), Expr::val(":end")))
        .from(mine_table())
        .and_where(mine_col("finished_at").is_not_null())
        .and_where(mine_col("status").is_in(ENDED))
        .to_owned()
}

/// A push of a run's head to a pull request, with whether it opened it.
fn pulls() -> SelectStatement {
    let job = Alias::new("j");
    let col = |column: runner_jobs::Column| Expr::col((job.clone(), column));
    let run_of_job = Func::cust("replace")
        .arg(Func::lower(json(
            col(runner_jobs::Column::Payload),
            "$.run_id",
        )))
        .arg("-")
        .arg("");
    Query::select()
        .expr(Expr::val("pull"))
        .expr(col(runner_jobs::Column::FinishedAt))
        .expr(mine_col("id"))
        .expr(col(runner_jobs::Column::Id))
        .expr(pr_number(job.clone()))
        .expr(Expr::exists(earlier_push(job.clone())).not())
        .expr(joined(
            Expr::val("pull:"),
            hex(col(runner_jobs::Column::Id)),
        ))
        .from_as(RunnerJobs, job.clone())
        .join(
            JoinType::InnerJoin,
            mine_table(),
            mine_col("issue_id")
                .eq(col(runner_jobs::Column::IssueId))
                .and(Expr::expr(Func::lower(hex(mine_col("id")))).eq(run_of_job)),
        )
        .and_where(col(runner_jobs::Column::Kind).eq("open_pr"))
        .and_where(col(runner_jobs::Column::Status).eq("succeeded"))
        .and_where(col(runner_jobs::Column::FinishedAt).is_not_null())
        .and_where(pr_number(job).is_not_null())
        .to_owned()
}

/// A push to the same pull request finished before the job `job`'s.
fn earlier_push(job: Alias) -> SelectStatement {
    let earlier = Alias::new("e");
    let col = |table: &Alias, column: runner_jobs::Column| Expr::col((table.clone(), column));
    Query::select()
        .expr(Expr::val(1))
        .from_as(RunnerJobs, earlier.clone())
        .and_where(
            col(&earlier, runner_jobs::Column::IssueId).eq(col(&job, runner_jobs::Column::IssueId)),
        )
        .and_where(col(&earlier, runner_jobs::Column::Kind).eq("open_pr"))
        .and_where(col(&earlier, runner_jobs::Column::Status).eq("succeeded"))
        .and_where(pr_number(earlier.clone()).eq(pr_number(job.clone())))
        .and_where(
            julianday(col(&earlier, runner_jobs::Column::FinishedAt))
                .lt(julianday(col(&job, runner_jobs::Column::FinishedAt))),
        )
        .to_owned()
}

/// The pull request number in the result of the job aliased `job`.
fn pr_number(job: Alias) -> Expr {
    json(Expr::col((job, runner_jobs::Column::Result)), "$.pr_number")
}

fn json(column: Expr, path: &str) -> Expr {
    Func::cust("json_extract").arg(column).arg(path).into()
}

/// `left || right`; the builder has no name for SQL's `||`.
fn joined(left: Expr, right: Expr) -> Expr {
    Expr::cust_with_exprs("? || ?", [left, right])
}

fn hex(id: Expr) -> Expr {
    Func::cust("hex").arg(id).into()
}

pub(super) fn julianday(time: Expr) -> Expr {
    Func::cust("julianday").arg(time).into()
}
