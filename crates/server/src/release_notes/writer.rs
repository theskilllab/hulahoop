//! Asking for a release's notes: one `lumi` job per set of ticked tasks,
//! run by the workspace's Lumi harness with the `release-notes` skill.

use super::brief::{writer_message, Brief};
use super::key::input_key;
use super::{NotesState, NotesWriting, WriteNotes};
use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::release_drafts::DraftTask;
use crate::services::release_drafts::ReleaseDraftService;
use crate::services::release_writings::{NewWriting, ReleaseWritingService};
use crate::services::releases::ReleaseService;
use crate::services::skills::shipped_release_notes;
use crate::services::{
    MemberService, ProjectService, RepoService, RunnerJobService, SkillService, WorkspaceService,
};
use crate::skills::RELEASE_NOTES_NAME;
use anyhow::{bail, Result};
use chrono::{Duration, Utc};
use serde_json::json;
use uuid::Uuid;

/// What the writer is, ahead of the workspace's `release-notes` skill.
pub const WRITER_PROMPT: &str =
    "You write the notes for one release of a software project. Your message names
the release and lists the tasks the notes are about. Read each task with
read_task, and read_comments where the description leaves something open; a
task's pull request is in what read_task answers. You may look at the
repository's releases with list_releases, read_release and preview_release.
You can only read: nothing you call changes anything. Write only about the
tasks listed in your message; a task a tool shows that is not in the list was
left out on purpose and is not mentioned. You have a limit on tool calls,
given in your message; when a call is refused for that reason, write the notes
from what you have read. Follow the rules below. Answer with the notes only,
as markdown: no greeting, no explanation, no code fence around them.";

/// Writings one repository may start in an hour.
const WRITINGS_PER_HOUR: i64 = 12;
const TOO_MANY: &str =
    "too many notes were written for this repository in the last hour; try again later";
/// The writer's calls: a few of its own, then about one per task.
const BASE_CALLS: i64 = 10;
const MOST_CALLS: i64 = 60;

impl Engine {
    /// Ask for the notes of the release `ask` describes, as `by`. Idempotent:
    /// notes for the same tasks are returned as they stand unless `again`,
    /// and a writing under way is never started twice.
    pub async fn write_release_notes(&self, by: Uuid, ask: WriteNotes) -> Result<NotesWriting> {
        let (repo, workspace_id) = self.notes_repo(by, ask.repo_id).await?;
        let preview = ReleaseService::new(&self.db)
            .preview(repo.id, ask.commit.as_deref(), ask.prerelease)
            .await?;
        let tasks: Vec<DraftTask> = preview
            .tasks
            .into_iter()
            .map(|task| DraftTask {
                left_out: ask.left_out.contains(&task.issue.id),
                issue: task.issue,
            })
            .collect();
        let ticked: Vec<Issue> = tasks
            .iter()
            .filter(|task| !task.left_out)
            .map(|task| task.issue.clone())
            .collect();
        let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
        let (Some(harness), Some(model)) = (workspace.lumi_harness, workspace.lumi_model) else {
            return Ok(NotesWriting::none(ticked.len() as i64));
        };
        let current = self.resolved_notes(repo.id, &tasks).await?.writing;
        let settled = !ask.again && current.state != NotesState::None;
        if ticked.is_empty() || settled || current.state == NotesState::Writing {
            return Ok(current);
        }
        let writings = ReleaseWritingService::new(&self.db);
        let hour_ago = Utc::now() - Duration::hours(1);
        if writings.started_since(repo.id, hour_ago).await? >= WRITINGS_PER_HOUR {
            bail!(TOO_MANY);
        }
        let ids: Vec<Uuid> = ticked.iter().map(|issue| issue.id).collect();
        let job = Uuid::now_v7();
        let max_calls = (BASE_CALLS + ticked.len() as i64).min(MOST_CALLS);
        let previous = self.previous_notes(repo.id).await?;
        let brief = Brief {
            repo: &repo,
            revision: &preview.revision,
            prerelease: ask.prerelease,
            max_calls,
            tasks: &ticked,
            previous: previous.as_deref(),
        };
        let payload = json!({
            "workspace_id": workspace_id,
            "adapter": harness,
            "model": model,
            "system_prompt": format!("{WRITER_PROMPT}\n\n{}", self.notes_rules(workspace_id).await?),
            "message": writer_message(&brief),
            "history": [],
            "issue_id": null,
            "asked_by": by,
            "release_notes": {
                "tasks": ids,
                "max_calls": max_calls,
                "prefixes": self.task_prefixes(workspace_id).await?,
            },
        });
        writings
            .begin(&NewWriting {
                workspace_id,
                repo_id: repo.id,
                input_key: input_key(repo.id, &ids),
                task_count: ids.len() as i64,
                job_id: job,
                asked_by: by,
            })
            .await?;
        let queued = RunnerJobService::new(&self.db)
            .queue_as(job, repo.id, None, "lumi", payload)
            .await;
        if let Err(error) = queued {
            writings.fail(job, &format!("{error:#}")).await?;
            return Err(error);
        }
        Ok(NotesWriting {
            state: NotesState::Writing,
            written: false,
            reason: None,
            task_count: ids.len() as i64,
        })
    }

    /// The repository and its workspace, when `by` is a member there.
    async fn notes_repo(&self, by: Uuid, repo_id: Uuid) -> Result<(Repo, Uuid)> {
        let Some(repo) = RepoService::new(&self.db).find(repo_id).await? else {
            bail!("no such repository");
        };
        let project = ProjectService::new(&self.db).get(repo.project_id).await?;
        if !MemberService::new(&self.db)
            .is_member(project.workspace_id, by)
            .await?
        {
            bail!("no such repository");
        }
        Ok((repo, project.workspace_id))
    }

    /// The workspace's rules, or the shipped ones when its skill was deleted.
    async fn notes_rules(&self, workspace_id: Uuid) -> Result<String> {
        let own = SkillService::new(&self.db)
            .named(workspace_id, RELEASE_NOTES_NAME)
            .await?;
        Ok(own.map_or_else(shipped_release_notes, |skill| skill.source))
    }

    /// The stored notes of the repository's newest published release.
    async fn previous_notes(&self, repo_id: Uuid) -> Result<Option<String>> {
        let releases = ReleaseDraftService::new(&self.db).of_repo(repo_id).await?;
        Ok(releases
            .into_iter()
            .find(|release| release.published_at.is_some())
            .and_then(|release| release.notes))
    }

    /// Every task key prefix of the workspace, for the answer's clean-up.
    async fn task_prefixes(&self, workspace_id: Uuid) -> Result<Vec<String>> {
        let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
        let mut prefixes: Vec<String> = ProjectService::new(&self.db)
            .list(workspace_id)
            .await?
            .into_iter()
            .filter_map(|project| project.prefix)
            .collect();
        prefixes.push(workspace.default_prefix);
        Ok(prefixes)
    }
}
