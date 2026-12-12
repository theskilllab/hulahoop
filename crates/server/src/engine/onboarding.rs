//! A repository's onboarding: the task its first fetch files, the agent
//! whose harness, model and login it borrows, the proof its `done` needs, and
//! the gate that holds every other task in the repository until then.

use super::*;
use crate::services::{AgentService, IssueService, MemoryService, RepoService};
use crate::waits::Asked;
use hulahoop_core::workflow::{self, FirstTurn};
use hulahoop_core::AuthorType;

/// What the workflow document gives a first onboarding run.
enum FirstAgent {
    /// This agent's harness, model and login, and why the document chose it.
    Borrowed { agent: Uuid, why: Why },
    /// Nobody: the note that says why, for a person.
    Nobody(String),
}

/// Why nobody onboards when the document gives no agent a turn.
const NAMES_NO_AGENT: &str =
    "the workflow names no agent. Name one on a `Users:` line of the workflow";

/// Why the document chose the borrowed agent, with the status that says so.
enum Why {
    NamedFirst(String),
    Any(String),
}

impl Why {
    /// The reason, as the borrow note on the task gives it.
    fn said(&self, agent: &str) -> String {
        match self {
            Why::NamedFirst(title) => format!("the workflow names that agent first (`{title}`)"),
            Why::Any(title) => format!("the workflow's first turn says `any` (`{title}`), and of the agents it names {agent} has waited longest"),
        }
    }
}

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
    /// asked. The first run borrows the agent the workflow names first: a
    /// person chose that model for the thinking before work starts, which is
    /// what onboarding is. When the document gives nobody the task stops for
    /// a person.
    pub(super) async fn dispatch_onboarding(&self, issue: &Issue) -> Result<()> {
        if RunService::new(&self.db).live_on(issue.id).await?.is_some() {
            return Ok(());
        }
        let last = RunService::new(&self.db).newest_of_issue(issue.id).await?;
        let (agent, why) = match last {
            Some(run) => (run.agent_id, None),
            None => match self.first_agent(issue).await? {
                FirstAgent::Borrowed { agent, why } => (agent, Some(why)),
                FirstAgent::Nobody(note) => return self.stop_onboarding(issue.id, &note).await,
            },
        };
        let parent = self.last_handover_run(issue.id).await?;
        let run = self
            .start_run_spending(issue.id, Some(agent), parent, false, Asked::Person, None)
            .await?;
        if let Some(why) = why {
            self.say_borrowed(issue.id, &run, &why).await?;
        }
        Ok(())
    }

    /// The agent the workflow document gives the first turn to. `any` takes
    /// the longest waiting of the agents the document names, so an agent the
    /// document leaves out is never borrowed.
    async fn first_agent(&self, issue: &Issue) -> Result<FirstAgent> {
        let name = self.onboarded_name(issue).await?;
        let document = workflow::parse(&self.workflow(issue.workspace_id).await?.source);
        let nobody = |reason: String| {
            Ok(FirstAgent::Nobody(format!(
                "No agent can onboard `{name}`: {reason}, then answer here to start."
            )))
        };
        let Some((section, turn)) = document.first_turn() else {
            return nobody(NAMES_NO_AGENT.to_string());
        };
        let title = &section.title;
        match turn {
            FirstTurn::Agent(named) => {
                match self.agent_for_name(issue.workspace_id, Some(named)).await? {
                    Some(agent) => Ok(FirstAgent::Borrowed {
                        agent,
                        why: Why::NamedFirst(title.clone()),
                    }),
                    None => nobody(format!("the workflow names {named} first (`{title}`), and no agent in this workspace answers to that name. Rename the agent or the name in the workflow")),
                }
            }
            FirstTurn::Any => {
                let names = document.named_agents();
                if names.is_empty() {
                    return nobody(NAMES_NO_AGENT.to_string());
                }
                match self.longest_waiting_of(issue.workspace_id, &names).await? {
                    Some(agent) => Ok(FirstAgent::Borrowed {
                        agent,
                        why: Why::Any(title.clone()),
                    }),
                    None => nobody(format!("the workflow's first turn says `any` (`{title}`), and none of the agents it names exists in this workspace. Add one of them or name another in the workflow")),
                }
            }
        }
    }

    /// Of the agents answering to `names`, the one whose last run is oldest.
    async fn longest_waiting_of(&self, workspace_id: Uuid, names: &[&str]) -> Result<Option<Uuid>> {
        let mut pool = Vec::new();
        for name in names {
            if let Some(agent) = self.agent_for_name(workspace_id, Some(name)).await? {
                pool.push(agent);
            }
        }
        let waiting = AgentService::new(&self.db)
            .by_longest_wait(workspace_id)
            .await?;
        Ok(waiting.into_iter().find(|agent| pool.contains(agent)))
    }

    /// Say on the task whose model the first run borrowed and why, so a
    /// person can see why that model ran. Not pinned: a pinned server comment
    /// is how a blocked reason is known.
    async fn say_borrowed(&self, issue_id: Uuid, run: &Run, why: &Why) -> Result<()> {
        let agent = AgentService::new(&self.db).get(run.agent_id).await?.name;
        let why = why.said(&agent);
        let note = format!(
            "This run borrows {agent}'s harness, model (`{model}`) and login: {why}. It carries the onboarding instructions only, not {agent}'s own.",
            model = run.model
        );
        self.comment_on_run(
            issue_id,
            AuthorType::Server,
            None,
            &note,
            false,
            Some(run.id),
        )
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
    /// repository is being onboarded by another task (or waits for its first
    /// fetch). Otherwise whether the
    /// run needs the agent's probe first: an onboarding run does not.
    pub(super) async fn may_start_in(&self, issue: &Issue, repo: Option<&Repo>) -> Result<bool> {
        let Some(repo) = repo else {
            return Ok(true);
        };
        let onboards = issue.onboards_repo_id == Some(repo.id);
        // A fetched repository with no files has nothing to onboard yet, and
        // only a task can give it its first files.
        let nothing_to_read = repo.base_empty && repo.fetched_at.is_some();
        if repo.onboarded_at.is_none() && !onboards && !nothing_to_read {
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
