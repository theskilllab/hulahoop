//! A person answers an agent's question and sends the task on without a turn:
//! the agent that asked does not run, the answer stays on the task for the
//! next agent to read, and the task goes where the asker's finished turn
//! would have sent it.
//!
//! The pin is left in place: it is what hands the question and its answer to
//! the next run built (`blocked_answer::hand_over`), which then retires it.

use super::*;
use crate::db;
use crate::model::Comment;
use crate::services::{AgentService, CommentService, IssueService, MemoryService, RunService};

/// What sending an answered task on would do, shown before the person chooses.
#[derive(Debug, Clone, async_graphql::SimpleObject)]
pub struct SendOnOffer {
    /// The agent that asked, by name: it will not run.
    pub asker: String,
    /// The agent that starts; none when the task goes to a person or nobody
    /// answers to the name.
    pub next_agent: Option<String>,
    /// The status the task will be in, as written for people ("In review").
    pub status: String,
}

/// A task that can be sent on: the question it waits on, the agent that asked
/// it and the status it returns to.
struct Ready {
    question: Comment,
    asker: Uuid,
    restored: IssueStatus,
}

impl Engine {
    /// What [`Self::send_on_as`] would do on `issue`; `None` when it would be
    /// refused.
    pub async fn send_on_offer(&self, issue: &Issue) -> Result<Option<SendOnOffer>> {
        let Ok(ready) = self.ready_to_send_on(issue).await else {
            return Ok(None);
        };
        let asker = AgentService::new(&self.db)
            .find(ready.asker)
            .await?
            .map(|agent| agent.name)
            .unwrap_or_else(|| "the agent that asked".into());
        if self.is_parent(issue.id).await? {
            let status = self
                .derived_status(issue.id)
                .await?
                .unwrap_or(ready.restored);
            return Ok(Some(SendOnOffer {
                asker,
                next_agent: None,
                status: status.title().to_string(),
            }));
        }
        let next_agent = self
            .agent_after_turn(issue, ready.restored, ready.asker)
            .await?
            .map(|agent| agent.name);
        let status = self
            .status_after_turn(issue, ready.restored, ready.asker)
            .await?;
        Ok(Some(SendOnOffer {
            asker,
            next_agent,
            status: status.title().to_string(),
        }))
    }

    /// A person's answer to an agent's question, kept on the task for the next
    /// agent while the asker's turn counts as taken. Refused, writing nothing,
    /// unless the task waits on an agent's question that only needs an answer.
    pub async fn send_on_as(
        &self,
        issue_id: Uuid,
        answer: &str,
        actor: Option<Uuid>,
    ) -> Result<Issue> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let answer = answer.trim();
        if answer.is_empty() {
            bail!("an answer needs words");
        }
        let ready = self.ready_to_send_on(&issue).await?;
        let comment = self
            .write_answer(
                issue_id,
                &ready.question.body,
                answer,
                actor,
                Some(ready.question.id),
            )
            .await?;
        self.keep_answer_mentions(&issue, comment, answer).await;
        // Saving a memory never blocks the answer: the task must move.
        if let Err(error) = MemoryService::new(&self.db)
            .remember_answer(&issue, comment, &ready.question.body, answer)
            .await
        {
            tracing::warn!(%issue_id, "saving the answer as a memory: {error:#}");
        }
        let asker = self
            .author_name("agent", Some(&ready.asker.to_string()))
            .await?;
        self.comment(
            issue_id,
            hulahoop_core::AuthorType::Server,
            None,
            &format!(
                "{asker} did not run: the answer was sent on without a turn, for the next agent to read."
            ),
            false,
        )
        .await?;
        IssueService::new(&self.db)
            .set_status(issue_id, ready.restored.as_str(), None, &db::now_rfc3339())
            .await?;
        self.follow_family(issue_id).await;
        self.advance_after_turn(issue_id, ready.asker).await?;
        IssueService::new(&self.db).get(issue_id).await
    }

    /// Whether `issue` can be sent on, and with what; the refusal in words
    /// when it cannot. Writes nothing.
    async fn ready_to_send_on(&self, issue: &Issue) -> Result<Ready> {
        if issue.status_enum() != IssueStatus::Blocked {
            bail!("the issue is {}, not blocked", issue.status_enum());
        }
        self.check_not_blocked_by_sub_tasks(issue).await?;
        if issue.onboards_repo_id.is_some() {
            // Handing the turn on would send a setup task to review instead
            // of finishing the setup.
            bail!(
                "{} sets up a repository; answer the question so the setup goes on",
                issue.issue_key
            );
        }
        let question = match issue.pinned_comment_id {
            Some(id) => CommentService::new(&self.db).find(id).await?,
            None => None,
        };
        let Some(question) = question.filter(|comment| comment.author_type == "agent") else {
            bail!("nothing was asked; resume the task, or use pass_turn for a stopped turn");
        };
        let asking_run = match question.run_id {
            Some(run) => RunService::new(&self.db).find(run).await?,
            None => None,
        };
        let Some(asking_run) = asking_run else {
            bail!("the agent that asked is not known; answer the question to resume the task");
        };
        if self.split_waited_on(issue).await?.is_some() {
            bail!("the question proposes a split; accept or reject the split");
        }
        if !self.open_repository_choice(issue).await?.is_empty() {
            bail!(
                "{} has no repository yet; answer the question so the task is planned again",
                issue.issue_key
            );
        }
        let restored = hulahoop_core::resume_to(
            issue
                .status_before_blocked
                .as_deref()
                .and_then(IssueStatus::parse),
        )
        .ok_or_else(|| {
            anyhow!("this task has no status to return to; move it where it should go instead")
        })?;
        Ok(Ready {
            question,
            asker: asking_run.agent_id,
            restored,
        })
    }

    /// Stores the agents a sent-on answer names on its comment, so the thread
    /// shows them. Nothing acts on them: the answer starts nobody. A failure
    /// is only logged, since the answer is already written.
    async fn keep_answer_mentions(&self, issue: &Issue, comment: Uuid, answer: &str) {
        let kept = async {
            let agents: Vec<_> = self
                .parse_mentions(issue.workspace_id, answer)
                .await?
                .into_iter()
                .filter(|mention| mention.kind == "agent")
                .collect();
            if agents.is_empty() {
                return Ok(());
            }
            CommentService::new(&self.db)
                .set_mentions(comment, &serde_json::to_string(&agents)?)
                .await
        };
        if let Err(error) = kept.await {
            tracing::warn!(issue = %issue.id, "storing the answer's mentions: {error:#}");
        }
    }
}
