//! A blocked task: the answer to its question, and where the task resumes.

use super::*;
use crate::db;
use crate::services::comments::NewComment;
use crate::services::{CommentService, IssueLinkService, IssueService, MemoryService, RunService};
use crate::split_proposals::SplitAnswer;

/// What an answer did: the task as it now stands, and, when the question
/// proposed a split, what the answer did to it.
pub struct Answered {
    pub issue: Issue,
    pub split: Option<SplitAnswer>,
}

impl Engine {
    pub async fn resume_issue(&self, issue_id: Uuid, answer: &str) -> Result<Issue> {
        self.resume_issue_as(issue_id, answer, None).await
    }

    /// [`Self::resume_issue`] on behalf of a person, who is named on the answer.
    pub async fn resume_issue_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.answer_as(issue_id, answer, actor)
            .await
            .map(|answered| answered.issue)
    }

    /// A person's answer to a blocked task. An answer to a proposed split is
    /// read first: it can accept the split, reject it, or leave it open.
    pub async fn answer_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Answered> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let split = match answer.trim() {
            "" => None,
            said => self.answer_split(&issue, said, actor).await?,
        };
        let issue = match split {
            Some(_) => IssueService::new(&self.db).get(issue_id).await?,
            None => self.resume_answered(issue_id, answer, actor).await?,
        };
        Ok(Answered { issue, split })
    }

    /// Resumes a blocked task with `answer`, which is not read for meaning:
    /// a split its question proposed is rejected with it as the reason.
    pub(crate) async fn resume_answered(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.resume_answered_with(issue_id, answer, actor, true)
            .await
    }

    /// [`Self::resume_answered`]; an answer to an agent's question is saved
    /// as a memory only when `remember`.
    pub(crate) async fn resume_answered_with(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
        remember: bool,
    ) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum() != IssueStatus::Blocked {
            bail!("the issue is {}, not blocked", issue.status_enum());
        }
        self.check_not_blocked_by_sub_tasks(&issue).await?;
        let pinned_comment = match issue.pinned_comment_id {
            Some(id) => CommentService::new(&self.db).find(id).await?,
            None => None,
        };
        let answers = pinned_comment.as_ref().map(|comment| comment.id);
        let pinned: Option<(String, String, Option<Uuid>)> =
            pinned_comment.map(|comment| (comment.body, comment.author_type, comment.run_id));
        // Only an agent asks a question. What the server pins is its reason for
        // stopping the task, and a person can block a task with no word at all:
        // neither has anything to answer, so resuming needs no answer either.
        let asked = pinned
            .as_ref()
            .is_some_and(|(_, author, _)| author == "agent");
        let asking_run = pinned
            .as_ref()
            .and_then(|(_, _, run)| *run)
            .filter(|_| asked);
        // The server's note on a failed run names the run: resuming starts
        // that agent again, where anything else the server pins starts the
        // status again.
        let failed_run = pinned
            .as_ref()
            .filter(|(_, author, _)| author == "server")
            .and_then(|(_, _, run)| *run);
        let answer = answer.trim();
        if answer.is_empty() && asked {
            bail!("the agent asked a question; answer it to resume the task");
        }
        let question = pinned.map(|(body, _, _)| body).unwrap_or_default();
        // Where the answer sends the task is settled before anything is written:
        // an answer that cannot move the task must not leave a comment behind.
        let restored = hulahoop_core::resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        // An answer that reaches here rejects a split proposed as the
        // question; it is the reason the next planning turn reads.
        if asked {
            self.reject_split_on_answer(issue_id, answer, actor).await?;
        }
        if let Some(failed) = failed_run {
            // The agent is started before anything is written: a start that is
            // refused leaves the task blocked, reason and all, and the person
            // who resumed it is told why.
            IssueService::new(&self.db)
                .set_status(issue_id, restored.as_str(), None, &db::now_rfc3339())
                .await?;
            self.follow_family(issue_id).await;
            if let Err(error) = self.run_failed_turn_again(issue_id, failed).await {
                self.transition(issue_id, IssueEvent::Blocked).await?;
                return Err(error);
            }
        }
        if answer.is_empty() {
            // Nothing was asked and nothing was said, so there is no pair for the
            // next turn to read. The pin goes now: left in place, the next run
            // would be handed the server's reason beside some older comment.
            IssueService::new(&self.db).unpin_comment(issue_id).await?;
        } else {
            let comment = self
                .write_answer(issue_id, &question, answer, actor, answers)
                .await?;
            if asked && remember {
                // Saving a memory never blocks the answer: the task must move.
                if let Err(error) = MemoryService::new(&self.db)
                    .remember_answer(&issue, comment, &question, answer)
                    .await
                {
                    tracing::warn!(%issue_id, "saving the answer as a memory: {error:#}");
                }
            }
        }
        // The question stays pinned until a turn carries it: the pin is what puts
        // the pair in the next run's input, so it retires with the run that reads
        // it (`build_run_spec`), not with the answer that is only half of it.
        IssueService::new(&self.db)
            .set_status(issue_id, restored.as_str(), None, &db::now_rfc3339())
            .await?;
        self.follow_family(issue_id).await;
        if failed_run.is_some() {
            return IssueService::new(&self.db).get(issue_id).await;
        }
        // An answer resumes the status where it stopped: only the asker needs
        // it, so agents that had their turn before the question stay served.
        // Anything else that unblocks a task starts the status again.
        if let Err(error) = self
            .resume_turns(issue_id, restored, asked, asking_run)
            .await
        {
            tracing::warn!(%issue_id, "resuming the turns of the status: {error:#}");
        }
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    hulahoop_core::AuthorType::Server,
                    None,
                    &format!("the answered turn could not start: {error}"),
                    false,
                )
                .await;
        }
        IssueService::new(&self.db).get(issue_id).await
    }

    /// Refuses to resume a parent whose Blocked is derived from its
    /// sub-tasks: the answers it waits for are theirs.
    async fn check_not_blocked_by_sub_tasks(&self, issue: &Issue) -> Result<()> {
        if !self.blocked_by_sub_tasks(issue).await? {
            return Ok(());
        }
        let blocked: Vec<String> = IssueLinkService::new(&self.db)
            .sub_task_standings(issue.id)
            .await?
            .into_iter()
            .filter(|sub| sub.status == IssueStatus::Blocked.as_str())
            .map(|sub| sub.issue_key)
            .collect();
        bail!(
            "{} has sub-tasks, so its status follows from them and it cannot be resumed. \
             Its blocked sub-tasks: {}.",
            issue.issue_key,
            blocked.join(", ")
        )
    }

    /// The person's answer as a comment that names the comment it answers, so
    /// the pair survives later comments.
    pub(crate) async fn write_answer(
        &self,
        issue_id: Uuid,
        question: &str,
        answer: &str,
        actor: Option<Uuid>,
        answers: Option<Uuid>,
    ) -> Result<Uuid> {
        let body = if question.is_empty() {
            format!("Answer: {answer}")
        } else {
            format!("Answer to \"{question}\":\n\n{answer}")
        };
        let author_id = actor.map(|id| id.to_string());
        CommentService::new(&self.db)
            .add(NewComment {
                issue_id,
                author_type: hulahoop_core::AuthorType::Human.as_str(),
                author_id: author_id.as_deref(),
                body: &body,
                pinned: false,
                run_id: None,
                answers,
            })
            .await
    }

    /// Set up the turns of the status an answered task returns to.
    ///
    /// The turn state was kept through Blocked, so an answer to an agent's
    /// question carries on from it. A resume with no question starts the status
    /// again with a fresh count: after a turn limit or a stalled handover the
    /// kept state would only block the task again or start nobody. A kept queue
    /// that is empty predates keeping it, and starts again too.
    async fn resume_turns(
        &self,
        issue_id: Uuid,
        restored: IssueStatus,
        asked: bool,
        asking_run: Option<Uuid>,
    ) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        if !asked || queue.is_empty() {
            self.reset_turns(issue_id, restored).await?;
        }
        if let Some(run) = asking_run {
            self.owe_the_asker_a_turn(issue_id, run).await?;
        }
        // An answer nobody is left to read would be lost: start the status
        // again so it is read.
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if asked && self.next_turn_agent(&issue).await?.is_none() {
            self.reset_turns(issue_id, restored).await?;
            if let Some(run) = asking_run {
                self.owe_the_asker_a_turn(issue_id, run).await?;
            }
        }
        Ok(())
    }

    /// Owe the agent behind `asking_run` the next turn.
    ///
    /// The queue is only turned when someone else would go first (a person
    /// started an agent out of order): left in the document's order, a later
    /// request for changes restarts from the first agent rather than from the
    /// reviewer who has judged that head. An agent the status no longer names
    /// changes nothing: the document's order stands.
    async fn owe_the_asker_a_turn(&self, issue_id: Uuid, asking_run: Uuid) -> Result<()> {
        let Some(asking) = RunService::new(&self.db).find(asking_run).await? else {
            return Ok(());
        };
        let asker = asking.agent_id;
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let mut queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let Some(place) = self.place_in_queue(&issue, &queue, asker).await? else {
            return Ok(());
        };
        let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        let asker_id = asker.to_string();
        if served.contains(&asker_id) {
            served.retain(|id| *id != asker_id);
            IssueService::new(&self.db)
                .set_turn_served(issue_id, &serde_json::json!(served).to_string())
                .await?;
        }
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let Some(next) = self.next_turn_agent(&issue).await? else {
            return Ok(());
        };
        if self.agent_for_name(issue.workspace_id, Some(&next)).await? == Some(asker) {
            return Ok(());
        }
        queue.rotate_left(place);
        IssueService::new(&self.db)
            .set_turn_queue(issue_id, &serde_json::json!(queue).to_string())
            .await
    }

    /// Where `agent` stands in `queue`, by the name the document gives it.
    async fn place_in_queue(
        &self,
        issue: &Issue,
        queue: &[String],
        agent: Uuid,
    ) -> Result<Option<usize>> {
        for (index, name) in queue.iter().enumerate() {
            if self.agent_for_name(issue.workspace_id, Some(name)).await? == Some(agent) {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
}
