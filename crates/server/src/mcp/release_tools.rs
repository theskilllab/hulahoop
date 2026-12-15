//! The tools that read a repository's releases, for a person and for a run:
//! the same answer `Repo.releases` and `Repo.releasePreview` give the app.
//! A person also reads, drafts, changes and deletes a release stored in
//! Hulahoop, and asks for its notes to be written, through the engine
//! methods GraphQL calls. No tool publishes.

use super::marker_tools::given_flag;
use super::person_tools::member;
use super::tools::{optional, required, Args, Kind, Param, Tool, Type, When};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::release_drafts::{NewRelease, ReleaseChange, ReleaseRead};
use crate::release_notes::{NotesState, NotesWriting, WriteNotes};
use crate::services::release_drafts::{Release, ReleaseDraftService};
use crate::services::releases::{ReleasePreview, ReleaseService, ReleaseTask, RepoReleases};
use crate::services::{IssueService, ProjectService, RepoService};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

const LIST_ABOUT: &str = "List a repository's releases (tags on its base branch that are versions), newest first, each with the finished tasks it brought; the finished tasks merged and not released; and the next patch version as a suggestion. known is false until a fetch has recorded the base branch.";
const PREVIEW_ABOUT: &str = "What a release made at a commit would hold: the finished tasks merged up to it since the last release, and the suggested version.";
const COMMIT: Param = optional(
    "commit",
    Type::Text,
    "A commit on the base branch, in full or its first 7 or more characters, or the base branch's name; the newest one by default.",
);
const PRERELEASE: Param = optional(
    "prerelease",
    Type::Flag,
    "Whether the release would be a pre-release: then it counts from the last release of either kind, not the last full one. false by default.",
);
const PERSON_REPOSITORY: Param = required(
    "repository",
    Type::Text,
    "A repository id, from list_projects.",
);
const DRAFTS: Param = optional(
    "drafts",
    Type::Flag,
    "Also list the releases stored in Hulahoop for the repository, drafts and published, newest first, under drafts. false by default.",
);
const RELEASE: Param = required(
    "release",
    Type::Text,
    "A release id, from list_releases with drafts.",
);
const NAME: Param = optional(
    "name",
    Type::Text,
    "The release's title; blank clears it, and GitHub then shows the version.",
);
const NOTES: Param = optional("notes", Type::Text, "The notes as written. Blank brings back the notes worked out from the tasks, which follow the tasks until someone writes their own.");
const DRAFT_PRERELEASE: Param = optional("prerelease", Type::Flag, "Whether it is a pre-release. A new draft is one by default when the version has a suffix, such as v0.2.0-rc1.");
const LEFT_OUT: Param = optional(
    "left_out",
    Type::Objects(&[required("task", Type::Text, "A task id or key.")]),
    "The tasks the notes leave out; replaces the whole list.",
);
const RUN_REPOSITORY: Param = optional(
    "repository",
    Type::Text,
    "One of the project's repositories, by name; the task's own by default.",
);

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "list_releases",
        kind: Kind::Person,
        when: When::Always,
        about: LIST_ABOUT,
        params: &[PERSON_REPOSITORY, DRAFTS],
    },
    Tool {
        name: "read_release",
        kind: Kind::Person,
        when: When::Always,
        about: "Read a release stored in Hulahoop: its version, target and the commit it meant when saved, notes, status, and the finished tasks at that commit with whether the notes leave each out.",
        params: &[RELEASE],
    },
    Tool {
        name: "draft_release",
        kind: Kind::Person,
        when: When::Always,
        about: "Save a release draft in Hulahoop for a milestone and one repository of its project. The target is asked of GitHub and stored with its commit; nothing is written to GitHub.",
        params: &[
            required("milestone", Type::Text, "A milestone id, from list_milestones."),
            PERSON_REPOSITORY,
            required("version", Type::Text, "The tag name, such as v0.2.0; not a tag the repository has already."),
            required("target", Type::Text, "A branch or a commit."),
            NAME,
            NOTES,
            DRAFT_PRERELEASE,
            LEFT_OUT,
        ],
    },
    Tool {
        name: "update_release",
        kind: Kind::Person,
        when: When::Always,
        about: "Change a release draft; an argument left out keeps its value. Only a given target is asked of GitHub again.",
        params: &[
            RELEASE,
            optional("version", Type::Text, "The tag name."),
            optional("target", Type::Text, "A branch or a commit; resolved again even when unchanged."),
            NAME,
            NOTES,
            optional("prerelease", Type::Flag, "Whether it is a pre-release."),
            LEFT_OUT,
        ],
    },
    Tool {
        name: "delete_release",
        kind: Kind::Person,
        when: When::Always,
        about: "Delete a release draft. A published release cannot be deleted.",
        params: &[RELEASE],
    },
    Tool {
        name: "write_release_notes",
        kind: Kind::Person,
        when: When::Always,
        about: "Ask for a release's notes to be written from its ticked tasks by the workspace's Lumi harness, as the release sheet does. Takes preview_release's arguments and the tasks left out. Notes already written for the same tasks are answered as they stand unless again. Without a harness nothing is written and the state is none.",
        params: &[
            PERSON_REPOSITORY,
            COMMIT,
            PRERELEASE,
            LEFT_OUT,
            optional("again", Type::Flag, "Write them again even when notes for these tasks exist. false by default."),
        ],
    },
    Tool {
        name: "preview_release",
        kind: Kind::Person,
        when: When::Always,
        about: PREVIEW_ABOUT,
        params: &[PERSON_REPOSITORY, COMMIT, PRERELEASE],
    },
    Tool {
        name: "list_releases",
        kind: Kind::Run,
        when: When::Always,
        about: LIST_ABOUT,
        params: &[RUN_REPOSITORY],
    },
    Tool {
        name: "preview_release",
        kind: Kind::Run,
        when: When::Always,
        about: PREVIEW_ABOUT,
        params: &[RUN_REPOSITORY, COMMIT, PRERELEASE],
    },
];

/// Whether `tool` is one of this module's person tools.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

/// A person's call.
pub(super) async fn person(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "read_release" => {
            let read = engine.release(user, release_id(args)?).await?;
            let read = read.ok_or_else(|| anyhow!("no such release"))?;
            touched.workspace = Some(read.release.workspace_id);
            Ok(release_with_github(engine, user, &read).await)
        }
        "draft_release" => {
            let new = new_release(engine, user, args).await?;
            let read = engine.create_release(user, new).await?;
            touched.workspace = Some(read.release.workspace_id);
            Ok(release_json(&read))
        }
        "update_release" => {
            let change = release_change(engine, user, args).await?;
            let read = engine
                .update_release(user, release_id(args)?, change)
                .await?;
            touched.workspace = Some(read.release.workspace_id);
            Ok(release_json(&read))
        }
        "delete_release" => {
            engine.delete_release(user, release_id(args)?).await?;
            Ok(json!({ "deleted": true }))
        }
        _ => repository_call(engine, user, tool, args, touched).await,
    }
}

/// A call about one repository, which must be in one of the person's
/// workspaces.
async fn repository_call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let given = args.given("repository");
    let refusal = || anyhow!("no such repository: {given}");
    let repo = match Uuid::try_parse(given.trim()) {
        Ok(id) => RepoService::new(&engine.db).find(id).await?,
        Err(_) => None,
    }
    .ok_or_else(refusal)?;
    let project = ProjectService::new(&engine.db).get(repo.project_id).await?;
    member(engine, user, project.workspace_id)
        .await
        .map_err(|_| refusal())?;
    touched.workspace = Some(project.workspace_id);
    if tool == "write_release_notes" {
        let ask = WriteNotes {
            repo_id: repo.id,
            commit: args.text("commit").map(str::to_string),
            prerelease: args.flag("prerelease", false),
            left_out: left_out(engine, user, args).await?.unwrap_or_default(),
            again: args.flag("again", false),
        };
        return Ok(writing_json(&engine.write_release_notes(user, ask).await?));
    }
    let mut answer = answer(engine, &repo, tool, args).await?;
    if tool == "list_releases" && args.flag("drafts", false) {
        let drafts = ReleaseDraftService::new(&engine.db)
            .of_repo(repo.id)
            .await?;
        answer["drafts"] = drafts.iter().map(draft_json).collect();
    }
    Ok(answer)
}

/// A run's call: a repository of its task's project, its own by default.
pub(super) async fn run(engine: &Engine, issue: &Issue, tool: &str, args: &Args) -> Result<Value> {
    let repo = run_repository(engine, issue, args.text("repository")).await?;
    answer(engine, &repo, tool, args).await
}

async fn run_repository(engine: &Engine, issue: &Issue, named: Option<&str>) -> Result<Repo> {
    let repos = RepoService::new(&engine.db);
    let Some(named) = named.map(str::trim) else {
        return match issue.repo_id {
            Some(id) => repos.get(id).await,
            None => bail!("this task has no repository; name one with repository"),
        };
    };
    let Some(project) = issue.project_id else {
        bail!("this task belongs to no project, so it has no repository {named}");
    };
    repos
        .of_project(project)
        .await?
        .into_iter()
        .find(|repo| repo.name == named)
        .ok_or_else(|| anyhow!("the project has no repository {named}"))
}

async fn answer(engine: &Engine, repo: &Repo, tool: &str, args: &Args) -> Result<Value> {
    let service = ReleaseService::new(&engine.db);
    match tool {
        "list_releases" => Ok(releases_json(&service.read(repo.id).await?)),
        "preview_release" => {
            let preview = service
                .preview(repo.id, args.text("commit"), args.flag("prerelease", false))
                .await?;
            let notes = engine.preview_notes(repo.id, &preview.tasks, &[]).await?;
            Ok(preview_json(&preview, &notes.text, &notes.writing))
        }
        other => bail!("no release tool {other}"),
    }
}

fn releases_json(read: &RepoReleases) -> Value {
    let releases: Vec<Value> = read
        .releases
        .iter()
        .map(|release| {
            json!({
                "tag": release.tag,
                "revision": release.revision,
                "prerelease": release.prerelease,
                "tagged_at": release.tagged_at,
                "previous_tag": release.previous_tag,
                "tasks": tasks_json(&release.tasks),
            })
        })
        .collect();
    json!({
        "known": read.known,
        "releases": releases,
        "unreleased": tasks_json(&read.unreleased),
        "suggested_version": read.suggested_version,
    })
}

fn preview_json(preview: &ReleasePreview, notes: &str, writing: &NotesWriting) -> Value {
    json!({
        "revision": preview.revision,
        "previous_tag": preview.previous_tag,
        "suggested_version": preview.suggested_version,
        "tasks": tasks_json(&preview.tasks),
        "notes": notes,
        "notes_state": state_name(writing.state),
        "notes_written": writing.written,
    })
}

fn writing_json(writing: &NotesWriting) -> Value {
    json!({
        "state": state_name(writing.state),
        "written": writing.written,
        "reason": writing.reason,
        "task_count": writing.task_count,
    })
}

fn state_name(state: NotesState) -> &'static str {
    match state {
        NotesState::None => "none",
        NotesState::Writing => "writing",
        NotesState::Ready => "ready",
        NotesState::Failed => "failed",
    }
}

fn tasks_json(tasks: &[ReleaseTask]) -> Vec<Value> {
    tasks
        .iter()
        .map(|task| {
            json!({
                "key": task.issue.issue_key,
                "title": task.issue.title,
                "merge_revision": task.merge_revision,
                "on_base": task.on_base,
            })
        })
        .collect()
}

/// The `release` argument; an id that is no id names no release.
fn release_id(args: &Args) -> Result<Uuid> {
    Uuid::try_parse(args.given("release").trim()).map_err(|_| anyhow!("no such release"))
}

async fn new_release(engine: &Engine, user: Uuid, args: &Args) -> Result<NewRelease> {
    let made_from = || anyhow!("a release is made from a milestone of the repository's project");
    let id = |name| Uuid::try_parse(args.given(name).trim()).map_err(|_| made_from());
    Ok(NewRelease {
        milestone_id: id("milestone")?,
        repo_id: id("repository")?,
        version: args.given("version").to_string(),
        name: args.text("name").map(str::to_string),
        target: args.given("target").to_string(),
        notes: args.text("notes").map(str::to_string),
        prerelease: given_flag(args, "prerelease"),
        left_out: left_out(engine, user, args).await?,
    })
}

async fn release_change(engine: &Engine, user: Uuid, args: &Args) -> Result<ReleaseChange> {
    let text = |name| args.text(name).map(str::to_string);
    Ok(ReleaseChange {
        version: text("version"),
        name: text("name"),
        target: text("target"),
        notes: text("notes"),
        prerelease: given_flag(args, "prerelease"),
        left_out: left_out(engine, user, args).await?,
    })
}

/// The `left_out` tasks by id, when the argument was given.
async fn left_out(engine: &Engine, user: Uuid, args: &Args) -> Result<Option<Vec<Uuid>>> {
    if !args.has("left_out") {
        return Ok(None);
    }
    let issues = IssueService::new(&engine.db);
    let mut ids = Vec::new();
    for item in args.items("left_out") {
        let named = item.given("task").trim();
        match issues.named_for(user, named).await?.as_slice() {
            [id] => ids.push(*id),
            [] => bail!("no such task: {named}"),
            _ => bail!("{named} names a task in more than one of your workspaces; pass its id"),
        }
    }
    Ok(Some(ids))
}

fn release_json(read: &ReleaseRead) -> Value {
    let release = &read.release;
    let tasks: Vec<Value> = read
        .tasks
        .iter()
        .map(|task| {
            json!({
                "key": task.issue.issue_key,
                "title": task.issue.title,
                "pr": task.issue.pr_number,
                "left_out": task.left_out,
            })
        })
        .collect();
    json!({
        "id": release.id,
        "milestone_id": release.milestone_id,
        "repository": { "id": read.repo.id, "name": read.repo.name },
        "version": release.version,
        "name": release.name,
        "target": release.target,
        "target_commit": release.target_commit,
        "notes": read.notes,
        "notes_edited": read.notes_edited,
        "notes_state": state_name(read.notes_writing.state),
        "notes_written": read.notes_writing.written,
        "prerelease": release.prerelease,
        "status": status(release),
        "tasks": tasks,
        "tasks_problem": read.tasks_problem,
        "publish_error": release.publish_error,
        "publish_unanswered": release.publish_started_at.is_some(),
        "published_at": release.published_at,
        "github_url": release.github_url,
        "created_at": release.created_at,
        "updated_at": release.updated_at,
    })
}

/// The release with what GitHub says about it now: its CI line and whether
/// the GitHub App may publish it. Only `read_release` asks, so the changing
/// tools make no extra GitHub call; a failed access read is shown, not raised.
async fn release_with_github(engine: &Engine, user: Uuid, read: &ReleaseRead) -> Value {
    let ci = engine.release_ci(read).await;
    let access = match engine.release_access(user, read.repo.id).await {
        Ok(access) => json!({
            "can_publish": access.can_publish,
            "missing": access.missing,
            "problem": null,
        }),
        Err(error) => json!({
            "can_publish": false,
            "missing": null,
            "problem": format!("{error:#}"),
        }),
    };
    let mut answer = release_json(read);
    answer["ci"] = json!({
        "state": ci.state.as_str().to_lowercase(),
        "failed_check": ci.failed_check,
        "problem": ci.problem,
    });
    answer["access"] = access;
    answer
}

fn draft_json(release: &Release) -> Value {
    json!({
        "id": release.id,
        "version": release.version,
        "name": release.name,
        "milestone": release.milestone_id,
        "status": status(release),
        "prerelease": release.prerelease,
        "target": release.target,
        "target_commit": release.target_commit,
    })
}

fn status(release: &Release) -> &'static str {
    if release.is_draft() {
        "draft"
    } else {
        "published"
    }
}
