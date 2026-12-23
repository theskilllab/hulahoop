//! Computed fields of a run, a comment and an approval.

use crate::db;
use crate::decisions::Decision;
use crate::gql::engine;
use crate::mentions::Mention;
use crate::model::*;
use crate::run_log;
use crate::services::{AgentService, DecisionService, ReviewService, RunService};
use crate::transcript::Transcript;
use async_graphql::{ComplexObject, Context};
use chrono::{DateTime, Utc};
use std::path::Path;
use tokio::fs;

#[ComplexObject]
impl Run {
    /// What a decision model read about this run, oldest first: how the turn
    /// ended, whether it needs a person, why it failed. Empty when no decision
    /// model was connected.
    async fn decisions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Decision>> {
        Ok(DecisionService::new(&engine(ctx).db)
            .of_run(self.id)
            .await?)
    }

    /// When a run held in the queue tries again, for the app to word in the
    /// person's own time; null once the run is no longer queued.
    async fn wait_until(&self) -> Option<DateTime<Utc>> {
        if self.status != "queued" {
            return None;
        }
        let at = DateTime::parse_from_rfc3339(self.not_before.as_deref()?).ok()?;
        Some(at.with_timezone(&Utc))
    }

    /// Whether the run is running and waits for the build room it asked for.
    async fn waiting_for_room(&self) -> bool {
        self.waits_for_room()
    }

    async fn flags(&self) -> Vec<String> {
        self.flags_enum()
            .iter()
            .map(|f| f.as_str().to_string())
            .collect()
    }

    /// The diff the review screen renders, read from the artifact the server
    /// wrote. Bounded: a diff is capped at the line limit, so this stays small.
    async fn diff(&self) -> async_graphql::Result<String> {
        let path = Path::new(&self.artifact_dir).join("diff.patch");
        match fs::read_to_string(&path).await {
            Ok(text) => Ok(text),
            Err(_) => Ok(String::new()),
        }
    }

    async fn log(&self, lines: Option<i64>) -> async_graphql::Result<String> {
        let text = run_log::read(Path::new(&self.artifact_dir)).await;
        let limit = lines.unwrap_or(400).clamp(1, 2000) as usize;
        let all: Vec<&str> = text.lines().collect();
        let start = all.len().saturating_sub(limit);
        Ok(all[start..].join("\n"))
    }

    /// The run's transcript after `afterSeq`, normalized across harnesses.
    /// Poll with the returned `lastSeq` while `live` is true.
    async fn transcript(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 0)] after_seq: i64,
    ) -> async_graphql::Result<Transcript> {
        Ok(engine(ctx).run_transcript(self, after_seq).await?)
    }

    async fn reviews(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Review>> {
        Ok(ReviewService::new(&engine(ctx).db).of_run(self.id).await?)
    }

    /// Which adapter ran the turn, so a run list can say `pi` or `claude_code`
    /// without a second round trip to the agent.
    async fn adapter(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        if let Some(adapter) = &self.adapter_snapshot {
            return Ok(adapter.clone());
        }
        let adapter = AgentService::new(&engine(ctx).db)
            .find(self.agent_id)
            .await?
            .map(|agent| agent.adapter);
        Ok(adapter.unwrap_or_else(|| "unknown".to_string()))
    }
}
#[ComplexObject]
impl Comment {
    /// Who wrote it: the agent's name, `Lumi`, or `you` for a person.
    async fn author(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        Ok(engine(ctx)
            .author_name(&self.author_type, self.author_id.as_deref())
            .await?)
    }

    /// The run that wrote it, for an agent's summary, question or verdict.
    async fn run(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Run>> {
        let Some(run_id) = self.run_id else {
            return Ok(None);
        };
        Ok(RunService::new(&engine(ctx).db).find(run_id).await?)
    }

    /// The agents and Lumi the comment named.
    async fn mentions(&self) -> Vec<Mention> {
        serde_json::from_str(&self.mentions).unwrap_or_default()
    }
}

#[ComplexObject]
impl Approval {
    /// The gate flags the human acknowledged when approving this diff.
    async fn flags(&self) -> Vec<String> {
        db::json_list(&self.acknowledged_flags)
    }
}
