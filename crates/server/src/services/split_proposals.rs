//! Splits a planning turn proposed: a list of sub-tasks a person accepts
//! whole or not at all. A proposal is not sub-tasks until it is accepted.
//!
//! This is storage. What proposing, accepting and rejecting one does is
//! decided in `split_proposals.rs` at the crate's root.

use crate::db::{now_rfc3339, Db};
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::SplitProposals;
use hulahoop_entity::split_proposals::{ActiveModel, Column};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

mod rows;

/// One proposed split, as stored. `entries` is the JSON list of sub-tasks in
/// starting order.
#[derive(Debug, Clone)]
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
        // `state` is left to its default, `open`.
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(new.workspace_id),
            issue_id: Set(new.issue_id),
            run_id: Set(Some(new.run_id)),
            agent_id: Set(Some(new.agent_id)),
            reason: Set(new.reason.to_string()),
            entries: Set(new.entries.to_string()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        SplitProposals::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// One proposal. An error when there is no such proposal.
    pub async fn get(&self, id: Uuid) -> Result<SplitProposal> {
        SplitProposals::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(SplitProposal::from)
            .ok_or_else(|| anyhow!("no such split proposal: {id}"))
    }

    /// The proposal a run filed, if any.
    pub async fn for_run(&self, run_id: Uuid) -> Result<Option<SplitProposal>> {
        let row = SplitProposals::find()
            .filter(Column::RunId.eq(run_id))
            .one(&self.db.orm)
            .await?;
        Ok(row.map(SplitProposal::from))
    }

    /// The task's open proposal, newest first when there are several.
    pub async fn open_of(&self, issue_id: Uuid) -> Result<Option<SplitProposal>> {
        let row = SplitProposals::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::State.eq("open"))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .one(&self.db.orm)
            .await?;
        Ok(row.map(SplitProposal::from))
    }

    /// The task's newest proposal, whatever its state.
    pub async fn newest_of(&self, issue_id: Uuid) -> Result<Option<SplitProposal>> {
        let row = SplitProposals::find()
            .filter(Column::IssueId.eq(issue_id))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .one(&self.db.orm)
            .await?;
        Ok(row.map(SplitProposal::from))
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
        let updated = SplitProposals::update_many()
            .col_expr(Column::State, Expr::val(state))
            .col_expr(Column::DecidedBy, Expr::val(decided_by))
            .col_expr(Column::DecidedAt, Expr::val(now_rfc3339()))
            .col_expr(Column::DismissReason, Expr::val(dismiss_reason))
            .filter(Column::Id.eq(id))
            .filter(Column::State.eq("open"))
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// A person rejects an open proposal, with their reason. `false` when it
    /// was no longer open.
    pub async fn reject(&self, id: Uuid, by: Option<Uuid>, reason: &str) -> Result<bool> {
        let now = now_rfc3339();
        let updated = SplitProposals::update_many()
            .col_expr(Column::State, Expr::val("dismissed"))
            .col_expr(Column::DecidedBy, Expr::val(by))
            .col_expr(Column::DecidedAt, Expr::val(now.as_str()))
            .col_expr(Column::DismissReason, Expr::val(reason))
            .col_expr(Column::RejectedAt, Expr::val(now.as_str()))
            .filter(Column::Id.eq(id))
            .filter(Column::State.eq("open"))
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Note that a typed answer decided nothing. `true` the first time, when
    /// the person is to be told.
    pub async fn mark_unclear(&self, id: Uuid) -> Result<bool> {
        let updated = SplitProposals::update_many()
            .col_expr(Column::UnclearAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::UnclearAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(updated.rows_affected > 0)
    }

    /// Put a proposal back among the open ones: accepting it failed. Sub-tasks
    /// it already created stay recorded in its entries, so a retry does not
    /// create them again.
    pub async fn reopen(&self, id: Uuid) -> Result<()> {
        SplitProposals::update_many()
            .col_expr(Column::State, Expr::val("open"))
            .col_expr(Column::DecidedBy, Expr::val(Option::<Uuid>::None))
            .col_expr(Column::DecidedAt, Expr::val(Option::<String>::None))
            .filter(Column::Id.eq(id))
            .filter(Column::State.eq("accepted"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Record the question a person answers.
    pub async fn set_comment(&self, id: Uuid, comment_id: Uuid) -> Result<()> {
        SplitProposals::update_many()
            .col_expr(Column::CommentId, Expr::val(comment_id))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace the entries, as JSON: accepting writes each created task back.
    pub async fn set_entries(&self, id: Uuid, entries: &str) -> Result<()> {
        SplitProposals::update_many()
            .col_expr(Column::Entries, Expr::val(entries))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
