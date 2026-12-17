//! What a run says while it works: the events its runner streams, and the
//! results its agent records through the tools, which are the only way a turn
//! says how it ended.

use super::RunService;
use crate::db::now_rfc3339;
use anyhow::Result;
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

/// What a run recorded through the turn-result tools, read when the turn
/// ends.
#[derive(Debug, Clone, Default, Serialize, FromRow)]
pub struct TurnResult {
    pub verdict: Option<String>,
    pub question: Option<String>,
    pub commit_title: Option<String>,
    /// The repository the turn chose through `choose_repository`.
    pub repo_id: Option<Uuid>,
    pub repo_reason: Option<String>,
    /// The split into sub-tasks the turn proposed, through `propose_split` or
    /// `choose_repository`'s `others`, as JSON (see `split_proposals.rs`).
    pub split: Option<String>,
    /// The checklist items the turn ticked through `check_item`, as JSON;
    /// applied when the turn ends with a verdict (see `checklists.rs`).
    pub checks: Option<String>,
    /// The earlier agent the turn returned its task to through
    /// `return_task`; `None` with a reason when that agent was removed.
    pub return_to: Option<Uuid>,
    /// Why the turn returned its task; set exactly when the turn ends with a
    /// return.
    pub return_reason: Option<String>,
}

/// A return an earlier run made to an agent: who made it and why.
#[derive(Debug, Clone)]
pub struct Returned {
    pub by: Uuid,
    pub reason: String,
}

impl RunService<'_> {
    /// Add an event to the end of a run's stream. Once the run's events have
    /// moved to its folder, a late event is dropped without an error: the
    /// runner has nothing to do about it.
    pub async fn append_event(&self, id: Uuid, kind: &str, payload: &str) -> Result<()> {
        let next: i64 =
            sqlx::query_scalar("select coalesce(max(seq), 0) + 1 from run_events where run_id = ?")
                .bind(id)
                .fetch_one(&self.db.pool)
                .await?;
        sqlx::query(
            "insert or ignore into run_events (id, run_id, seq, kind, payload, created_at)
             select ?, ?, ?, ?, ?, ?
             where exists (select 1 from runs where id = ? and events_archived_at is null)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(next)
        .bind(kind)
        .bind(payload)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Stamp a run with the person's comment that started it. A run already
    /// stamped keeps its stamp; true when this call stamped it.
    pub async fn set_reply_to(&self, id: Uuid, comment_id: Uuid) -> Result<bool> {
        let stamped = sqlx::query(
            "update runs set reply_to_comment_id = ? where id = ? and reply_to_comment_id is null",
        )
        .bind(comment_id)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(stamped.rows_affected() > 0)
    }

    /// The prompt and output events of a run, in order: `(seq, kind, payload)`.
    pub async fn transcript_events(&self, id: Uuid) -> Result<Vec<(i64, String, String)>> {
        let rows = sqlx::query_as(
            "select seq, kind, payload from run_events \
             where run_id = ? and kind in ('prompt', 'stdout') order by seq",
        )
        .bind(id)
        .fetch_all(&self.db.pool)
        .await?;
        let Some(events) = self.archived_events(id).await? else {
            return Ok(rows);
        };
        Ok(events
            .into_iter()
            .filter(|event| matches!(event.kind.as_str(), "prompt" | "stdout"))
            .map(|event| (event.seq, event.kind, event.payload))
            .collect())
    }

    /// What a run recorded, or `None` when it recorded nothing.
    pub async fn turn_result(&self, id: Uuid) -> Result<Option<TurnResult>> {
        Ok(sqlx::query_as::<_, TurnResult>(
            "select verdict, question, commit_title, repo_id, repo_reason, split, checks, return_to, return_reason from run_turn_results where run_id = ?",
        )
        .bind(id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Record a run's verdict. A turn ends one way, so a question or a return
    /// it had recorded is withdrawn.
    pub async fn record_verdict(&self, id: Uuid, verdict: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, verdict, updated_at) values (?, ?, ?)
             on conflict(run_id) do update set verdict = excluded.verdict, question = null,
               return_to = null, return_reason = null, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(verdict)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record a run's question for a person. A verdict or a return it had
    /// recorded is withdrawn.
    pub async fn record_question(&self, id: Uuid, question: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, question, updated_at) values (?, ?, ?)
             on conflict(run_id) do update set question = excluded.question, verdict = null,
               return_to = null, return_reason = null, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(question)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record that a run's turn ends by returning its task to the agent `to`,
    /// and why. A verdict or a question it had recorded is withdrawn.
    pub async fn record_return(&self, id: Uuid, to: Uuid, reason: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, return_to, return_reason, updated_at) values (?, ?, ?, ?)
             on conflict(run_id) do update set return_to = excluded.return_to,
               return_reason = excluded.return_reason, verdict = null, question = null,
               updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(to)
        .bind(reason)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// The return the newest succeeded run on the task before `run` made to
    /// `agent`, if that run made one. Only that one run counts, so a retried
    /// target still reads the return and a later round does not.
    pub async fn returned_before(
        &self,
        issue_id: Uuid,
        run_id: Uuid,
        agent_id: Uuid,
    ) -> Result<Option<Returned>> {
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "select r.agent_id, t.return_reason
               from runs r join run_turn_results t on t.run_id = r.id
              where r.id = (select p.id from runs p
                             where p.issue_id = ? and p.status = 'succeeded'
                               and p.created_at < (select created_at from runs where id = ?)
                             order by p.created_at desc limit 1)
                and t.return_to = ? and t.return_reason is not null",
        )
        .bind(issue_id)
        .bind(run_id)
        .bind(agent_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(by, reason)| Returned { by, reason }))
    }

    /// Record the title a run wants on its commit.
    pub async fn record_commit_title(&self, id: Uuid, title: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, commit_title, updated_at) values (?, ?, ?)
             on conflict(run_id) do update set commit_title = excluded.commit_title, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(title)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record the repository a run chose for its task, why, and the other
    /// repositories it listed, as JSON.
    pub async fn record_repo_choice(
        &self,
        id: Uuid,
        repo_id: Uuid,
        reason: &str,
        split: Option<String>,
    ) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, repo_id, repo_reason, split, updated_at) values (?, ?, ?, ?, ?)
             on conflict(run_id) do update set repo_id = excluded.repo_id,
               repo_reason = excluded.repo_reason, split = excluded.split,
               updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(repo_id)
        .bind(reason)
        .bind(split)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record the split a run proposed, as JSON, leaving its repository
    /// choice as it is.
    pub async fn record_split(&self, id: Uuid, split: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, split, updated_at) values (?, ?, ?)
             on conflict(run_id) do update set split = excluded.split, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(split)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Replace the checklist items a run has ticked, as JSON.
    pub async fn record_checks(&self, id: Uuid, checks: &str) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, checks, updated_at) values (?, ?, ?)
             on conflict(run_id) do update set checks = excluded.checks, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(checks)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// How many notes a run has saved.
    pub async fn notes_saved(&self, id: Uuid) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "select coalesce((select notes_saved from run_turn_results where run_id = ?), 0)",
        )
        .bind(id)
        .fetch_one(&self.db.pool)
        .await?)
    }

    /// Count one more note saved by a run.
    pub async fn count_note(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "insert into run_turn_results (run_id, notes_saved, updated_at) values (?, 1, ?)
             on conflict(run_id) do update set notes_saved = notes_saved + 1, updated_at = excluded.updated_at",
        )
        .bind(id)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }
}
