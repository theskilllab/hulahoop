//! A stored Lumi message row turned into what the service hands out.

use crate::model::LumiMessage;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::lumi_messages::Model;

impl TryFrom<Model> for LumiMessage {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(LumiMessage {
            created_at: stored_time(&row.created_at, "a Lumi message's created_at")?,
            id: row.id,
            workspace_id: row.workspace_id,
            role: row.role,
            body: row.body,
            context: row.context,
            proposal: row.proposal,
            proposal_state: row.proposal_state,
            asked_by: row.asked_by,
            answer_job_id: row.answer_job_id,
            job_id: row.job_id,
            chips: row.chips,
            skipped: row.skipped,
            routine_id: row.routine_id,
            title: row.title,
        })
    }
}
