//! A stored split proposal row turned into what the service hands out.

use super::SplitProposal;
use hulahoop_entity::split_proposals::Model;

impl From<Model> for SplitProposal {
    fn from(row: Model) -> Self {
        SplitProposal {
            id: row.id,
            workspace_id: row.workspace_id,
            issue_id: row.issue_id,
            run_id: row.run_id,
            agent_id: row.agent_id,
            comment_id: row.comment_id,
            reason: row.reason,
            entries: row.entries,
            state: row.state,
            dismiss_reason: row.dismiss_reason,
            decided_by: row.decided_by,
            decided_at: row.decided_at,
            created_at: row.created_at,
            unclear_at: row.unclear_at,
            rejected_at: row.rejected_at,
        }
    }
}
