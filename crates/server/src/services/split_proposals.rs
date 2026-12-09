//! Splits a planning turn proposed: a list of sub-tasks a person accepts
//! whole or not at all. A proposal is not sub-tasks until it is accepted.
//!
//! This is storage. What proposing, accepting and rejecting one does is
//! decided in `split_proposals.rs` at the crate's root.

use crate::db::{now_rfc3339, Db};
use anyhow::{anyhow, Result};
use sqlx::FromRow;
use uuid::Uuid;

/// One proposed split, as stored. `entries` is the JSON list of sub-tasks in
/// starting order.
#[derive(Debug, Clone, FromRow)]
pub struct SplitProposal {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// The task that becomes the parent.
    pub issue_id: Uuid,
    pub run_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    /// The pinned question a person answers.
    pub comment_id: Option<Uuid>,
    pub reason: String,
    pub entries: String,
    /// `open`, `accepted` or `dismissed`.
    pub state: String,
    pub dismiss_reason: Option<String>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<String>,
    pub created_at: String,
    /// When a typed answer was read as neither yes nor no; the person is
    /// told so once.
    pub unclear_at: Option<String>,
    /// When a person rejected it, as against it being replaced or set aside.
    pub rejected_at: Option<String>,
}

/// A proposal to file.
pub struct NewSplitProposal<'a> {
    pub workspace_id: Uuid,
    pub issue_id: Uuid,
    pub run_id: Uuid,
    pub agent_id: Uuid,
    pub reason: &'a str,
    pub entries: &'a str,
}

/// Reads and writes of split proposals. It holds the database.
pub struct SplitProposalService<'a> {
    db: &'a Db,
}

impl<'a> SplitProposalService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// File a proposal as open and return it.
    pub async fn create(&self, new: NewSplitProposal<'_>) -> Result<SplitProposal> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into split_proposals (id, workspace_id, issue_id, run_id, agent_id, reason, entries, created_at)
             values (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(new.workspace_id)
        .bind(new.issue_id)
        .bind(new.run_id)
        .bind(new.agent_id)
        .bind(new.reason)
        .bind(new.entries)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    /// One proposal. An error when there is no such proposal.
    pub async fn get(&self, id: Uuid) -> Result<SplitProposal> {
        sqlx::query_as::<_, SplitProposal>("select * from split_proposals where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("no such split proposal: {id}"))
    }

    /// The proposal a run filed, if any.
    pub async fn for_run(&self, run_id: Uuid) -> Result<Option<SplitProposal>> {
        Ok(
            sqlx::query_as::<_, SplitProposal>("select * from split_proposals where run_id = ?")
                .bind(run_id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// The task's open proposal, newest first when there are several.
    pub async fn open_of(&self, issue_id: Uuid) -> Result<Option<SplitProposal>> {
        Ok(sqlx::query_as::<_, SplitProposal>(
            "select * from split_proposals where issue_id = ? and state = 'open'
              order by created_at desc, id desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// The task's newest proposal, whatever its state.
    pub async fn newest_of(&self, issue_id: Uuid) -> Result<Option<SplitProposal>> {
        Ok(sqlx::query_as::<_, SplitProposal>(
            "select * from split_proposals where issue_id = ?
              order by created_at desc, id desc limit 1",
        )
        .bind(issue_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Take an open proposal out of the open ones, as `state`. `false` when
    /// it was no longer open: of two people who decide at once, one does.
    pub async fn decide(
        &self,
        id: Uuid,
        state: &str,
        decided_by: Option<Uuid>,
        dismiss_reason: Option<&str>,
    ) -> Result<bool> {
        let updated = sqlx::query(
            "update split_proposals set state = ?, decided_by = ?, decided_at = ?, dismiss_reason = ?
              where id = ? and state = 'open'",
        )
        .bind(state)
        .bind(decided_by)
        .bind(now_rfc3339())
        .bind(dismiss_reason)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// A person rejects an open proposal, with their reason. `false` when it
    /// was no longer open.
    pub async fn reject(&self, id: Uuid, by: Option<Uuid>, reason: &str) -> Result<bool> {
        let now = now_rfc3339();
        let updated = sqlx::query(
            "update split_proposals set state = 'dismissed', decided_by = ?, decided_at = ?,
                    dismiss_reason = ?, rejected_at = ?
              where id = ? and state = 'open'",
        )
        .bind(by)
        .bind(&now)
        .bind(reason)
        .bind(&now)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Note that a typed answer decided nothing. `true` the first time, when
    /// the person is to be told.
    pub async fn mark_unclear(&self, id: Uuid) -> Result<bool> {
        let updated = sqlx::query(
            "update split_proposals set unclear_at = ? where id = ? and unclear_at is null",
        )
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(updated.rows_affected() > 0)
    }

    /// Put a proposal back among the open ones: accepting it failed. Sub-tasks
    /// it already created stay recorded in its entries, so a retry does not
    /// create them again.
    pub async fn reopen(&self, id: Uuid) -> Result<()> {
        sqlx::query(
            "update split_proposals set state = 'open', decided_by = null, decided_at = null
              where id = ? and state = 'accepted'",
        )
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Record the question a person answers.
    pub async fn set_comment(&self, id: Uuid, comment_id: Uuid) -> Result<()> {
        sqlx::query("update split_proposals set comment_id = ? where id = ?")
            .bind(comment_id)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Replace the entries, as JSON: accepting writes each created task back.
    pub async fn set_entries(&self, id: Uuid, entries: &str) -> Result<()> {
        sqlx::query("update split_proposals set entries = ? where id = ?")
            .bind(entries)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
