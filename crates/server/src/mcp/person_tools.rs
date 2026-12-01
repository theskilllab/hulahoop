//! The tools a person's credential has, with that person's workspace
//! membership: what the same GraphQL operations allow a member.

use super::run_tools::{comments_json, task_json};
use super::tools::Args;
use super::Touched;
use crate::auth;
use crate::engine::Engine;
use crate::model::Issue;
use crate::tasks::NewIssue;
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
        other => bail!("no person tool {other}"),
    }
}

/// The `workspace` argument, or the primary workspace; the caller must be a
/// member.
async fn workspace(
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

async fn member(engine: &Engine, user: Uuid, workspace: Uuid) -> Result<()> {
    if auth::role_in(&engine.db, user, workspace).await?.is_none() {
        bail!("you are not a member of workspace {workspace}");
    }
    Ok(())
}

/// The `task` argument: an id, or a key in one of the caller's workspaces. A
/// task outside them is "no such task", whichever way it was named.
async fn task(engine: &Engine, user: Uuid, args: &Args, touched: &mut Touched) -> Result<Issue> {
    let named = args.given("task").trim();
    let found: Vec<Uuid> = sqlx::query_scalar(
        "select i.id from issues i
          where (i.id = ? or upper(i.issue_key) = upper(?))
            and i.workspace_id in (select workspace_id from workspace_members where user_id = ?)",
    )
    .bind(Uuid::try_parse(named).ok())
    .bind(named)
    .bind(user)
    .fetch_all(&engine.db.pool)
    .await?;
    let id = match found.as_slice() {
        [id] => *id,
        [] => bail!("no such task: {named}"),
        _ => bail!("{named} names a task in more than one of your workspaces; pass its id"),
    };
    let issue = engine.issue(id).await?;
    touched.workspace = Some(issue.workspace_id);
    touched.issue = Some(issue.id);
    Ok(issue)
}

async fn list_projects(engine: &Engine, workspace: Uuid) -> Result<Value> {
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        "select id, name, prefix from projects where workspace_id = ? order by created_at, id",
    )
    .bind(workspace)
    .fetch_all(&engine.db.pool)
    .await?;
    let projects: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, prefix)| json!({ "id": id, "name": name, "prefix": prefix }))
        .collect();
    Ok(json!({ "projects": projects }))
}

async fn list_tasks(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let issues = engine
        .list_issues(
            workspace,
            args.id("project")?,
            args.text("status"),
            args.flag("include_done", false),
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

type RunRow = (
    Uuid,
    Option<String>,
    String,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

async fn list_runs(engine: &Engine, issue: Uuid) -> Result<Value> {
    let rows: Vec<RunRow> = sqlx::query_as(
        "select r.id, a.name, r.status, r.attempt, r.started_at, r.finished_at, r.summary, r.error
           from runs r left join agents a on a.id = r.agent_id
          where r.issue_id = ? order by r.created_at desc, r.id desc",
    )
    .bind(issue)
    .fetch_all(&engine.db.pool)
    .await?;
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
        (None, Some(project)) => {
            sqlx::query_scalar("select workspace_id from projects where id = ?")
                .bind(project)
                .fetch_optional(&engine.db.pool)
                .await?
                .ok_or_else(|| anyhow::anyhow!("no such project: {project}"))?
        }
        (None, None) => auth::primary_workspace(&engine.db).await?,
    };
    member(engine, user, workspace_id).await?;
    touched.workspace = Some(workspace_id);
    if let Some(project) = project_id {
        let owner: Option<Uuid> =
            sqlx::query_scalar("select workspace_id from projects where id = ?")
                .bind(project)
                .fetch_optional(&engine.db.pool)
                .await?;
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
    let created_at: String = sqlx::query_scalar("select created_at from comments where id = ?")
        .bind(id)
        .fetch_one(&engine.db.pool)
        .await?;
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
    let resumed = engine.resume_issue_as(issue.id, answer, Some(user)).await?;
    Ok(json!({ "key": resumed.issue_key, "status": resumed.status }))
}

/// The task's queued or running runs, newest first, each with its agent's name.
async fn live_runs(engine: &Engine, issue: Uuid) -> Result<Vec<(Uuid, Option<String>)>> {
    Ok(sqlx::query_as(
        "select r.id, a.name from runs r left join agents a on a.id = r.agent_id
          where r.issue_id = ? and r.status in ('queued', 'running')
          order by r.created_at desc, r.id desc",
    )
    .bind(issue)
    .fetch_all(&engine.db.pool)
    .await?)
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
    let after = engine.issue(issue.id).await?;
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
    let newest: Option<(Uuid, String)> = sqlx::query_as(
        "select agent_id, status from runs where issue_id = ?
          order by created_at desc, id desc limit 1",
    )
    .bind(issue.id)
    .fetch_optional(&engine.db.pool)
    .await?;
    let Some((agent, status)) = newest else {
        bail!("{} has no run to retry", issue.issue_key);
    };
    if !matches!(status.as_str(), "failed" | "timed_out" | "cancelled") {
        bail!(
            "the last run of {} is {status}; only a failed, timed out or cancelled run is retried",
            issue.issue_key
        );
    }
    let run = engine.start_run(issue.id, Some(agent), None).await?;
    let name: Option<String> = sqlx::query_scalar("select name from agents where id = ?")
        .bind(agent)
        .fetch_optional(&engine.db.pool)
        .await?;
    Ok(json!({ "key": issue.issue_key, "run": run.id, "agent": name, "status": run.status }))
}

async fn set_priority(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    let priority = crate::engine::priority(Some(args.given("priority")))?;
    sqlx::query("update issues set priority = ?, updated_at = ? where id = ?")
        .bind(priority)
        .bind(crate::db::now_rfc3339())
        .bind(issue.id)
        .execute(&engine.db.pool)
        .await?;
    Ok(json!({ "key": issue.issue_key, "priority": priority }))
}

async fn list_notes(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let notes: Vec<Value> = engine
        .memories(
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
    let workspace: Option<Uuid> = sqlx::query_scalar(
        "select workspace_id from memories where id = ?
            and workspace_id in (select workspace_id from workspace_members where user_id = ?)",
    )
    .bind(id)
    .bind(user)
    .fetch_optional(&engine.db.pool)
    .await?;
    let Some(workspace) = workspace else {
        bail!("no such note: {id}");
    };
    touched.workspace = Some(workspace);
    let note = engine
        .archive_memory(id, args.flag("archived", true))
        .await?;
    Ok(json!({ "id": note.id, "archived": note.archived_at.is_some() }))
}

type Moved = (
    String,
    Uuid,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);
type Finished = (
    Uuid,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
);
type Waiting = (String, Uuid, String, Option<String>, Option<String>);
type Ready = (String, Uuid, String, i64, Option<String>, Option<String>);

/// What changed in `workspace` since the `since` argument. Moves and finished
/// runs are deltas; waiting questions and ready pull requests are state.
async fn updates(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let since = args.given("since");
    if chrono::DateTime::parse_from_rfc3339(since).is_err() {
        bail!("since is an RFC 3339 time, such as 2026-01-31T09:00:00Z");
    }
    let now = crate::db::now_rfc3339();
    let pool = &engine.db.pool;
    let moved: Vec<Moved> = sqlx::query_as(
        "select i.issue_key, i.id, i.title, e.from_status, e.to_status, u.name, e.created_at
           from issue_events e join issues i on i.id = e.issue_id
           left join users u on u.id = e.actor_id
          where i.workspace_id = ? and e.kind = 'status'
            and julianday(e.created_at) > julianday(?)
          order by julianday(e.created_at), e.rowid limit ?",
    )
    .bind(workspace)
    .bind(since)
    .bind(UPDATES_LIMIT)
    .fetch_all(pool)
    .await?;
    let finished: Vec<Finished> = sqlx::query_as(
        "select r.id, i.issue_key, a.name, r.status, r.error, r.finished_at
           from runs r join issues i on i.id = r.issue_id
           left join agents a on a.id = r.agent_id
          where i.workspace_id = ?
            and r.status in ('succeeded', 'failed', 'timed_out', 'cancelled')
            and julianday(r.finished_at) > julianday(?)
          order by julianday(r.finished_at), r.id limit ?",
    )
    .bind(workspace)
    .bind(since)
    .bind(UPDATES_LIMIT)
    .fetch_all(pool)
    .await?;
    let waiting: Vec<Waiting> = sqlx::query_as(
        "select i.issue_key, i.id, i.title, c.body,
                (select max(e.created_at) from issue_events e
                  where e.issue_id = i.id and e.kind = 'status' and e.to_status = 'blocked')
           from issues i left join comments c on c.id = i.pinned_comment_id
          where i.workspace_id = ? and i.status = 'blocked'
          order by i.updated_at limit ?",
    )
    .bind(workspace)
    .bind(UPDATES_LIMIT)
    .fetch_all(pool)
    .await?;
    let ready: Vec<Ready> = sqlx::query_as(
        "select i.issue_key, i.id, i.title, i.pr_number, i.pr_url,
                (select max(e.created_at) from issue_events e
                  where e.issue_id = i.id and e.kind = 'status' and e.to_status = 'in_review')
           from issues i
          where i.workspace_id = ? and i.status = 'in_review' and i.pr_number is not null
            and not exists (select 1 from runs r where r.issue_id = i.id
                             and r.status in ('queued', 'running'))
          order by i.updated_at limit ?",
    )
    .bind(workspace)
    .bind(UPDATES_LIMIT)
    .fetch_all(pool)
    .await?;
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
