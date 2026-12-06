//! A repository's onboarding: the task its first fetch files, the one agent
//! that works it outside the workflow document, the proof its `done` needs,
//! and the gate that holds every other task in the repository until then.

use super::*;
use crate::services::{AgentService, IssueService, MemoryService, RepoService};
use hulahoop_core::AuthorType;

impl Engine {
    /// File the repository's onboarding task when it has none, and start a
    /// run on it.
    pub async fn ensure_onboarding(&self, repo_id: Uuid) -> Result<()> {
        let repo = RepoService::new(&self.db).get(repo_id).await?;
        let workspace = RepoService::new(&self.db)
            .workspace_of(repo_id)
            .await?
            .ok_or_else(|| anyhow!("repository {repo_id} has no workspace"))?;
        let (number, key) = self
            .next_issue_key(workspace, Some(repo.project_id))
            .await?;
        let filed = IssueService::new(&self.db)
            .create_onboarding(workspace, &repo, number, &key)
            .await?;
        if let Some(issue_id) = filed {
            let issue = IssueService::new(&self.db).get(issue_id).await?;
            self.dispatch_onboarding(&issue).await?;
        }
        Ok(())
    }

    /// File an onboarding task for every fetched repository that has none:
    /// the repositories there were before onboarding, since nothing fetches
    /// when the server starts.
    pub async fn onboard_fetched(&self) -> Result<()> {
        for repo_id in RepoService::new(&self.db)
            .awaiting_onboarding_task()
            .await?
        {
            self.ensure_onboarding(repo_id).await?;
        }
        Ok(())
    }

    /// Start a run on an onboarding task unless one is live. The agent that
    /// worked it last goes on with it, so an answer reaches the agent that
    /// asked; the first run goes to the agent that has waited longest. With
    /// no agent in the workspace the task stops for a person.
    pub(super) async fn dispatch_onboarding(&self, issue: &Issue) -> Result<()> {
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            return Ok(());
        }
        let last = RunService::new(&self.db).newest_of_issue(issue.id).await?;
        let agent = match last {
            Some(run) => Some(run.agent_id),
            None => {
                AgentService::new(&self.db)
                    .least_recently_run(issue.workspace_id)
                    .await?
            }
        };
        let Some(agent) = agent else {
            let name = self.onboarded_name(issue).await?;
            return self
                .stop_onboarding(
                    issue.id,
                    &format!("No agent can onboard `{name}`: this workspace has no agent. Add one in Settings, then answer here to start."),
                )
                .await;
        };
        let parent = self.last_handover_run(issue.id).await?;
        self.start_run_spending(issue.id, Some(agent), parent, false)
            .await?;
        Ok(())
    }

    /// The onboarding run ended with a result that is not a question. It
    /// counts only with the proof: the three values recorded by this task's
    /// runs (or a person) and a live onboarding note. Then the repository is
    /// onboarded, the run counts as its agent's passed probe there, the task
    /// is done and the tasks that waited start.
    pub(super) async fn finish_onboarding(&self, issue: &Issue, run: &Run) -> Result<()> {
        let Some(repo_id) = issue.onboards_repo_id else {
            return Ok(());
        };
        let repos = RepoService::new(&self.db);
        let mut missing = Vec::new();
        if !repos.recorded_for_task(repo_id, issue.id).await? {
            missing.push("the turn ended without `record_repository`");
        }
        if MemoryService::new(&self.db)
            .onboarding(repo_id)
            .await?
            .is_none()
        {
            missing.push("without an onboarding note");
        }
        if !missing.is_empty() {
            let note = format!(
                "The repository is not onboarded: {}. Answer here to let the agent finish it.",
                missing.join(", and ")
            );
            return self.stop_onboarding(issue.id, &note).await;
        }
        repos.mark_onboarded(repo_id).await?;
        AgentService::new(&self.db)
            .record_preflight(run.agent_id, repo_id, true, "onboarded the repository")
            .await?;
        self.move_to(issue.id, IssueStatus::Done).await?;
        self.start_waiting_in(repo_id).await;
        Ok(())
    }

    /// Why a run of `issue` may not start in `repo`, as an error, while the
    /// repository is being onboarded by another task. Otherwise whether the
    /// run needs the agent's probe first: an onboarding run does not.
    pub(super) async fn may_start_in(&self, issue: &Issue, repo: Option<&Repo>) -> Result<bool> {
        let Some(repo) = repo else {
            return Ok(true);
        };
        let onboards = issue.onboards_repo_id == Some(repo.id);
        if repo.onboarded_at.is_none() && !onboards {
            let key = match IssueService::new(&self.db).onboarding_of(repo.id).await? {
                Some(task) => task.issue_key,
                None => "it waits for its first fetch".to_string(),
            };
            bail!(
                "the repository `{}` is being onboarded ({key}); this task starts when that is done.",
                repo.name
            );
        }
        Ok(!onboards)
    }

    /// Start every task in the repository whose turn belongs to an agent. A
    /// task that cannot start now is left for its next event.
    async fn start_waiting_in(&self, repo_id: Uuid) {
        let Ok(waiting) = IssueService::new(&self.db).workable_in_repo(repo_id).await else {
            return;
        };
        for issue_id in waiting {
            if let Ok(issue) = IssueService::new(&self.db).get(issue_id).await {
                let _ = Box::pin(self.dispatch_if_agent_owns(&issue)).await;
            }
        }
    }

    /// Pin `note` on the onboarding task as the server's and block it, which
    /// puts it in the Inbox.
    async fn stop_onboarding(&self, issue_id: Uuid, note: &str) -> Result<()> {
        self.comment(issue_id, AuthorType::Server, None, note, true)
            .await?;
        self.transition(issue_id, IssueEvent::Blocked).await?;
        Ok(())
    }

    async fn onboarded_name(&self, issue: &Issue) -> Result<String> {
        let Some(repo_id) = issue.onboards_repo_id else {
            return Ok(String::new());
        };
        Ok(RepoService::new(&self.db).get(repo_id).await?.name)
    }
}
