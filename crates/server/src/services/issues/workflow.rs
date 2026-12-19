//! What the workflow writes on a task as it moves it along: its status, whose
//! turn it is, the question pinned to it, the run and pull request it points
//! at. These are plain writes. Deciding when to make them is the engine's.

use super::fields::update;
use super::IssueService;
use crate::db::now_rfc3339;
use anyhow::Result;
use hulahoop_entity::issues::Column;
use hulahoop_entity::prelude::{IssueEvents, IssueLinks, Issues, Runs};
use hulahoop_entity::{issue_events, issue_links, runs};
use sea_orm::sea_query::{Expr, ExprTrait, Func, Query, SelectStatement};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, Order, QueryFilter, QuerySelect,
};
use uuid::Uuid;

impl IssueService<'_> {
    /// Put a task in `status` at the time `at`. `before_blocked` is the
    /// status to return to when the new one is Blocked, and `None` otherwise.
    /// A task put in Backlog leaves the queue's line: it enters at the back
    /// the next time it runs.
    pub async fn set_status(
        &self,
        id: Uuid,
        status: &str,
        before_blocked: Option<String>,
        at: &str,
    ) -> Result<()> {
        let mut moved = update(id)
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(Column::StatusBeforeBlocked, Expr::val(before_blocked))
            .col_expr(Column::UpdatedAt, Expr::val(at));
        if status == "backlog" {
            moved = moved.col_expr(Column::LineEnteredAt, Expr::val(None::<String>));
        }
        moved.exec(&self.db.orm).await?;
        Ok(())
    }

    /// Pin a comment to a task: an agent's question, or the server's reason
    /// for stopping it.
    pub async fn pin_comment(&self, id: Uuid, comment_id: Uuid) -> Result<()> {
        update(id)
            .col_expr(Column::PinnedCommentId, Expr::val(comment_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Take the pin off a task.
    pub async fn unpin_comment(&self, id: Uuid) -> Result<()> {
        update(id)
            .col_expr(Column::PinnedCommentId, Expr::val(None::<Uuid>))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Start a status's round of turns: `queue` is the JSON list of who is
    /// owed one, nobody has been served, no turn has been used and no task
    /// has been returned.
    pub async fn start_turns(&self, id: Uuid, queue: &str) -> Result<()> {
        update(id)
            .col_expr(Column::TurnQueue, Expr::val(queue))
            .col_expr(Column::TurnServed, Expr::val("[]"))
            .col_expr(Column::TurnsUsed, Expr::val(0))
            .col_expr(Column::TurnReturns, Expr::val("[]"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace the order of turns, as a JSON list of names.
    pub async fn set_turn_queue(&self, id: Uuid, queue: &str) -> Result<()> {
        update(id)
            .col_expr(Column::TurnQueue, Expr::val(queue))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace who has had a turn, as a JSON list of agent ids.
    pub async fn set_turn_served(&self, id: Uuid, served: &str) -> Result<()> {
        update(id)
            .col_expr(Column::TurnServed, Expr::val(served))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace the returns carried out in this status, as a JSON list of
    /// `"<from id>><to id>"` pairs.
    pub async fn set_turn_returns(&self, id: Uuid, returns: &str) -> Result<()> {
        update(id)
            .col_expr(Column::TurnReturns, Expr::val(returns))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Nobody has had a turn: everyone in the status is owed one again.
    pub async fn clear_turn_served(&self, id: Uuid) -> Result<()> {
        update(id)
            .col_expr(Column::TurnServed, Expr::val("[]"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Give back a turn that was spent on a run that never got going.
    pub async fn refund_turn(&self, id: Uuid) -> Result<()> {
        let one_fewer = Expr::col(Column::TurnsUsed).sub(1);
        update(id)
            .col_expr(
                Column::TurnsUsed,
                Func::cust("max").arg(Expr::val(0)).arg(one_fewer).into(),
            )
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Count a run that is starting on a task, in the transaction that
    /// creates the run: the agent becomes the assignee, and the turn is spent
    /// when `spend_turn` is set. Doing it in the same write means a refund for
    /// a run that fails at once always finds the turn spent.
    pub async fn count_run_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        attempt: i64,
        agent_id: Uuid,
        spend_turn: bool,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::RunCount, Expr::col(Column::RunCount).add(1))
            .col_expr(Column::Attempt, Expr::val(attempt))
            .col_expr(Column::AssigneeType, Expr::val("agent"))
            .col_expr(Column::AssigneeId, Expr::val(agent_id.to_string()))
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .col_expr(
                Column::TurnsUsed,
                Expr::col(Column::TurnsUsed).add(i64::from(spend_turn)),
            )
            .exec(connection)
            .await?;
        Ok(())
    }

    /// Remember, in the transaction that starts a person's run, that a person
    /// let the task through what it waits for. The first time stays.
    pub async fn let_through_in<C: ConnectionTrait>(connection: &C, id: Uuid) -> Result<()> {
        let first = Func::coalesce([Expr::col(Column::LetThroughAt), Expr::val(now_rfc3339())]);
        update(id)
            .col_expr(Column::LetThroughAt, first.into())
            .exec(connection)
            .await?;
        Ok(())
    }

    /// Give the piece of work `issue_id` belongs to its place in the queue's
    /// line, in the transaction that creates a run. The place is the head's
    /// (the parent of a sub-task, or the task itself) and the first one
    /// stays: a task's later turns keep the place its first run took.
    pub async fn enter_line<C: ConnectionTrait>(
        connection: &C,
        issue_id: Uuid,
        at: &str,
    ) -> Result<()> {
        let parent = Query::select()
            .column(issue_links::Column::LinkedId)
            .from(IssueLinks)
            .and_where(Expr::col(issue_links::Column::IssueId).eq(issue_id))
            .and_where(Expr::col(issue_links::Column::Kind).eq("part_of"))
            .to_owned();
        let head = Func::coalesce([Expr::from(parent), Expr::val(issue_id)]);
        Issues::update_many()
            .col_expr(Column::LineEnteredAt, Expr::val(at))
            .filter(Column::LineEnteredAt.is_null())
            .filter(Expr::col(Column::Id).eq(Expr::from(head)))
            .exec(connection)
            .await?;
        Ok(())
    }

    /// Let a task that reached its run cap run again.
    pub async fn clear_run_cap(&self, id: Uuid) -> Result<()> {
        let now = now_rfc3339();
        update(id)
            .col_expr(Column::RunCapClearedAt, Expr::val(&now))
            .col_expr(Column::UpdatedAt, Expr::val(&now))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Point a task at a run as the work under review.
    pub async fn set_current_run(&self, id: Uuid, run_id: Uuid) -> Result<()> {
        update(id)
            .col_expr(Column::CurrentRunId, Expr::val(run_id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Point a task at its newest successful run. With `published_only`, only
    /// a run that published a head counts; a task with no repository
    /// publishes none, and its newest finished turn is what a reviewer reads.
    pub async fn point_at_newest_run(&self, id: Uuid, published_only: bool) -> Result<()> {
        update(id)
            .col_expr(
                Column::CurrentRunId,
                Expr::from(newest_succeeded_run(id, published_only)),
            )
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record the branch an agent named for a task's pull request.
    pub async fn set_branch_name(&self, id: Uuid, name: &str) -> Result<()> {
        update(id)
            .col_expr(Column::BranchName, Expr::val(name))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record the title and description an agent gave for a task's pull
    /// request. A `None` leaves that one as it is.
    pub async fn set_pull_request_text(
        &self,
        id: Uuid,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::PrTitle, kept_unless(title, Column::PrTitle))
            .col_expr(
                Column::PrDescription,
                kept_unless(description, Column::PrDescription),
            )
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The key of another task in the repository whose pull request is, or
    /// will be, on `branch`.
    pub async fn branch_holder(
        &self,
        repo_id: Uuid,
        branch: &str,
        except: Uuid,
    ) -> Result<Option<String>> {
        let on_branch = Condition::any().add(Column::PrBranch.eq(branch)).add(
            Condition::all()
                .add(Column::PrBranch.is_null())
                .add(Column::BranchName.eq(branch)),
        );
        Ok(Issues::find()
            .select_only()
            .column(Column::IssueKey)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Id.ne(except))
            .filter(on_branch)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Record the pull request a task's work was opened as.
    pub async fn set_pull_request(
        &self,
        id: Uuid,
        number: i64,
        url: Option<&str>,
        branch: Option<&str>,
    ) -> Result<()> {
        update(id)
            .col_expr(Column::PrNumber, Expr::val(number))
            .col_expr(Column::PrUrl, Expr::val(url.map(str::to_owned)))
            .col_expr(Column::PrBranch, Expr::val(branch.map(str::to_owned)))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The tasks in a repository that an agent could be working: not in
    /// Backlog, Blocked, In review or Done.
    pub async fn workable_in_repo(&self, repo_id: Uuid) -> Result<Vec<Uuid>> {
        Ok(Issues::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Status.is_not_in(["backlog", "blocked", "done", "in_review"]))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Add a status change to a task's history. `actor_id` is the person who
    /// made it, and `None` when the workflow did.
    pub async fn record_status_change(
        &self,
        id: Uuid,
        from: &str,
        to: &str,
        actor_id: Option<Uuid>,
    ) -> Result<()> {
        let event = issue_events::ActiveModel {
            id: Set(Uuid::now_v7()),
            issue_id: Set(id),
            kind: Set("status".to_owned()),
            from_status: Set(Some(from.to_owned())),
            to_status: Set(Some(to.to_owned())),
            actor_id: Set(actor_id),
            created_at: Set(now_rfc3339()),
        };
        IssueEvents::insert(event)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// The newest successful run of task `id`, as a sub-select. With
/// `published_only`, only a run that published a head.
fn newest_succeeded_run(id: Uuid, published_only: bool) -> SelectStatement {
    let mut newest = Query::select();
    newest
        .column(runs::Column::Id)
        .from(Runs)
        .and_where(Expr::col(runs::Column::IssueId).eq(id))
        .and_where(Expr::col(runs::Column::Status).eq("succeeded"));
    if published_only {
        newest.and_where(Expr::col(runs::Column::HeadBookmark).is_not_null());
    }
    newest
        .order_by(runs::Column::CreatedAt, Order::Desc)
        .limit(1)
        .to_owned()
}

/// `value`, or what `column` holds when it is `None`. Kept in SQL so an
/// update with both values left out still has a column to set.
fn kept_unless(value: Option<&str>, column: Column) -> Expr {
    Func::coalesce([Expr::val(value.map(str::to_owned)), Expr::col(column)]).into()
}
