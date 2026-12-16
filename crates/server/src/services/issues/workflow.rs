//! What the workflow writes on a task as it moves it along: its status, whose
//! turn it is, the question pinned to it, the run and pull request it points
//! at. These are plain writes. Deciding when to make them is the engine's.

use super::IssueService;
use crate::db::now_rfc3339;
use anyhow::Result;
use sqlx::SqliteConnection;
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
        sqlx::query(
            "update issues set status = ?1, status_before_blocked = ?2, updated_at = ?3,
                    line_entered_at = case when ?1 = 'backlog' then null else line_entered_at end
              where id = ?4",
        )
        .bind(status)
        .bind(before_blocked)
        .bind(at)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Pin a comment to a task: an agent's question, or the server's reason
    /// for stopping it.
    pub async fn pin_comment(&self, id: Uuid, comment_id: Uuid) -> Result<()> {
        sqlx::query("update issues set pinned_comment_id = ? where id = ?")
            .bind(comment_id)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Take the pin off a task.
    pub async fn unpin_comment(&self, id: Uuid) -> Result<()> {
        sqlx::query("update issues set pinned_comment_id = null where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Start a status's round of turns: `queue` is the JSON list of who is
    /// owed one, nobody has been served, no turn has been used and no task
    /// has been returned.
    pub async fn start_turns(&self, id: Uuid, queue: &str) -> Result<()> {
        sqlx::query(
            "update issues set turn_queue = ?, turn_served = '[]', turns_used = 0, turn_returns = '[]' where id = ?",
        )
        .bind(queue)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Replace the order of turns, as a JSON list of names.
    pub async fn set_turn_queue(&self, id: Uuid, queue: &str) -> Result<()> {
        sqlx::query("update issues set turn_queue = ? where id = ?")
            .bind(queue)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Replace who has had a turn, as a JSON list of agent ids.
    pub async fn set_turn_served(&self, id: Uuid, served: &str) -> Result<()> {
        sqlx::query("update issues set turn_served = ? where id = ?")
            .bind(served)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Replace the returns carried out in this status, as a JSON list of
    /// `"<from id>><to id>"` pairs.
    pub async fn set_turn_returns(&self, id: Uuid, returns: &str) -> Result<()> {
        sqlx::query("update issues set turn_returns = ? where id = ?")
            .bind(returns)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Nobody has had a turn: everyone in the status is owed one again.
    pub async fn clear_turn_served(&self, id: Uuid) -> Result<()> {
        sqlx::query("update issues set turn_served = '[]' where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Give back a turn that was spent on a run that never got going.
    pub async fn refund_turn(&self, id: Uuid) -> Result<()> {
        sqlx::query("update issues set turns_used = max(0, turns_used - 1) where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Count a run that is starting on a task, in the transaction that
    /// creates the run: the agent becomes the assignee, and the turn is spent
    /// when `spend_turn` is set. Doing it in the same write means a refund for
    /// a run that fails at once always finds the turn spent.
    pub async fn count_run_in(
        connection: &mut SqliteConnection,
        id: Uuid,
        attempt: i64,
        agent_id: Uuid,
        spend_turn: bool,
    ) -> Result<()> {
        sqlx::query(
            "update issues set run_count = run_count + 1, attempt = ?, assignee_type = 'agent', assignee_id = ?, updated_at = ?, turns_used = turns_used + ? where id = ?",
        )
        .bind(attempt)
        .bind(agent_id.to_string())
        .bind(now_rfc3339())
        .bind(i64::from(spend_turn))
        .bind(id)
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Remember, in the transaction that starts a person's run, that a person
    /// let the task through what it waits for. The first time stays.
    pub async fn let_through_in(connection: &mut SqliteConnection, id: Uuid) -> Result<()> {
        sqlx::query("update issues set let_through_at = coalesce(let_through_at, ?) where id = ?")
            .bind(now_rfc3339())
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Give the piece of work `issue_id` belongs to its place in the queue's
    /// line, in the transaction that creates a run. The place is the head's
    /// (the parent of a sub-task, or the task itself) and the first one
    /// stays: a task's later turns keep the place its first run took.
    pub async fn enter_line(
        connection: &mut SqliteConnection,
        issue_id: Uuid,
        at: &str,
    ) -> Result<()> {
        sqlx::query(
            "update issues set line_entered_at = ?2
              where line_entered_at is null
                and id = coalesce((select linked_id from issue_links
                                    where issue_id = ?1 and kind = 'part_of'), ?1)",
        )
        .bind(issue_id)
        .bind(at)
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Let a task that reached its run cap run again.
    pub async fn clear_run_cap(&self, id: Uuid) -> Result<()> {
        let now = now_rfc3339();
        sqlx::query("update issues set run_cap_cleared_at = ?, updated_at = ? where id = ?")
            .bind(&now)
            .bind(&now)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Point a task at a run as the work under review.
    pub async fn set_current_run(&self, id: Uuid, run_id: Uuid) -> Result<()> {
        sqlx::query("update issues set current_run_id = ? where id = ?")
            .bind(run_id)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Point a task at its newest successful run. With `published_only`, only
    /// a run that published a head counts; a task with no repository
    /// publishes none, and its newest finished turn is what a reviewer reads.
    pub async fn point_at_newest_run(&self, id: Uuid, published_only: bool) -> Result<()> {
        let query = if published_only {
            "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' and head_bookmark is not null order by created_at desc limit 1) where id = ?"
        } else {
            "update issues set current_run_id = (select id from runs where issue_id = ? and status = 'succeeded' order by created_at desc limit 1) where id = ?"
        };
        sqlx::query(query)
            .bind(id)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Record the branch an agent named for a task's pull request.
    pub async fn set_branch_name(&self, id: Uuid, name: &str) -> Result<()> {
        sqlx::query("update issues set branch_name = ? where id = ?")
            .bind(name)
            .bind(id)
            .execute(&self.db.pool)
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
        sqlx::query(
            "update issues set pr_title = coalesce(?, pr_title), pr_description = coalesce(?, pr_description) where id = ?",
        )
        .bind(title)
        .bind(description)
        .bind(id)
        .execute(&self.db.pool)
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
        Ok(sqlx::query_scalar(
            "select issue_key from issues
             where repo_id = ? and id != ? and (pr_branch = ? or (pr_branch is null and branch_name = ?))
             limit 1",
        )
        .bind(repo_id)
        .bind(except)
        .bind(branch)
        .bind(branch)
        .fetch_optional(&self.db.pool)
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
        sqlx::query("update issues set pr_number = ?, pr_url = ?, pr_branch = ? where id = ?")
            .bind(number)
            .bind(url)
            .bind(branch)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The tasks in a repository that an agent could be working: not in
    /// Backlog, Blocked, In review or Done.
    pub async fn workable_in_repo(&self, repo_id: Uuid) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar(
            "select id from issues where repo_id = ? and status not in ('backlog', 'blocked', 'done', 'in_review')",
        )
        .bind(repo_id)
        .fetch_all(&self.db.pool)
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
        sqlx::query(
            "insert into issue_events (id, issue_id, kind, from_status, to_status, actor_id, created_at) \
             values (?, ?, 'status', ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(from)
        .bind(to)
        .bind(actor_id)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
