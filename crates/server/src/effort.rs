//! A task's effort with its sub-tasks': one row of sums per task and their
//! total.
//!
//! Every run belongs to exactly one task, so this is a read that groups runs
//! by task; nothing is stored and cost control counts each run once as before.

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::runs::Sums;
use crate::services::{IssueLinkService, RunService};
use crate::tasks::IssueStats;
use anyhow::Result;
use async_graphql::SimpleObject;
use std::collections::HashMap;

/// A task's effort: the task itself first, then its sub-tasks in their order.
#[derive(Debug, Clone, SimpleObject)]
pub struct Effort {
    /// The sum of every row.
    pub total: IssueStats,
    pub tasks: Vec<TaskEffort>,
}

/// What one task's own runs took.
#[derive(Debug, Clone, SimpleObject)]
pub struct TaskEffort {
    pub issue: Issue,
    pub stats: IssueStats,
}

impl From<Sums> for IssueStats {
    fn from(sums: Sums) -> Self {
        IssueStats {
            runs: sums.0,
            failed_runs: sums.1,
            turns: sums.2,
            tool_calls: sums.3,
            tokens: sums.4,
            api_equivalent_usd: sums.5,
            active_minutes: sums.6.max(0.0).floor() as i64,
        }
    }
}

/// `a` and `b` added field by field.
fn add(a: Sums, b: Sums) -> Sums {
    (
        a.0 + b.0,
        a.1 + b.1,
        a.2 + b.2,
        a.3 + b.3,
        a.4 + b.4,
        a.5 + b.5,
        a.6 + b.6,
    )
}

impl Engine {
    /// The effort of `issue` and its sub-tasks. The total is added from the
    /// rows' raw sums, so it always equals their sum.
    pub async fn effort_of(&self, issue: &Issue) -> Result<Effort> {
        let subs = IssueLinkService::new(&self.db)
            .sub_tasks_of(&[issue.id])
            .await?;
        let mut issues = vec![issue.clone()];
        issues.extend(subs.into_iter().map(|(_, sub)| sub));
        let ids: Vec<_> = issues.iter().map(|task| task.id).collect();
        let mut sums: HashMap<_, Sums> = RunService::new(&self.db)
            .sums_by_issue(&ids)
            .await?
            .into_iter()
            .collect();
        let mut total = Sums::default();
        let tasks = issues
            .into_iter()
            .map(|task| {
                let own = sums.remove(&task.id).unwrap_or_default();
                total = add(total, own);
                TaskEffort {
                    issue: task,
                    stats: own.into(),
                }
            })
            .collect();
        Ok(Effort {
            total: total.into(),
            tasks,
        })
    }
}
