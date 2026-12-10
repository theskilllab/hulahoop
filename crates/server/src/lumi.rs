//! Lumi, the workspace assistant. A question becomes a runner job that runs
//! the workspace's configured harness one-shot; the answer comes back as a
//! `lumi_messages` row with its quick replies and what Lumi chose not to do.
//! Lumi acts through the person tools while it answers; what it did is the
//! record of those calls, never read from its answer.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::fs;
use uuid::Uuid;

use crate::engine;
use crate::engine::Engine;
use crate::model::{Issue, LumiMessage, Workspace};
use crate::services::comments::NewComment;
use crate::services::issues::{IssueRecord, TextField};
use crate::services::lumi_messages::ReplyLists;
use crate::services::{
    CommentService, IssueService, LumiMessageService, ProjectService, RepoService,
    RunnerJobService, WorkspaceService,
};

pub(crate) mod actions;
mod answer;
mod named_tasks;
mod snapshot;
mod split_actions;
mod task_files;

use answer::Answer;
use task_files::JobFiles;

#[cfg(test)]
mod tests;

/// The system prompt: what Hulahoop is, how Lumi acts with its tools, and the
/// output contract. Shipped with the server so every workspace speaks the same one.
pub const LUMI_PROMPT: &str = include_str!("lumi.md");

/// How many conversation turns ride along with a question. Enough to follow a
/// thread, small enough that the snapshot stays the biggest part.
const LUMI_HISTORY: i64 = 12;

impl Engine {
    pub async fn set_workspace_lumi(
        &self,
        workspace_id: Uuid,
        harness: &str,
        model: &str,
    ) -> Result<Workspace> {
        if hulahoop_core::Adapter::parse(harness).is_none() {
            bail!("{harness} is not a harness this server knows");
        }
        // A Pi model id names its provider with a slash; the Claude CLI has no such
        // notion, so a saved pair like claude_code + anthropic/x can only fail at
        // answer time. Refusing it here points at the real mistake instead.
        if harness == "claude_code" && model.contains('/') {
            bail!("{model} is not a Claude Code model; pick one from its own catalogue");
        }
        WorkspaceService::new(&self.db)
            .set_lumi(workspace_id, harness, model)
            .await
    }

    /// Store `asked_by`'s question and queue the job that answers it. The job
    /// needs a repository only for a dev shell to find the harness CLI in, so
    /// the workspace's first one serves.
    pub async fn ask_lumi(
        &self,
        workspace_id: Uuid,
        text: &str,
        context: Option<&str>,
        asked_by: Uuid,
    ) -> Result<LumiMessage> {
        self.ask_lumi_about(workspace_id, text, context, None, asked_by)
            .await
    }

    /// Ask Lumi with a task in hand. `@Lumi` in a task's comments comes here:
    /// the question carries the task itself, and the job remembers the task
    /// so the answer is posted back on it as well as in the panel. Lumi reads
    /// as `asked_by`: its token is that person's.
    pub async fn ask_lumi_about(
        &self,
        workspace_id: Uuid,
        text: &str,
        context: Option<&str>,
        issue_id: Option<Uuid>,
        asked_by: Uuid,
    ) -> Result<LumiMessage> {
        let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
        let (Some(harness), Some(model)) = (workspace.lumi_harness, workspace.lumi_model) else {
            bail!("Lumi has no harness yet. Pick one under Settings → Workspace.");
        };
        let repo = RepoService::new(&self.db)
            .oldest_in_workspace(workspace_id)
            .await?;
        let Some(repo_id) = repo else {
            bail!("Lumi runs inside a repository's dev shell, and this workspace has none. Add a repository to a project first.");
        };

        // The job's id comes first: the question names it, and its folder is
        // where the task's files go.
        let job_id = Uuid::now_v7();
        let messages = LumiMessageService::new(&self.db);
        let history = messages.latest(workspace_id, LUMI_HISTORY).await?;
        let id = messages
            .ask(workspace_id, text, context, asked_by, job_id)
            .await?;

        let snapshot = self.lumi_snapshot(workspace_id, asked_by).await?;
        let system_prompt = format!(
            "{LUMI_PROMPT}\n\n## Workspace snapshot\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&snapshot)?
        );
        let conversation: Vec<Value> = history
            .iter()
            .map(|m| json!({ "role": m.role, "text": m.body }))
            .collect();
        let mut files = JobFiles::new(&self.db.data_dir, job_id);
        let message = match self
            .lumi_message(workspace_id, text, context, issue_id, &mut files)
            .await
        {
            Ok(message) => message,
            Err(error) => {
                let _ = fs::remove_dir_all(files.dir());
                return Err(error);
            }
        };
        let queued = RunnerJobService::new(&self.db)
            .queue_as(
                job_id,
                repo_id,
                issue_id,
                "lumi",
                json!({
                    "workspace_id": workspace_id,
                    "adapter": harness,
                    "model": model,
                    "system_prompt": system_prompt,
                    "message": message,
                    "history": conversation,
                    "issue_id": issue_id,
                    "asked_by": asked_by,
                }),
            )
            .await;
        if let Err(error) = queued {
            let _ = fs::remove_dir_all(files.dir());
            return Err(error);
        }
        messages.get(id).await
    }

    /// The task a mention came from, written out for Lumi: what it is and what
    /// was said on it lately, newest last, so the reply fits the thread, and
    /// its files, copied into the job's folder.
    async fn lumi_task_brief(&self, issue_id: Uuid, files: &mut JobFiles) -> Result<String> {
        let issue = IssueService::new(&self.db).get(issue_id).await?;
        let comments = CommentService::new(&self.db).latest(issue_id, 10).await?;
        let mut brief = format!(
            "## Task {}: {}\n\nStatus: {}. Priority: {}.\n\n{}\n",
            issue.issue_key,
            issue.title,
            issue.status,
            issue.priority,
            issue.body.trim()
        );
        brief.push_str(&self.lumi_split_line(&issue).await?);
        if !comments.is_empty() {
            brief.push_str("\n### Recent comments\n");
            for comment in comments {
                let who = self
                    .author_name(&comment.author_type, comment.author_id.as_deref())
                    .await?;
                let body: String = comment.body.chars().take(1500).collect();
                brief.push_str(&format!("\n**{who}:** {body}\n"));
            }
        }
        let section = files.section(&self.db, &issue).await?;
        if !section.is_empty() {
            brief.push_str(&format!("\n{section}"));
        }
        Ok(brief)
    }

    /// The runner finished a `lumi` job: keep the answer, or say why there is
    /// none. Called from `complete_job`, so a dead harness still answers.
    pub async fn lumi_complete(
        &self,
        job_id: Uuid,
        job_payload: &Value,
        result: &Value,
        error: Option<&str>,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<()> {
        let Some(workspace_id) = job_payload["workspace_id"]
            .as_str()
            .and_then(|raw| Uuid::parse_str(raw).ok())
        else {
            return Ok(());
        };
        // The copies were only for the question; best effort, so a folder
        // already gone does not lose the answer.
        let _ = fs::remove_dir_all(JobFiles::new(&self.db.data_dir, job_id).dir().join("files"));
        let answer = match error {
            Some(error) => Answer {
                body: format!("Lumi could not answer: {error}"),
                chips: None,
                skipped: None,
            },
            None => answer::answer_body(result)?,
        };
        let lists = ReplyLists {
            chips: answer.chips.as_deref(),
            skipped: answer.skipped.as_deref(),
        };
        let body = answer.body;
        let stored = LumiMessageService::reply_in(tx, workspace_id, &body, lists, job_id).await?;

        // A question asked on a task is answered on the task. Only the first
        // reply for a job is posted, so a retried job cannot answer twice. The
        // insert goes through the open transaction: the pool would wait on the
        // write lock this transaction holds.
        let issue_id = job_payload["issue_id"]
            .as_str()
            .and_then(|raw| Uuid::parse_str(raw).ok());
        if let (Some(issue_id), true) = (issue_id, stored) {
            CommentService::add_in(
                tx,
                NewComment {
                    issue_id,
                    author_type: "server",
                    author_id: Some("lumi"),
                    body: &body,
                    pinned: false,
                    run_id: None,
                    answers: None,
                },
            )
            .await?;
        }
        Ok(())
    }

    /// Run the ticked items of a proposal, in order, and stop at the first
    /// failure so the person sees exactly what happened and what did not.
    /// `by` is the person applying it, for the actions that name who decided.
    pub async fn apply_lumi_proposal(
        &self,
        message_id: Uuid,
        items: &[usize],
        by: Option<Uuid>,
    ) -> Result<LumiMessage> {
        let messages = LumiMessageService::new(&self.db);
        let message = messages.get(message_id).await?;
        if message.proposal_state.as_deref() != Some("open") {
            bail!("this proposal is not open any more");
        }
        let proposal: Value = serde_json::from_str(
            message
                .proposal
                .as_deref()
                .ok_or_else(|| anyhow!("the message carries no proposal"))?,
        )?;
        let all = proposal["items"].as_array().cloned().unwrap_or_default();
        for (applied, index) in items.iter().enumerate() {
            let item = all
                .get(*index)
                .ok_or_else(|| anyhow!("the proposal has no item {index}"))?;
            self.apply_lumi_item(message.workspace_id, item, by)
                .await
                .map_err(|error| {
                    anyhow!(
                        "“{}” failed: {error}. {applied} earlier change(s) were applied.",
                        item["text"].as_str().unwrap_or("an item")
                    )
                })?;
        }
        messages.mark_applied(message_id).await
    }

    async fn lumi_issue(&self, workspace_id: Uuid, args: &Value) -> Result<Issue> {
        let key = args["issue"]
            .as_str()
            .ok_or_else(|| anyhow!("the item names no issue"))?;
        IssueService::new(&self.db)
            .find_by_key(workspace_id, key)
            .await?
            .ok_or_else(|| anyhow!("there is no issue {key} in this workspace"))
    }

    /// One proposal item. The vocabulary is deliberately the same set of moves
    /// a person has on the screen — Lumi gets no door a human lacks.
    async fn apply_lumi_item(
        &self,
        workspace_id: Uuid,
        item: &Value,
        by: Option<Uuid>,
    ) -> Result<()> {
        let args = &item["args"];
        match item["action"].as_str().unwrap_or_default() {
            action @ ("accept_split" | "reject_split") => {
                self.apply_lumi_split(workspace_id, action, args, by)
                    .await?;
            }
            "create_issue" => {
                let title = args["title"]
                    .as_str()
                    .ok_or_else(|| anyhow!("create_issue needs a title"))?;
                let projects = ProjectService::new(&self.db);
                let project = match args["project"].as_str() {
                    Some(name) => projects.find_by_name(workspace_id, name).await?,
                    None => projects.list(workspace_id).await?.into_iter().next(),
                };
                let project_id = project.map(|project| project.id);
                // A project with exactly one repository supplies it; with none
                // the task is repo-less, and with several its first turn chooses.
                let repo_id = match project_id {
                    Some(project) => RepoService::new(&self.db).sole_of(project).await?,
                    None => None,
                };
                let priority = engine::priority(args["priority"].as_str())?;
                let (number, issue_key) = self.next_issue_key(workspace_id, project_id).await?;
                IssueService::new(&self.db)
                    .create(IssueRecord {
                        workspace_id,
                        project_id,
                        repo_id,
                        milestone_id: None,
                        number,
                        issue_key: &issue_key,
                        title,
                        body: args["body"].as_str().unwrap_or_default(),
                        priority,
                        due_date: None,
                    })
                    .await?;
            }
            "update_issue" => {
                let issue = self.lumi_issue(workspace_id, args).await?;
                let priority = match args["priority"].as_str() {
                    Some(value) => Some(engine::priority(Some(value))?),
                    None => None,
                };
                for (field, value) in [
                    (TextField::Title, args["title"].as_str()),
                    (TextField::Body, args["body"].as_str()),
                    (TextField::Priority, priority),
                ] {
                    if let Some(value) = value {
                        IssueService::new(&self.db)
                            .set_text(issue.id, field, value)
                            .await?;
                    }
                }
            }
            "plan_issue" => {
                let issue = self.lumi_issue(workspace_id, args).await?;
                self.plan_as(issue.id, true, None).await?;
            }
            "move_issue" => {
                let issue = self.lumi_issue(workspace_id, args).await?;
                let target = args["status"]
                    .as_str()
                    .and_then(hulahoop_core::IssueStatus::parse)
                    .ok_or_else(|| anyhow!("move_issue needs a status the board knows"))?;
                self.move_declared(issue.id, target).await?;
            }
            "comment" => {
                let issue = self.lumi_issue(workspace_id, args).await?;
                let body = args["body"]
                    .as_str()
                    .ok_or_else(|| anyhow!("comment needs a body"))?;
                self.comment(
                    issue.id,
                    hulahoop_core::AuthorType::Server,
                    Some("lumi"),
                    body,
                    false,
                )
                .await?;
            }
            "start_run" => {
                let issue = self.lumi_issue(workspace_id, args).await?;
                self.start_run_if_free(issue.id).await?;
            }
            other => bail!("“{other}” is not an action Lumi may take"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod lumi_settings_tests {
    use crate::db::Db;
    use crate::engine::Engine;
    use std::{env, fs};

    #[tokio::test]
    async fn claude_code_refuses_a_pi_model_id() {
        let directory = env::temp_dir().join(format!("hulahoop-lumi-set-{}", uuid::Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        let engine = Engine::new(db);

        let refused = engine
            .set_workspace_lumi(workspace, "claude_code", "anthropic/claude-fable-5-2")
            .await;
        assert!(refused.is_err());
        assert!(refused.unwrap_err().to_string().contains("Claude Code"));

        let saved = engine
            .set_workspace_lumi(workspace, "claude_code", "sonnet")
            .await
            .unwrap();
        assert_eq!(saved.lumi_model.as_deref(), Some("sonnet"));

        let pi = engine
            .set_workspace_lumi(workspace, "pi", "anthropic/claude-fable-5-2")
            .await
            .unwrap();
        assert_eq!(pi.lumi_model.as_deref(), Some("anthropic/claude-fable-5-2"));

        let _ = fs::remove_dir_all(directory);
    }
}
