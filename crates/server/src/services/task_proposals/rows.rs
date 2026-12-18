//! Stored proposal rows turned into what the service hands out.

use super::{Listed, TaskProposal};
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::task_proposals::Model;
use sea_orm::FromQueryResult;
use uuid::Uuid;

/// A proposal as `listed()` reads it: the row and the names it is read by.
#[derive(FromQueryResult)]
pub(super) struct ListedRow {
    id: Uuid,
    workspace_id: Uuid,
    project_id: Option<Uuid>,
    issue_id: Option<Uuid>,
    run_id: Option<Uuid>,
    agent_id: Option<Uuid>,
    title: String,
    body: String,
    reason: String,
    state: String,
    task_id: Option<Uuid>,
    decided_by: Option<Uuid>,
    decided_at: Option<String>,
    created_at: String,
    proposed_by: Option<String>,
    from_key: Option<String>,
    from_title: Option<String>,
    task_key: Option<String>,
    task_title: Option<String>,
}

impl TryFrom<Model> for TaskProposal {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(TaskProposal {
            decided_at: row
                .decided_at
                .map(|text| stored_time(&text, "a proposal's decided_at"))
                .transpose()?,
            created_at: stored_time(&row.created_at, "a proposal's created_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            project_id: row.project_id,
            issue_id: row.issue_id,
            run_id: row.run_id,
            agent_id: row.agent_id,
            title: row.title,
            body: row.body,
            reason: row.reason,
            state: row.state,
            task_id: row.task_id,
            decided_by: row.decided_by,
        })
    }
}

impl TryFrom<ListedRow> for Listed {
    type Error = anyhow::Error;

    fn try_from(row: ListedRow) -> Result<Self> {
        let proposal = Model {
            id: row.id,
            workspace_id: row.workspace_id,
            project_id: row.project_id,
            issue_id: row.issue_id,
            run_id: row.run_id,
            agent_id: row.agent_id,
            title: row.title,
            body: row.body,
            reason: row.reason,
            state: row.state,
            task_id: row.task_id,
            decided_by: row.decided_by,
            decided_at: row.decided_at,
            created_at: row.created_at,
        };
        Ok(Listed {
            proposal: proposal.try_into()?,
            proposed_by: row.proposed_by,
            from_key: row.from_key,
            from_title: row.from_title,
            task_key: row.task_key,
            task_title: row.task_title,
        })
    }
}
