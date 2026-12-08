//! The parent a sub-task's run reads: its goal and plan, so a sub-task's own
//! description covers only its part.

use super::run_plan;
use crate::engine::Engine;
use crate::services::{IssueLinkService, IssueService};
use hulahoop_core::runspec::PartOfInput;
use uuid::Uuid;

/// The parent of the task, when it is a sub-task.
pub(super) async fn run_part_of(
    engine: &Engine,
    issue_id: Uuid,
) -> anyhow::Result<Option<PartOfInput>> {
    let Some(parent) = IssueLinkService::new(&engine.db)
        .parent_of(issue_id)
        .await?
    else {
        return Ok(None);
    };
    let parent = IssueService::new(&engine.db).get(parent).await?;
    let plan = run_plan(engine, parent.id).await?;
    Ok(Some(PartOfInput {
        key: parent.issue_key,
        title: parent.title,
        body: parent.body,
        plan: plan.map(|plan| plan.content),
    }))
}
