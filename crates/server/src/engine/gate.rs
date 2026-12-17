//! A blocked task: the answer to its question, and where the task resumes.

use super::answer_route::AnswerReading;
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
    /// read first: it can accept the split, reject it, or leave it open. An
    /// agent the answer mentions, and the status names, takes the next turn.
    pub async fn answer_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Answered> {
        self.answer_with(issue_id, answer, actor, AnswerReading::PERSON)
            .await
    }

    /// Resumes a blocked task with an answer the server worded for a person,
    /// such as the paths a tool folder approved: an open split still reads
    /// it, but an `@` in it is not a mention, so the agent that asked
    /// continues.
    pub(crate) async fn resume_worded_by_server(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        self.answer_with(issue_id, answer, actor, AnswerReading::WORDED)
            .await
            .map(|answered| answered.issue)
    }

    /// An answer read first for a proposed split, then, when it did not settle
    /// the split, resumed as `reading` says.
    async fn answer_with(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
        reading: AnswerReading,
    ) -> Result<Answered> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let split = match answer.trim() {
            "" => None,
            said => self.answer_split(&issue, said, actor).await?,
        };
        let issue = match split {
            Some(_) => IssueService::new(&self.db).get(issue_id).await?,
            None => {
                self.resume_answered_with(issue_id, answer, actor, reading)
                    .await?
            }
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
        self.resume_answered_with(issue_id, answer, actor, AnswerReading::WORDED)
            .await
    }

    /// [`Self::resume_answered`], read as `reading` says: whether an answer to
    /// an agent's question is saved as a memory, and whether its mentions name
    /// who continues.
    pub(crate) async fn resume_answered_with(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
        reading: AnswerReading,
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
        let mut answer_comment = None;
        if answer.is_empty() {
            // Nothing was asked and nothing was said, so there is no pair for the
            // next turn to read. The pin goes now: left in place, the next run
            // would be handed the server's reason beside some older comment.
            IssueService::new(&self.db).unpin_comment(issue_id).await?;
        } else {
            let comment = self
                .write_answer(issue_id, &question, answer, actor, answers)
                .await?;
            answer_comment = Some(comment);
            if asked && reading.remember {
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
        let said = answer_comment.map(|comment| (comment, answer));
        let route = asked && reading.route_mentions;
        self.continue_after_answer(issue_id, restored, asked, asking_run, said, route)
            .await
    }

    /// Refuses to resume a parent whose Blocked is derived from its
    /// sub-tasks: the answers it waits for are theirs.
    pub(super) async fn check_not_blocked_by_sub_tasks(&self, issue: &Issue) -> Result<()> {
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
                replies: None,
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
    pub(super) async fn resume_turns(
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
        let asker = match asking_run {
            Some(run) => RunService::new(&self.db)
                .find(run)
                .await?
                .map(|run| run.agent_id),
            None => None,
        };
        if let Some(asker) = asker {
            self.owe_a_turn(issue_id, asker).await?;
        }
        // An answer nobody is left to read would be lost: start the status
        // again so it is read.
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if asked && self.next_turn_agent(&issue).await?.is_none() {
            self.reset_turns(issue_id, restored).await?;
            if let Some(asker) = asker {
                self.owe_a_turn(issue_id, asker).await?;
            }
        }
        Ok(())
    }

    /// Owe `agent` the next turn: the agent that asked, or one an answer names.
    ///
    /// The queue is only turned when someone else would go first (a person
    /// started an agent out of order, or an answer named an agent after the
    /// one that asked); a request for changes puts the document's order back
    /// (`hand_back_for_rework`), so it restarts from the first agent rather
    /// than from the reviewer who has judged that head. An agent the status no
    /// longer names changes nothing: the document's order stands.
    pub(super) async fn owe_a_turn(&self, issue_id: Uuid, agent: Uuid) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let mut queue: Vec<String> = serde_json::from_str(&issue.turn_queue).unwrap_or_default();
        let Some(place) = self.place_in_queue(&issue, &queue, agent).await? else {
            return Ok(());
        };
        let mut served: Vec<String> = serde_json::from_str(&issue.turn_served).unwrap_or_default();
        let agent_id = agent.to_string();
        if served.contains(&agent_id) {
            served.retain(|id| *id != agent_id);
            IssueService::new(&self.db)
                .set_turn_served(issue_id, &serde_json::json!(served).to_string())
                .await?;
        }
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let Some(next) = self.next_turn_agent(&issue).await? else {
            return Ok(());
        };
        if self.agent_for_name(issue.workspace_id, Some(&next)).await? == Some(agent) {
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
