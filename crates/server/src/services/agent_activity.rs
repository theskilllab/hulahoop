//! An agent's activity log: a time and a sentence per step of its turns,
//! worded from rows Hulahoop already keeps (runs, the agent's comments and
//! the finished `open_pr` jobs). Nothing is written for it.

mod moments;
mod words;

use crate::db::Db;
use anyhow::Result;
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{Comments, Runs};
use hulahoop_entity::{comments, issues, runs};
use moments::{julianday, Moment};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, Order, QueryFilter, QueryOrder, QuerySelect, RelationTrait,
};
use std::collections::HashMap;
use uuid::Uuid;
use words::{AgentNote, RunFacts};

/// The most lines one call reads.
const MAX_LIMIT: i64 = 200;

/// One line of an agent's activity log.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct ActivityLine {
    /// `<run id>:start`, `<run id>:end` or `pull:<job id>`.
    pub id: String,
    pub at: DateTime<Utc>,
    /// picked_up, pull_request, finished, asked, failed, timed_out or stopped.
    pub kind: String,
    pub text: String,
    /// True for a failed or timed-out turn's line.
    pub failed: bool,
    pub run_id: Uuid,
    /// The run's status now; the transcript needs it.
    pub run_status: String,
    pub issue_key: String,
}

/// One page of the log, newest first, and whether older lines exist.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
#[graphql(name = "AgentActivity")]
pub struct ActivityPage {
    pub lines: Vec<ActivityLine>,
    pub more: bool,
}

/// Reads an agent's activity log.
pub struct AgentActivityService<'a> {
    db: &'a Db,
}

impl<'a> AgentActivityService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The agent's lines older than `before`, newest first, at most `limit`
    /// (clamped to 1..=200). An agent outside `workspace_id` gives nothing.
    pub async fn page(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        before: Option<DateTime<Utc>>,
        limit: i64,
    ) -> Result<ActivityPage> {
        let limit = limit.clamp(1, MAX_LIMIT);
        let mut moments =
            moments::read(&self.db.orm, agent_id, workspace_id, before, limit + 1).await?;
        let more = moments.len() as i64 > limit;
        moments.truncate(limit as usize);
        let mut run_ids: Vec<Uuid> = moments.iter().map(|moment| moment.run_id).collect();
        run_ids.sort();
        run_ids.dedup();
        let runs = self.runs(&run_ids).await?;
        let notes = self.notes(&run_ids).await?;
        let lines = moments
            .iter()
            .filter_map(|moment| line(moment, runs.get(&moment.run_id)?, &notes))
            .collect();
        Ok(ActivityPage { lines, more })
    }

    /// The facts of the page's runs, by id.
    async fn runs(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, RunFacts>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = Runs::find()
            .select_only()
            .columns([
                runs::Column::Id,
                runs::Column::Status,
                runs::Column::Summary,
                runs::Column::Error,
                runs::Column::FailureCategory,
                runs::Column::Additions,
                runs::Column::Deletions,
            ])
            .column(issues::Column::IssueKey)
            .column(issues::Column::Title)
            .join(JoinType::InnerJoin, runs::Relation::Issues.def())
            .filter(runs::Column::Id.is_in(ids.iter().copied()))
            .into_model::<RunFacts>()
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(|run| (run.id, run)).collect())
    }

    /// The agent comments of the page's runs, oldest first.
    async fn notes(&self, ids: &[Uuid]) -> Result<Vec<AgentNote>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = Comments::find()
            .select_only()
            .column(comments::Column::RunId)
            .column(comments::Column::Pinned)
            .column(comments::Column::Body)
            .filter(comments::Column::AuthorType.eq("agent"))
            .filter(comments::Column::RepliesToCommentId.is_null())
            .filter(comments::Column::RunId.is_in(ids.iter().copied()))
            .order_by(
                julianday(Expr::col(comments::Column::CreatedAt)),
                Order::Asc,
            )
            .order_by(Expr::cust("rowid"), Order::Asc)
            .into_tuple::<(Uuid, i64, String)>()
            .all(&self.db.orm)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(run_id, pinned, body)| AgentNote {
                run_id,
                pinned: pinned != 0,
                body,
            })
            .collect())
    }
}

/// The line a moment gives; `None` when its run's state gives none.
fn line(moment: &Moment, run: &RunFacts, notes: &[AgentNote]) -> Option<ActivityLine> {
    let (id, kind, text, failed) = match (moment.arm.as_str(), moment.job_id) {
        ("start", _) => (
            format!("{}:start", run.id),
            "picked_up",
            words::picked_up(run),
            false,
        ),
        ("pull", Some(job)) => (
            format!("pull:{job}"),
            "pull_request",
            words::pull_request(moment.pr_number?, moment.first, run),
            false,
        ),
        ("end", _) => {
            let mine: Vec<&AgentNote> = notes.iter().filter(|n| n.run_id == run.id).collect();
            let ending = words::ending(run, &mine)?;
            (
                format!("{}:end", run.id),
                ending.kind,
                ending.text,
                ending.failed,
            )
        }
        _ => return None,
    };
    Some(ActivityLine {
        id,
        at: moment.at,
        kind: kind.to_string(),
        text,
        failed,
        run_id: run.id,
        run_status: run.status.clone(),
        issue_key: run.issue_key.clone(),
    })
}

#[cfg(test)]
mod tests;
