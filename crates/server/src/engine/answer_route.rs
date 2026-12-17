//! Who continues after a person answers an agent's question.
//!
//! The agent that asked is owed the next turn. When the answer mentions an
//! agent the task's status names, that agent goes first and the asker follows
//! in the workflow's order: a person can send the work back to the planner
//! without moving the task by hand. Each mention says on the task what it did.

use super::Engine;
use crate::mentions::Mention;
use crate::model::Issue;
use crate::services::{AgentService, CommentService, IssueService, ReviewService, RunService};
use anyhow::Result;
use hulahoop_core::workflow::Owner;
use hulahoop_core::{AuthorType, IssueStatus};
use uuid::Uuid;

/// How an answer that resumes a task is read once it is written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnswerReading {
    /// An answer to an agent's question is saved as a memory.
    pub remember: bool,
    /// The agents the answer mentions name who continues.
    pub route_mentions: bool,
}

impl AnswerReading {
    /// A person's own words, through `answer_as`.
    pub(crate) const PERSON: Self = Self {
        remember: true,
        route_mentions: true,
    };
    /// Words the server chose for a person (a tool folder's paths) or a split
    /// rejection's reason: an `@` in them names nobody.
    pub(crate) const WORDED: Self = Self {
        remember: true,
        route_mentions: false,
    };
    /// The server's answer after a split is accepted: nothing to remember.
    pub(crate) const UNREMEMBERED: Self = Self {
        remember: false,
        route_mentions: false,
    };
}

/// The agent an answer gave the next turn, and the agent that asked.
struct Named {
    agent: Uuid,
    name: String,
    asker: String,
}

impl Engine {
    /// Everything after the answer is written and the status restored: the
    /// turns of the status, the agent the answer names, the notes, and the
    /// dispatch. `said` is the answer comment and its text, when one was
    /// written; `route` says whether its mentions are to be read.
    pub(super) async fn continue_after_answer(
        &self,
        issue_id: Uuid,
        restored: IssueStatus,
        asked: bool,
        asking_run: Option<Uuid>,
        said: Option<(Uuid, &str)>,
        route: bool,
    ) -> Result<Issue> {
        // An answer resumes the status where it stopped: only the asker needs
        // it, so agents that had their turn before the question stay served.
        // Anything else that unblocks a task starts the status again.
        if let Err(error) = self
            .resume_turns(issue_id, restored, asked, asking_run)
            .await
        {
            tracing::warn!(%issue_id, "resuming the turns of the status: {error:#}");
        }
        let named = match (said.filter(|_| route), asking_run) {
            (Some((comment, answer)), Some(run)) => {
                // A mention that cannot be acted on never holds the answer up:
                // the asker resumes as it would with no mention.
                match self.route_answer(issue_id, run, comment, answer).await {
                    Ok(named) => named,
                    Err(error) => {
                        tracing::warn!(%issue_id, "reading the answer's mentions: {error:#}");
                        None
                    }
                }
            }
            _ => None,
        };
        self.dispatch_answered(issue_id).await?;
        if let Some((comment, _)) = said {
            self.started_by(issue_id, comment).await;
        }
        if let Some(named) = named {
            self.pass_over_if_judged(issue_id, &named).await?;
        }
        IssueService::new(&self.db).get(issue_id).await
    }

    /// Put the status' turns back in the document's order. An answer can turn
    /// the queue so a named agent goes first; that order lasts one round.
    pub(super) async fn restore_turn_order(&self, issue_id: Uuid) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let agents = self
            .turn_agents(issue.workspace_id, issue.status_enum())
            .await?;
        if agents.is_empty() {
            return Ok(());
        }
        IssueService::new(&self.db)
            .set_turn_queue(issue_id, &serde_json::json!(agents).to_string())
            .await
    }

    async fn dispatch_answered(&self, issue_id: Uuid) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if let Err(error) = Box::pin(self.dispatch_if_agent_owns(&issue)).await {
            let _ = self
                .comment(
                    issue_id,
                    AuthorType::Server,
                    None,
                    &format!("the answered turn could not start: {error}"),
                    false,
                )
                .await;
        }
        Ok(())
    }

    /// Store the answer's agent mentions and owe the first one the status
    /// names the next turn. The asker, and `@Lumi`, change nothing: an answer
    /// never asked Lumi.
    async fn route_answer(
        &self,
        issue_id: Uuid,
        asking_run: Uuid,
        comment: Uuid,
        answer: &str,
    ) -> Result<Option<Named>> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let mut mentions = self.parse_mentions(issue.workspace_id, answer).await?;
        mentions.retain(|mention| mention.kind == "agent");
        if mentions.is_empty() {
            return Ok(None);
        }
        CommentService::new(&self.db)
            .set_mentions(comment, &serde_json::to_string(&mentions)?)
            .await?;
        let Some(asking) = RunService::new(&self.db).find(asking_run).await? else {
            return Ok(None);
        };
        // An asker that is gone is owed nothing to follow, so nobody is routed.
        let Some(asker) = AgentService::new(&self.db)
            .find(asking.agent_id)
            .await?
            .map(|agent| agent.name)
        else {
            return Ok(None);
        };
        let (named, notes) = self
            .sort_mentions(&issue, asking.agent_id, &asker, &mentions)
            .await?;
        if let Some(named) = &named {
            self.owe_a_turn(issue_id, named.agent).await?;
        }
        for note in notes {
            self.comment(issue_id, AuthorType::Server, None, &note, false)
                .await?;
        }
        Ok(named)
    }

    /// The first mentioned agent the status names takes the turn; every other
    /// mention gets a note saying why it did not.
    async fn sort_mentions(
        &self,
        issue: &Issue,
        asker_id: Uuid,
        asker: &str,
        mentions: &[Mention],
    ) -> Result<(Option<Named>, Vec<String>)> {
        let status = issue.status_enum().title();
        let mut named: Option<Named> = None;
        let mut notes = Vec::new();
        for mention in mentions {
            let Ok(agent) = Uuid::parse_str(&mention.id) else {
                continue;
            };
            let name = &mention.name;
            if agent == asker_id {
                continue;
            }
            if !self.status_names_agent(issue, agent).await? {
                notes.push(format!(
                    "{name} has no turn in {status} per WORKFLOWS.md, so the answer resumes {asker}; {name} will see this when it next works the task"
                ));
                continue;
            }
            match &named {
                Some(first) => notes.push(format!(
                    "Notified {name}: {} takes the next turn; {name} will see this on its next turn",
                    first.name
                )),
                None => {
                    notes.push(format!(
                        "{name} takes the next turn, as the answer names it; {asker} follows per WORKFLOWS.md"
                    ));
                    named = Some(Named {
                        agent,
                        name: name.clone(),
                        asker: asker.to_string(),
                    });
                }
            }
        }
        Ok((named, notes))
    }

    /// A named agent that already judged the task's head is not started again
    /// (`dispatch_if_agent_owns` starts nobody): it counts as served, and the
    /// asker continues.
    async fn pass_over_if_judged(&self, issue_id: Uuid, named: &Named) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        if issue.status_enum() == IssueStatus::Blocked
            || RunService::new(&self.db).live_on(issue_id).await?.is_some()
        {
            return Ok(());
        }
        let Some(head) = issue.current_run_id else {
            return Ok(());
        };
        if !self.next_to_start(&issue, named.agent).await? {
            return Ok(());
        }
        if !ReviewService::new(&self.db)
            .judged(head, Some(named.agent))
            .await?
        {
            return Ok(());
        }
        self.mark_served(&issue, named.agent).await?;
        let note = format!(
            "{} has already judged this work, so it does not run again; {} continues",
            named.name, named.asker
        );
        self.comment(issue_id, AuthorType::Server, None, &note, false)
            .await?;
        self.dispatch_answered(issue_id).await
    }

    /// Whether a dispatch would start `agent` but for a verdict on the head:
    /// a hold, a parent, an onboarding task or a status a person owns stops
    /// the start too, and then passing the agent over would say something
    /// continues when nothing does.
    async fn next_to_start(&self, issue: &Issue, agent: Uuid) -> Result<bool> {
        let workspace = issue.workspace_id;
        if issue.onboards_repo_id.is_some()
            || self.workflow_owner(workspace, issue.status_enum()).await? != Owner::Agent
            || self.is_parent(issue.id).await?
            || self.held_by(issue).await?.is_some()
        {
            return Ok(false);
        }
        let next = self.next_turn_agent(issue).await?;
        let next = self.agent_for_name(workspace, next.as_deref()).await?;
        Ok(next == Some(agent))
    }
}
