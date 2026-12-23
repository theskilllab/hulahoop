//! The task board's reads and the task fields a person sets by hand.
//!
//! The board asks for many tasks at once, so everything here is a single query
//! per question: the list, the count of finished tasks it hides, the effort a
//! task has cost so far. Nothing nested is loaded unless the screen asks.
//!
//! Due date and assignee are information for people. The workflow decides who
//! works a task; an assignee only says who is on it, and an agent becomes the
//! assignee when it starts a turn.

use anyhow::{bail, Result};
use uuid::Uuid;

use crate::engine;
use crate::engine::Engine;
use crate::model::Issue;
use crate::services::issues::IssueRecord;
use crate::services::{
    AgentService, IssueService, MilestoneService, ProjectService, RepoService, RunService,
};

/// What a task has cost so far, summed over every run it has had.
#[derive(Debug, Clone, Default, PartialEq, async_graphql::SimpleObject)]
pub struct IssueStats {
    pub runs: i64,
    pub failed_runs: i64,
    pub turns: i64,
    pub tool_calls: i64,
    pub tokens: i64,
    pub api_equivalent_usd: f64,
    /// Wall-clock minutes of finished runs, rounded down.
    pub active_minutes: i64,
}

/// A task a person files: from the desktop's `createIssue` or MCP's `create_task`.
#[derive(Debug, Clone, Default)]
pub struct NewIssue {
    /// Optional when a project or a repository names the workspace.
    pub workspace_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub repo_id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub priority: Option<String>,
    pub due_date: Option<String>,
    pub assignee_type: Option<String>,
    pub assignee_id: Option<String>,
    /// Has to be a milestone of the same workspace.
    pub milestone_id: Option<Uuid>,
}

/// Who a task is assigned to, as a person reads it.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
pub struct Assignee {
    /// `human` or `agent`.
    #[graphql(name = "type")]
    pub kind: String,
    /// The agent's id; `me` for the person using the app.
    pub id: String,
    pub name: String,
}

/// The id the local person is stored under. There is one person per install,
/// so the id carries no information; it only marks the assignment as human.
pub const LOCAL_HUMAN: &str = "me";

impl Engine {
    /// Files a task in the backlog and returns it.
    pub async fn create_issue(&self, new: NewIssue) -> Result<Issue> {
        let priority = engine::priority(new.priority.as_deref())?;
        let due_date = engine::due_date(new.due_date.as_deref().unwrap_or_default())?;
        // The repository follows the project: a caller may name one, a project
        // with exactly one supplies it, and otherwise the task has none yet. A
        // project with several leaves the choice to the task's first turn; a
        // task with no repository works in an empty scratch directory.
        let repo_id = match (new.repo_id, new.project_id) {
            (Some(id), _) => Some(id),
            (None, Some(project)) => RepoService::new(&self.db).sole_of(project).await?,
            (None, None) => None,
        };
        let workspace_id = match new.workspace_id {
            Some(id) => id,
            None => self.derived_workspace(new.project_id, repo_id).await?,
        };
        if let Some(milestone_id) = new.milestone_id {
            let milestone = MilestoneService::new(&self.db).get(milestone_id).await?;
            if milestone.workspace_id != workspace_id {
                bail!("that milestone belongs to another workspace");
            }
        }
        let (number, issue_key) = self.next_issue_key(workspace_id, new.project_id).await?;
        let id = IssueService::new(&self.db)
            .create(IssueRecord {
                workspace_id,
                project_id: new.project_id,
                repo_id,
                milestone_id: new.milestone_id,
                number,
                issue_key: &issue_key,
                title: &new.title,
                body: &new.body,
                priority,
                due_date,
            })
            .await?;
        if new.assignee_type.is_some() {
            self.assign_issue(id, new.assignee_type.as_deref(), new.assignee_id.as_deref())
                .await?;
        }
        IssueService::new(&self.db).get(id).await
    }

    /// The workspace a project, or else a repository, belongs to.
    async fn derived_workspace(
        &self,
        project_id: Option<Uuid>,
        repo_id: Option<Uuid>,
    ) -> Result<Uuid> {
        let derived: Option<Uuid> = match (project_id, repo_id) {
            (Some(project), _) => ProjectService::new(&self.db)
                .find(project)
                .await?
                .map(|found| found.workspace_id),
            (None, Some(repo_id)) => RepoService::new(&self.db).workspace_of(repo_id).await?,
            (None, None) => None,
        };
        derived.ok_or_else(|| {
            anyhow::anyhow!(
                "the issue needs a workspace: pass workspaceId, or file it under a project"
            )
        })
    }

    /// One aggregate over the task's runs. A run that never reported a metric
    /// adds nothing, so legacy rows count as zero rather than unknown.
    pub async fn issue_stats(&self, issue_id: Uuid) -> Result<IssueStats> {
        Ok(RunService::new(&self.db)
            .sums_of_issue(issue_id)
            .await?
            .into())
    }

    /// The task's assignee with a name a person recognises, or `None`.
    pub async fn assignee(&self, issue: &Issue) -> Result<Option<Assignee>> {
        match issue.assignee_type.as_deref() {
            Some("human") => Ok(Some(Assignee {
                kind: "human".into(),
                id: LOCAL_HUMAN.into(),
                name: "you".into(),
            })),
            Some("agent") => {
                let Some(id) = issue.assignee_id.clone() else {
                    return Ok(None);
                };
                let name = self.author_name("agent", Some(&id)).await?;
                Ok(Some(Assignee {
                    kind: "agent".into(),
                    id,
                    name,
                }))
            }
            _ => Ok(None),
        }
    }

    /// Set or clear the assignee. An empty type clears it; an agent must be
    /// one of the workspace's own.
    pub async fn assign_issue(
        &self,
        issue_id: Uuid,
        kind: Option<&str>,
        id: Option<&str>,
    ) -> Result<()> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let (kind, id) = match kind.map(str::trim).filter(|k| !k.is_empty()) {
            None => (None, None),
            Some("human") => (Some("human"), Some(LOCAL_HUMAN.to_string())),
            Some("agent") => {
                let Some(agent_id) = id.and_then(|raw| Uuid::parse_str(raw.trim()).ok()) else {
                    bail!("an agent assignee needs the agent's id");
                };
                let known = AgentService::new(&self.db)
                    .find(agent_id)
                    .await?
                    .filter(|agent| agent.workspace_id == issue.workspace_id);
                if known.is_none() {
                    bail!("agent {agent_id} is not in this workspace");
                }
                (Some("agent"), Some(agent_id.to_string()))
            }
            Some(other) => bail!("assignee type must be human or agent, not {other:?}"),
        };
        IssueService::new(&self.db)
            .set_assignee(issue_id, kind, id)
            .await
    }

    /// Set or clear the due date. A blank value clears it.
    pub async fn set_due_date(&self, issue_id: Uuid, value: &str) -> Result<()> {
        let due = engine::due_date(value)?;
        IssueService::new(&self.db)
            .set_due_date(issue_id, due)
            .await
    }
}

#[cfg(test)]
mod tests;
