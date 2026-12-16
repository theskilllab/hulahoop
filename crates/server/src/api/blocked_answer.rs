//! The question a task was blocked on and the answer to it, as a run is
//! handed them (`blocked_answer`).

use crate::engine::Engine;
use crate::mentions::Mention;
use crate::model::{Comment, Issue, Run};
use crate::services::{AgentService, CommentService, IssueService, RunService};
use hulahoop_core::runspec::{named_in_answer_note, BlockedAnswer, OWN_QUESTION_NOTE};
use uuid::Uuid;

/// The pair the run reads, when the task has a pinned question with an answer.
///
/// A question stays pinned until a run carries it. The status a task returns
/// to after an answer is the one it left, so the pin, not the status, is what
/// says this turn has a question and an answer to read. When the answer named
/// another agent to go first, both it and the asker read the pair, so the pin
/// stays until the asker has been handed it, or is no longer owed a turn.
pub(crate) async fn hand_over(
    engine: &Engine,
    issue: &Issue,
    run: &Run,
) -> anyhow::Result<Option<BlockedAnswer>> {
    let Some(pinned) = issue.pinned_comment_id else {
        return Ok(None);
    };
    let Some(question) = CommentService::new(&engine.db).find(pinned).await? else {
        return Ok(None);
    };
    let asker = match question.run_id {
        Some(asking_run) => RunService::new(&engine.db)
            .find(asking_run)
            .await?
            .map(|asking| asking.agent_id),
        None => None,
    };
    let answered = CommentService::new(&engine.db)
        .answer_to(question.id)
        .await?;
    let answer = match &answered {
        Some(comment) => Some(comment.body.clone()),
        // An answer written before answers named their question.
        None => {
            CommentService::new(&engine.db)
                .latest_from_a_person(issue.id)
                .await?
        }
    };
    let Some(answer) = answer else {
        return Ok(None);
    };
    let owed = asker_owed(engine, issue, asker).await?;
    let note = note_for(engine, asker, owed, answered.as_ref(), run.agent_id).await?;
    let own_question = asker == Some(run.agent_id);
    // The pair is handed over once to each agent it concerns. A run that
    // re-reads its spec after a runner restart is rebuilt without it, which is
    // the price of keeping the question in the comments a person reads rather
    // than on the run row.
    if own_question || !owed {
        IssueService::new(&engine.db)
            .unpin_comment(issue.id)
            .await?;
    }
    Ok(Some(BlockedAnswer {
        question: question.body,
        answer,
        note,
    }))
}

/// How the pair concerns the agent reading it: the asker is told to carry on
/// from where it stopped, an agent the answer names that it goes first. The
/// second note is only true while the asker still has a turn coming: an answer
/// sent on without a turn served the asker, and promises it nothing.
async fn note_for(
    engine: &Engine,
    asker: Option<Uuid>,
    asker_owed: bool,
    answer: Option<&Comment>,
    reader: Uuid,
) -> anyhow::Result<String> {
    let Some(asker) = asker else {
        return Ok(String::new());
    };
    if asker == reader {
        return Ok(OWN_QUESTION_NOTE.to_string());
    }
    let reader_id = reader.to_string();
    let named =
        asker_owed && answer.is_some_and(|comment| mentions_agent(&comment.mentions, &reader_id));
    if !named {
        return Ok(String::new());
    }
    let asker = AgentService::new(&engine.db)
        .find(asker)
        .await?
        .map(|agent| agent.name)
        .unwrap_or_else(|| "the agent that asked".into());
    Ok(named_in_answer_note(&asker))
}

/// Whether a comment's stored mentions name the agent `agent_id`.
fn mentions_agent(mentions: &str, agent_id: &str) -> bool {
    serde_json::from_str::<Vec<Mention>>(mentions)
        .unwrap_or_default()
        .iter()
        .any(|mention| mention.kind == "agent" && mention.id == agent_id)
}

/// Whether the agent that asked still has a turn coming in the task's status.
async fn asker_owed(engine: &Engine, issue: &Issue, asker: Option<Uuid>) -> anyhow::Result<bool> {
    let Some(asker) = asker else {
        return Ok(false);
    };
    let served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
    if served.contains(&asker.to_string()) {
        return Ok(false);
    }
    engine.status_names_agent(issue, asker).await
}
