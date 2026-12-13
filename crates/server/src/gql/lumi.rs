//! Lumi through GraphQL: asking it, and what a question's job read and did,
//! from the calls it made as the asking person.

use super::{actor, engine, routines, signed_in};
use crate::mcp::effects;
use crate::model::LumiMessage;
use crate::routines::routine::Routine;
use crate::services::mcp_calls::Touch;
use crate::services::{McpCallService, MemberService};
use async_graphql::{ComplexObject, Context, SimpleObject};
use uuid::Uuid;

mod actions;
mod sources;

use actions::LumiSkipped;
pub(super) use actions::{undo, LumiAction};
use sources::LumiArtifactSource;

/// How many sources an answer lists.
const MOST_SOURCES: usize = 8;

/// A task Lumi read.
#[derive(SimpleObject)]
pub struct LumiSource {
    pub issue_id: Uuid,
    pub key: String,
    pub title: String,
}

impl From<Touch> for LumiSource {
    fn from(touch: Touch) -> Self {
        Self {
            issue_id: touch.issue_id,
            key: touch.key,
            title: touch.title,
        }
    }
}

/// `askLumi`: only a member of the workspace may ask, since Lumi then reads
/// with that person's access.
pub(super) async fn ask(
    ctx: &Context<'_>,
    workspace_id: Uuid,
    text: &str,
    context: Option<&str>,
) -> async_graphql::Result<LumiMessage> {
    let user = signed_in(ctx)?;
    let engine = engine(ctx);
    if !MemberService::new(&engine.db)
        .is_member(workspace_id, user)
        .await?
    {
        return Err("you are not a member of this workspace".into());
    }
    engine
        .ask_lumi(workspace_id, text, context, user)
        .await
        .map_err(|e| async_graphql::Error::new(e.to_string()))
}

#[ComplexObject]
impl LumiMessage {
    /// On a question: the task Lumi is reading while it answers; null once
    /// it has answered.
    async fn reading(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<LumiSource>> {
        let Some(job) = self.answer_job_id else {
            return Ok(None);
        };
        let calls = McpCallService::new(&engine(ctx).db);
        Ok(calls.reading_of_job(job).await?.map(LumiSource::from))
    }

    /// On an answer: the tasks Lumi read for it, first read first.
    async fn sources(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<LumiSource>> {
        let Some(job) = self.job_id else {
            return Ok(Vec::new());
        };
        let touched = McpCallService::new(&engine(ctx).db)
            .touched_by_job(job)
            .await?;
        let mut sources: Vec<LumiSource> = Vec::new();
        for touch in touched {
            let fresh = !sources.iter().any(|seen| seen.issue_id == touch.issue_id);
            if fresh && effects::reads(&touch.tool) {
                sources.push(touch.into());
            }
            if sources.len() == MOST_SOURCES {
                break;
            }
        }
        Ok(sources)
    }

    /// On an answer: the artifacts Lumi read for it, first read first.
    async fn artifact_sources(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<LumiArtifactSource>> {
        Ok(sources::artifacts_of(&engine(ctx).db, self).await?)
    }

    /// On an answer: the changes its job made or tried to make, oldest
    /// first.
    async fn actions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<LumiAction>> {
        Ok(actions::of_message(&engine(ctx).db, self, actor(ctx)).await?)
    }

    /// On an answer: quick replies the person can pick.
    async fn chips(&self) -> async_graphql::Result<Vec<String>> {
        Ok(actions::chips_of(self)?)
    }

    /// On an answer: what Lumi chose not to do, with its reasons.
    async fn skipped(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<LumiSkipped>> {
        Ok(actions::skipped_of(&engine(ctx).db, self).await?)
    }

    /// On an answer: the routines its job made, deleted ones too, for the
    /// panel's routine card.
    async fn created_routines(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Routine>> {
        routines::created_by(ctx, self.job_id).await
    }
}

/// `Issue.lumiActions`: the changes Lumi made on the task.
pub(super) async fn on_task(
    ctx: &Context<'_>,
    issue: Uuid,
) -> async_graphql::Result<Vec<LumiAction>> {
    Ok(actions::on_task(&engine(ctx).db, issue, actor(ctx)).await?)
}
