//! The tools a person's credential has, with that person's workspace
//! membership: what the same GraphQL operations allow a member.

use super::lumi_caller::LumiAsk;
use super::marker_tools::add_ready;
use super::project_repositories::project_repositories;
use super::run_tools::{comments_json, task_json};
use super::tools::Args;
use super::{
    activity_tools, artifact_tools, ask_tools, change_tools, checklist_tools, link_tools,
    marker_tools, proposal_tools, pull_action_tools, report_tools, routine_tools, split_tools,
    turn_tools, updates_tools,
};
use super::{undo, Touched};
use crate::auth;
use crate::engine;
use crate::engine::Engine;
use crate::model::Issue;
use crate::parents::ParentMove;
use crate::services::issues::TextField;
use crate::services::{
    AgentService, CommentService, IssueService, MemberService, MemoryService, ProjectService,
    RunService,
};
use crate::tasks::NewIssue;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// Who a person tool acts for: the person, and the question when Lumi calls
/// for them.
pub(crate) struct Actor {
    pub user: Uuid,
    pub lumi: Option<LumiAsk>,
}

pub(super) async fn call(
    engine: &Engine,
    actor: &Actor,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let user = actor.user;
    match tool {
        "list_projects" => {
            list_projects(engine, workspace(engine, user, args, touched).await?).await
        }
        "list_tasks" => {
            list_tasks(engine, workspace(engine, user, args, touched).await?, args).await
        }
        "read_task" => task_json(engine, &task(engine, user, args, touched).await?).await,
        "read_comments" => {
            let issue = task(engine, user, args, touched).await?;
            comments_json(engine, issue.id, args.text("since")).await
        }
        "list_runs" => list_runs(engine, task(engine, user, args, touched).await?.id).await,
        "create_task" => create_task(engine, user, args, touched).await,
        "comment" => comment(engine, actor, args, touched).await,
        "answer_question" => answer_question(engine, user, args, touched).await,
        "list_notes" => {
            list_notes(engine, workspace(engine, user, args, touched).await?, args).await
        }
        "archive_note" => archive_note(engine, user, args, touched).await,
        "move_task" => move_task(engine, user, args, touched).await,
        "cancel_run" => cancel_run(engine, user, args, touched).await,
        "retry_run" => retry_run(engine, user, args, touched).await,
        "set_priority" => set_priority(engine, user, args, touched).await,
        "updates" => {
            let workspace = workspace(engine, user, args, touched).await?;
            updates_tools::updates(engine, workspace, args).await
        }
        "read_checklist" => {
            let issue = task(engine, user, args, touched).await?;
            checklist_tools::read(engine, &issue, args).await
        }
        "list_proposals" => {
            let workspace = workspace(engine, user, args, touched).await?;
            proposal_tools::list(engine, workspace, args).await
        }
        "accept_proposal" => proposal_tools::accept(engine, user, args, touched).await,
        "dismiss_proposal" => proposal_tools::dismiss(engine, user, args, touched).await,
        "update_task" | "set_milestone" | "set_assignee" | "abandon_task" | "list_milestones"
        | "list_agents" => change_tools::call(engine, user, tool, args, touched).await,
        "read_costs" | "read_run" | "read_effort" | "list_releases" | "preview_release" => {
            report_tools::call(engine, user, tool, args, touched).await
        }
        other if link_tools::offers(other) => {
            link_tools::call(engine, user, other, args, touched).await
        }
        other if split_tools::offers(other) => {
            split_tools::call(engine, user, other, args, touched).await
        }
        other if turn_tools::offers(other) => {
            turn_tools::call(engine, user, other, args, touched).await
        }
        other if marker_tools::offers(other) => {
            marker_tools::call(engine, user, other, args, touched).await
        }
        other if pull_action_tools::offers(other) => {
            pull_action_tools::call(engine, user, other, args, touched).await
        }
        other if ask_tools::offers(other) => {
            ask_tools::call(engine, actor, other, args, touched).await
        }
        other if activity_tools::offers(other) => {
            activity_tools::call(engine, user, other, args, touched).await
        }
        other if routine_tools::offers(other) => {
            routine_tools::call(engine, actor, other, args, touched).await
        }
        other => artifact_tools::call(engine, user, other, args, touched).await,
    }
}

/// The `workspace` argument, or the primary workspace; the caller must be a
/// member.
pub(super) async fn workspace(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Uuid> {
    let id = match args.id("workspace")? {
        Some(id) => id,
        None => auth::primary_workspace(&engine.db).await?,
    };
    member(engine, user, id).await?;
    touched.workspace = Some(id);
    Ok(id)
}

pub(super) async fn member(engine: &Engine, user: Uuid, workspace: Uuid) -> Result<()> {
    if MemberService::new(&engine.db)
        .role(workspace, user)
        .await?
        .is_none()
    {
        bail!("you are not a member of workspace {workspace}");
    }
    Ok(())
}

/// The `task` argument: an id, or a key in one of the caller's workspaces. A
/// task outside them is "no such task", whichever way it was named.
pub(super) async fn task(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Issue> {
    task_named(engine, user, args.given("task"), touched).await
}

/// A task named by id or key, by the rule of the `task` argument. The call is
/// recorded against it.
pub(super) async fn task_named(
    engine: &Engine,
    user: Uuid,
    named: &str,
    touched: &mut Touched,
) -> Result<Issue> {
    let named = named.trim();
    let found = IssueService::new(&engine.db).named_for(user, named).await?;
    let id = match found.as_slice() {
        [id] => *id,
        [] => bail!("no such task: {named}"),
        _ => bail!("{named} names a task in more than one of your workspaces; pass its id"),
    };
    let issue = IssueService::new(&engine.db).get(id).await?;
    touched.workspace = Some(issue.workspace_id);
    touched.issue = Some(issue.id);
    Ok(issue)
}

async fn list_projects(engine: &Engine, workspace: Uuid) -> Result<Value> {
    let mut projects = Vec::new();
    for project in ProjectService::new(&engine.db).list(workspace).await? {
        let repositories = project_repositories(engine, project.id).await?;
        projects.push(json!({ "id": project.id, "name": project.name,
            "prefix": project.key_prefix(), "repositories": repositories }));
    }
    Ok(json!({ "projects": projects }))
}

async fn list_tasks(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let issues = IssueService::new(&engine.db)
        .list(
            workspace,
            args.id("project")?,
            args.text("status"),
            args.flag("include_done", false),
            false,
            marker_tools::given_flag(args, "ready"),
        )
        .await?;
    let tasks: Vec<Value> = issues
        .into_iter()
        .map(|i| {
            let mut task = json!({ "id": i.id, "key": i.issue_key, "title": i.title,
                    "status": i.status, "priority": i.priority, "project": i.project_id,
                    "updated_at": i.updated_at.to_rfc3339(),
                    "lumi_asks": i.open_lumi_question().is_some() });
            add_ready(&mut task, &i);
            task
        })
        .collect();
    Ok(json!({ "tasks": tasks }))
}

async fn list_runs(engine: &Engine, issue: Uuid) -> Result<Value> {
    let rows = RunService::new(&engine.db).listed_of_issue(issue).await?;
    let runs: Vec<Value> = rows
        .into_iter()
        .map(
            |(id, agent, status, attempt, started_at, finished_at, summary, error)| {
                json!({ "id": id, "agent": agent, "status": status, "attempt": attempt,
                    "started_at": started_at, "finished_at": finished_at,
                    "summary": summary, "error": error })
            },
        )
        .collect();
    Ok(json!({ "runs": runs }))
}

async fn create_task(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let project_id = args.id("project")?;
    let workspace_id = match (args.id("workspace")?, project_id) {
        (Some(id), _) => id,
        (None, Some(project)) => ProjectService::new(&engine.db)
            .find(project)
            .await?
            .map(|found| found.workspace_id)
            .ok_or_else(|| anyhow::anyhow!("no such project: {project}"))?,
        (None, None) => auth::primary_workspace(&engine.db).await?,
    };
    member(engine, user, workspace_id).await?;
    touched.workspace = Some(workspace_id);
    if let Some(project) = project_id {
        let owner = ProjectService::new(&engine.db)
            .find(project)
            .await?
            .map(|found| found.workspace_id);
        if owner != Some(workspace_id) {
            bail!("no such project in that workspace: {project}");
        }
    }
    let title = args.given("title").trim();
    if title.is_empty() {
        bail!("a task needs a title");
    }
    let issue = engine
        .create_issue(NewIssue {
            workspace_id: Some(workspace_id),
            project_id,
            title: title.to_string(),
            body: args.text("body").unwrap_or_default().to_string(),
            priority: args.text("priority").map(str::to_string),
            ..NewIssue::default()
        })
        .await?;
    touched.issue = Some(issue.id);
    Ok(json!({ "id": issue.id, "key": issue.issue_key, "status": issue.status }))
}

async fn comment(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, actor.user, args, touched).await?;
    let body = args.given("body").trim();
    if body.is_empty() {
        bail!("a comment needs words");
    }
    let id = match actor.lumi {
        Some(_) => engine.lumi_comment(issue.id, body).await?,
        None => {
            engine
                .human_comment(issue.id, Some(actor.user), body)
                .await?
        }
    };
    let created_at = CommentService::new(&engine.db).created_at(id).await?;
    Ok(json!({ "id": id, "created_at": created_at }))
}

async fn answer_question(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let answer = args.given("answer").trim();
    if answer.is_empty() {
        bail!("an answer needs words");
    }
    let answered = engine.answer_as(issue.id, answer, Some(user)).await?;
    let mut result = json!({ "key": answered.issue.issue_key, "status": answered.issue.status });
    if let Some(split) = answered.split {
        result["split"] = json!(split.word());
        if let Some(note) = split.note() {
            result["note"] = json!(note);
        }
    }
    Ok(result)
}

/// The task's queued or running runs, newest first, each with its agent's name.
async fn live_runs(engine: &Engine, issue: Uuid) -> Result<Vec<(Uuid, Option<String>)>> {
    RunService::new(&engine.db).live_with_agents(issue).await
}

/// Moves a task as a person dragging its card would: held to the workflow, with
/// the caller recorded on the move. Says which run the move set off, if any.
async fn move_task(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let named = args.given("status");
    let Some(target) = hulahoop_core::IssueStatus::parse(named) else {
        bail!("`{named}` names no status");
    };
    if engine.moves_as_parent(&issue).await? {
        let moved = engine.move_parent_as(&issue, target, Some(user)).await?;
        return Ok(parent_moved(&moved));
    }
    if issue.status_enum() == target {
        bail!("{} is already {}", issue.issue_key, target.title());
    }
    let before: Vec<Uuid> = live_runs(engine, issue.id)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let moved = engine
        .move_declared_as(issue.id, target, Some(user))
        .await?;
    let started = live_runs(engine, issue.id)
        .await?
        .into_iter()
        .find(|(id, _)| !before.contains(id))
        .map(|(id, agent)| json!({ "run": id, "agent": agent }));
    touched.undo = undo::moved(engine, &issue, target, started.is_some()).await?;
    Ok(json!({ "key": moved.issue_key, "status": moved.status, "started": started }))
}

/// What moving a parent did: it starts no run itself, and names the
/// sub-tasks that moved.
fn parent_moved(moved: &ParentMove) -> Value {
    let keys: Vec<&str> = moved
        .moved
        .iter()
        .map(|sub| sub.issue_key.as_str())
        .collect();
    json!({
        "key": moved.parent.issue_key,
        "status": moved.parent.status,
        "started": null,
        "sub_tasks": keys,
        "note": moved.note,
    })
}

/// Cancels the task's live run. A run id, when given, must be one of them.
async fn cancel_run(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let live = live_runs(engine, issue.id).await?;
    let (run, agent) = match args.id("run")? {
        Some(id) => live
            .into_iter()
            .find(|(live, _)| *live == id)
            .ok_or_else(|| {
                anyhow::anyhow!("{} has no queued or running run {id}", issue.issue_key)
            })?,
        None => live
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("{} has no run in progress", issue.issue_key))?,
    };
    engine.cancel_run(run).await?;
    let after = IssueService::new(&engine.db).get(issue.id).await?;
    Ok(json!({ "key": after.issue_key, "cancelled": run, "agent": agent, "status": after.status }))
}

/// Starts the task's newest run again with the same agent, when that run ended
/// badly. A run that succeeded is not retried: the workflow decides what follows it.
async fn retry_run(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    if !live_runs(engine, issue.id).await?.is_empty() {
        bail!("{} already has a run in progress", issue.issue_key);
    }
    let newest = RunService::new(&engine.db)
        .newest_agent_and_status(issue.id)
        .await?;
    let Some((agent, status)) = newest else {
        bail!("{} has no run to retry", issue.issue_key);
    };
    // A failed run's task is blocked with the server's reason: resuming it
    // is what runs the agent again.
    if issue.status == "blocked" && status != "cancelled" {
        engine.resume_issue_as(issue.id, "", Some(user)).await?;
        let run = RunService::new(&engine.db).live_on(issue.id).await?;
        return Ok(json!({
            "key": issue.issue_key,
            "run": run.as_ref().map(|run| run.id),
            "status": run.map(|run| run.status),
        }));
    }
    if !matches!(status.as_str(), "failed" | "timed_out" | "cancelled") {
        bail!(
            "the last run of {} is {status}; only a failed, timed out or cancelled run is retried",
            issue.issue_key
        );
    }
    let run = engine.start_run(issue.id, Some(agent), None).await?;
    let name = AgentService::new(&engine.db)
        .find(agent)
        .await?
        .map(|agent| agent.name);
    Ok(json!({ "key": issue.issue_key, "run": run.id, "agent": name, "status": run.status }))
}

async fn set_priority(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let priority = engine::priority(Some(args.given("priority")))?;
    IssueService::new(&engine.db)
        .set_text(issue.id, TextField::Priority, priority)
        .await?;
    touched.undo = Some(undo::priority(&issue));
    Ok(json!({ "key": issue.issue_key, "priority": priority }))
}

async fn list_notes(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let notes: Vec<Value> = MemoryService::new(&engine.db)
        .list(
            workspace,
            args.text("scope"),
            args.text("query"),
            args.flag("include_archived", false),
        )
        .await?
        .into_iter()
        .map(|n| {
            json!({ "id": n.id, "scope": n.scope, "scope_ref": n.scope_ref, "kind": n.kind,
                    "title": n.title, "body": n.body, "archived": n.archived_at.is_some(),
                    "updated_at": n.updated_at.to_rfc3339() })
        })
        .collect();
    Ok(json!({ "notes": notes }))
}

async fn archive_note(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let Some(id) = args.id("id")? else {
        bail!("archive_note needs id");
    };
    let workspace = MemoryService::new(&engine.db)
        .workspace_for_member(id, user)
        .await?;
    let Some(workspace) = workspace else {
        bail!("no such note: {id}");
    };
    touched.workspace = Some(workspace);
    let notes = MemoryService::new(&engine.db);
    let was_archived = notes.get(id).await?.archived_at.is_some();
    let archived = args.flag("archived", true);
    let note = notes.archive(id, archived).await?;
    touched.undo = undo::note(id, archived, was_archived);
    Ok(json!({ "id": note.id, "archived": note.archived_at.is_some() }))
}
