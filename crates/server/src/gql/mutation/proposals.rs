//! Proposed tasks and splits.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::proposals::ProposalOutcome;
use crate::gql::{proposals, splits};
use crate::model::*;

/// Accepting and dismissing proposed tasks, and accepting or rejecting a split.
#[derive(Default)]
pub(in crate::gql) struct ProposalMutations;

#[Object]
impl ProposalMutations {
    /// Accept the split the task waits on: its sub-tasks are filed in order.
    async fn accept_split(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        Box::pin(splits::accept(ctx, issue_id)).await
    }

    /// Accept proposed tasks: each is filed in Backlog in the project it came
    /// from, at `priority` (medium when left out). One outcome per id, in order.
    async fn accept_proposals(
        &self,
        ctx: &Context<'_>,
        ids: Vec<Uuid>,
        priority: Option<String>,
    ) -> async_graphql::Result<Vec<ProposalOutcome>> {
        Box::pin(proposals::accept(ctx, ids, priority)).await
    }

    /// Dismiss proposed tasks; they are kept, so the same idea is not proposed
    /// again. One outcome per id, in order.
    async fn dismiss_proposals(
        &self,
        ctx: &Context<'_>,
        ids: Vec<Uuid>,
    ) -> async_graphql::Result<Vec<ProposalOutcome>> {
        proposals::dismiss(ctx, ids).await
    }

    /// Reject the split the task waits on; the next planning turn reads why.
    async fn reject_split(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        reason: Option<String>,
    ) -> async_graphql::Result<Issue> {
        Box::pin(splits::reject(ctx, issue_id, reason)).await
    }
}
