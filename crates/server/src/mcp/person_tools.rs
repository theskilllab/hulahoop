//! The tools a person's credential has, with that person's workspace
//! membership: what the same GraphQL operations allow a member.

use super::run_tools::{comments_json, task_json};
use super::tools::Args;
use super::Touched;
use super::{change_tools, checklist_tools, link_tools, proposal_tools, report_tools, split_tools};
use crate::auth;
use crate::engine::Engine;
use crate::model::Issue;
use crate::parents::ParentMove;
use crate::services::issues::TextField;
use crate::services::{
    AgentService, CommentService, IssueService, MemberService, MemoryService, ProjectService,
    RunService,
};
use crate::tasks::NewIssue;
use crate::{db, engine};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// How many rows each list in `updates` carries at most.
const UPDATES_LIMIT: i64 = 100;

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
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
        "comment" => comment(engine, user, args, touched).await,
        "answer_question" => answer_question(engine, user, args, touched).await,
        "list_notes" => {
            list_notes(engine, workspace(engine, user, args, touched).await?, args).await
        }
        "archive_note" => archive_note(engine, user, args, touched).await,
        "move_task" => move_task(engine, user, args, touched).await,
        "cancel_run" => cancel_run(engine, user, args, touched).await,
        "retry_run" => retry_run(engine, user, args, touched).await,
        "set_priority" => set_priority(engine, user, args, touched).await,
        "updates" => updates(engine, workspace(engine, user, args, touched).await?, args).await,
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
        "read_costs" | "read_run" | "read_effort" => {
            report_tools::call(engine, user, tool, args, touched).await
        }
        other if link_tools::offers(other) => {
            link_tools::call(engine, user, other, args, touched).await
        }
        other if split_tools::offers(other) => {
            split_tools::call(engine, user, other, args, touched).await
        }
        other => bail!("no person tool {other}"),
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
    let rows = ProjectService::new(&engine.db).list(workspace).await?;
    let projects: Vec<Value> = rows
        .into_iter()
        .map(|project| json!({ "id": project.id, "name": project.name, "prefix": project.key_prefix() }))
        .collect();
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
        )
        .await?;
    let tasks: Vec<Value> = issues
        .into_iter()
        .map(|i| {
            json!({ "id": i.id, "key": i.issue_key, "title": i.title, "status": i.status,
                    "priority": i.priority, "project": i.project_id,
                    "updated_at": i.updated_at.to_rfc3339() })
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

async fn comment(engine: &Engine, user: Uuid, args: &Args, touched: &mut Touched) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let body = args.given("body").trim();
    if body.is_empty() {
        bail!("a comment needs words");
    }
    let id = engine.human_comment(issue.id, Some(user), body).await?;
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
    let note = MemoryService::new(&engine.db)
        .archive(id, args.flag("archived", true))
        .await?;
    Ok(json!({ "id": note.id, "archived": note.archived_at.is_some() }))
}

/// What changed in `workspace` since the `since` argument. Moves and finished
/// runs are deltas; waiting questions and ready pull requests are state.
async fn updates(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let since = args.given("since");
    if chrono::DateTime::parse_from_rfc3339(since).is_err() {
        bail!("since is an RFC 3339 time, such as 2026-01-31T09:00:00Z");
    }
    let now = db::now_rfc3339();
    let issues = IssueService::new(&engine.db);
    let moved = issues.moved_since(workspace, since, UPDATES_LIMIT).await?;
    let finished = RunService::new(&engine.db)
        .ended_since(workspace, since, UPDATES_LIMIT)
        .await?;
    let waiting = issues.waiting_on_a_person(workspace, UPDATES_LIMIT).await?;
    let ready = issues.ready_for_review(workspace, UPDATES_LIMIT).await?;
    let after =
        |at: &Option<String>| -> Result<bool> {
            let Some(at) = at else { return Ok(false) };
            Ok(chrono::DateTime::parse_from_rfc3339(at)?
                > chrono::DateTime::parse_from_rfc3339(since)?)
        };
    let mut questions = Vec::new();
    for (key, id, title, question, asked_at) in waiting {
        let new = after(&asked_at)?;
        questions.push(
            json!({ "key": key, "id": id, "title": title, "question": question,
                               "asked_at": asked_at, "new": new }),
        );
    }
    let mut pulls = Vec::new();
    for (key, id, title, number, url, at) in ready {
        let new = after(&at)?;
        pulls.push(
            json!({ "key": key, "id": id, "title": title, "number": number, "url": url,
                           "since": at, "new": new }),
        );
    }
    Ok(json!({
        "now": now,
        "tasks_moved": moved.into_iter().map(|(key, id, title, from, to, actor, at)| {
            json!({ "key": key, "id": id, "title": title, "from": from, "to": to, "actor": actor, "at": at })
        }).collect::<Vec<_>>(),
        "runs_finished": finished.into_iter().map(|(id, task, agent, status, error, finished_at)| {
            json!({ "id": id, "task": task, "agent": agent, "status": status, "error": error,
                    "finished_at": finished_at })
        }).collect::<Vec<_>>(),
        "questions_waiting": questions,
        "pull_requests_ready": pulls,
    }))
}
