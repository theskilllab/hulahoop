//! The tools that read a repository's releases, for a person and for a run:
//! the same answer `Repo.releases` and `Repo.releasePreview` give the app.

use super::person_tools::member;
use super::tools::{optional, required, Args, Kind, Param, Tool, Type, When};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Issue, Repo};
use crate::services::releases::{ReleasePreview, ReleaseService, ReleaseTask, RepoReleases};
use crate::services::{ProjectService, RepoService};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

const LIST_ABOUT: &str = "List a repository's releases (tags on its base branch that are versions), newest first, each with the finished tasks it brought; the finished tasks merged and not released; and the next patch version as a suggestion. known is false until a fetch has recorded the base branch.";
const PREVIEW_ABOUT: &str = "What a release made at a commit would hold: the finished tasks merged up to it since the last release, and the suggested version.";
const COMMIT: Param = optional(
    "commit",
    Type::Text,
    "A commit on the base branch, in full or its first 7 or more characters; the newest one by default.",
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
        params: &[PERSON_REPOSITORY],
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

/// A person's call: the repository must be in one of their workspaces.
pub(super) async fn person(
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
    answer(engine, &repo, tool, args).await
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
            Ok(preview_json(&preview))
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

fn preview_json(preview: &ReleasePreview) -> Value {
    json!({
        "revision": preview.revision,
        "previous_tag": preview.previous_tag,
        "suggested_version": preview.suggested_version,
        "tasks": tasks_json(&preview.tasks),
    })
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
