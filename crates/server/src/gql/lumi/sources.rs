//! The artifacts an answer was read from, for `LumiMessage.artifactSources`.

use super::MOST_SOURCES;
use crate::db::Db;
use crate::model::LumiMessage;
use crate::services::mcp_calls::ArtifactTouch;
use crate::services::{IssueService, McpCallService, MilestoneService, ProjectService};
use anyhow::Result;
use async_graphql::SimpleObject;
use uuid::Uuid;

/// An artifact Lumi read.
#[derive(SimpleObject)]
pub struct LumiArtifactSource {
    pub artifact_id: Uuid,
    pub title: String,
    /// What keeps it: the milestone's title, else the task's key, else the
    /// project's name; empty when nothing does.
    pub attached_to: String,
}

/// The artifacts the answer's job read, each once, first read first.
/// Lumi can read in any workspace of the asker, but an answer is shown to
/// every member of its own workspace, so an artifact of another one is left
/// out: its title would leak, and its link would open nothing there.
pub(super) async fn artifacts_of(
    db: &Db,
    message: &LumiMessage,
) -> Result<Vec<LumiArtifactSource>> {
    let Some(job) = message.job_id else {
        return Ok(Vec::new());
    };
    let touches = McpCallService::new(db).artifacts_read_by_job(job).await?;
    let mut kept: Vec<ArtifactTouch> = Vec::new();
    for touch in touches {
        let seen = kept.iter().any(|k| k.artifact_id == touch.artifact_id);
        if !seen && touch.workspace_id == message.workspace_id {
            kept.push(touch);
        }
        if kept.len() == MOST_SOURCES {
            break;
        }
    }
    let mut sources = Vec::with_capacity(kept.len());
    for touch in kept {
        sources.push(LumiArtifactSource {
            attached_to: attached_to(db, &touch).await?,
            artifact_id: touch.artifact_id,
            title: touch.title,
        });
    }
    Ok(sources)
}

/// The milestone's title, else the task's key, else the project's name, else
/// empty. An owner deleted since falls through to the next.
async fn attached_to(db: &Db, touch: &ArtifactTouch) -> Result<String> {
    if let Some(id) = touch.milestone_id {
        if let Some(milestone) = MilestoneService::new(db).find(id).await? {
            return Ok(milestone.title);
        }
    }
    if let Some(id) = touch.issue_id {
        if let Some(issue) = IssueService::new(db).find(id).await? {
            return Ok(issue.issue_key);
        }
    }
    if let Some(id) = touch.project_id {
        if let Some(project) = ProjectService::new(db).find(id).await? {
            return Ok(project.name);
        }
    }
    Ok(String::new())
}
