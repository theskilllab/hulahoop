//! Why a blocked task is stuck, as the Inbox row shows it: the decision
//! model's reading of the failed run whose note is pinned. Shown only.

use super::engine;
use crate::decision;
use crate::model::Issue;
use crate::services::RunReadingService;
use crate::stuck;
use async_graphql::{Context, SimpleObject};
use hulahoop_core::IssueStatus;

/// The decision model's reading of why a task's run failed.
#[derive(SimpleObject)]
pub struct StuckReason {
    /// What happened, in Hulahoop's words for the cause the model chose.
    pub text: String,
    /// The line of the run's output the model chose, redacted, verbatim.
    pub quote: String,
    /// Where the line was: `error`, `setup_log` or `output`.
    pub quote_from: String,
    /// What a person can do, when the model was sure of it.
    pub action: Option<String>,
    /// The model's short name, such as "Jev".
    pub reader: String,
    pub probability: f64,
}

/// The reading of `issue`'s pinned failed run, while the task is blocked on
/// it; none otherwise.
pub(super) async fn reason(
    ctx: &Context<'_>,
    issue: &Issue,
) -> async_graphql::Result<Option<StuckReason>> {
    // Most tasks in a list are not blocked; they need no query.
    if issue.status_enum() != IssueStatus::Blocked {
        return Ok(None);
    }
    let reading = RunReadingService::new(&engine(ctx).db)
        .of_blocked_issue(issue.id)
        .await?;
    Ok(reading.map(|reading| StuckReason {
        text: stuck::cause_sentence(&reading.cause).to_string(),
        action: reading
            .action
            .as_deref()
            .and_then(stuck::action_sentence)
            .map(str::to_string),
        reader: decision::short_name(&reading.model).to_string(),
        quote: reading.quote,
        quote_from: reading.quote_from,
        probability: reading.probability,
    }))
}
