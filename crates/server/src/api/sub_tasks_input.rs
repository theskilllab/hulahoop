//! The sub-tasks a parent's run reads: a person sent the parent back to
//! planning, and the turn plans only what has not started.

use crate::engine::Engine;
use crate::services::{IssueLinkService, RepoService};
use hulahoop_core::runspec::SubTaskInput;
use uuid::Uuid;

/// The task's sub-tasks in order; empty when it has none.
pub(super) async fn run_sub_tasks(
    engine: &Engine,
    issue_id: Uuid,
) -> anyhow::Result<Vec<SubTaskInput>> {
    let links = IssueLinkService::new(&engine.db);
    let repos = RepoService::new(&engine.db);
    let mut listed = Vec::new();
    for (_, sub) in links.sub_tasks_of(&[issue_id]).await? {
        let repository = match sub.repo_id {
            Some(id) => repos.find(id).await?.map(|repo| repo.name),
            None => None,
        };
        listed.push(SubTaskInput {
            started: links.has_started(sub.id).await?,
            key: sub.issue_key,
            title: sub.title,
            status: sub.status,
            repository,
        });
    }
    Ok(listed)
}
