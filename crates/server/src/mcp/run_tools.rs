//! The tools a run token has. Every one acts on the token's own run and task.
//! Turn results are recorded here and applied by `Engine::complete_run`.

use super::tools::{Args, VERDICTS};
use crate::engine::Engine;
use crate::memories::Saved;
use crate::model::{Issue, Run};
use crate::splits::{Merge, OtherEntry};
use anyhow::{bail, Result};
use hulahoop_core::memory::{
    MemoryLine, KINDS, MEMORY_BODY_MAX, MEMORY_TITLE_MAX, MEMORY_WRITES_PER_RUN,
};
use hulahoop_core::runspec::MAX_COMMENT_BYTES;
use serde_json::{json, Value};
use std::path::PathBuf;
use uuid::Uuid;

const QUESTION_MAX_BYTES: usize = 4096;
const SEARCH_LIMIT: i64 = 10;
const SEARCH_LIMIT_MAX: i64 = 50;
/// The largest artifact `read_artifact` returns as text; past it, a path.
const ARTIFACT_TEXT_MAX: i64 = 256 * 1024;

pub(super) async fn call(
    engine: &Engine,
    run: &Run,
    issue: &Issue,
    tool: &str,
    args: &Args,
) -> Result<Value> {
    if let Some(named) = args.text("task") {
        own_task(issue, named)?;
    }
    match tool {
        "record_verdict" => record_verdict(engine, run, args.given("verdict")).await,
        "ask_question" => ask_question(engine, run, args.given("question")).await,
        "name_commit" => name_commit(engine, run, args.given("title")).await,
        "save_note" => save_note(engine, run, issue, args).await,
        "search_notes" => search_notes(engine, run, issue, args).await,
        "read_task" => task_json(engine, &engine.issue(issue.id).await?).await,
        "read_comments" => comments_json(engine, issue.id, args.text("since")).await,
        "list_artifacts" => {
            let listed = artifacts(engine, issue).await?;
            Ok(json!({ "artifacts": listed.iter().map(|a| a.entry.clone()).collect::<Vec<_>>() }))
        }
        "read_artifact" => read_artifact(engine, issue, args.given("id")).await,
        "read_pull_request" => read_pull_request(engine, run, issue).await,
        "choose_repository" => choose_repository(engine, run, issue, args).await,
        other => bail!("no run tool {other}"),
    }
}

/// Records the repository and the other repositories the work needs; both
/// take effect when the turn hands the task on.
async fn choose_repository(
    engine: &Engine,
    run: &Run,
    issue: &Issue,
    args: &Args,
) -> Result<Value> {
    let issue = engine.issue(issue.id).await?;
    let mut others = Vec::new();
    for item in args.items("others") {
        let Some(merge) = Merge::parse(item.given("merge")) else {
            bail!("merge is before or after");
        };
        others.push(OtherEntry {
            repository: item.given("repository").to_string(),
            plan: item.given("plan").to_string(),
            merge,
            title: item.text("title").map(str::to_string),
        });
    }
    let repo = engine
        .record_repository_choice(
            run,
            &issue,
            args.given("repository"),
            args.given("reason"),
            &others,
        )
        .await?;
    let mut answer = json!({ "recorded": "repository", "repository": repo.name,
                             "takes_effect": "when the turn ends with a verdict" });
    if !others.is_empty() {
        answer["others"] = others
            .iter()
            .map(|other| json!({ "repository": other.repository.trim(), "merge": other.merge.as_str() }))
            .collect();
    }
    Ok(answer)
}

/// Refuses a `task` argument that names anything but the token's task.
fn own_task(issue: &Issue, named: &str) -> Result<()> {
    let named = named.trim();
    if named == issue.id.to_string() || named.eq_ignore_ascii_case(&issue.issue_key) {
        return Ok(());
    }
    bail!("this token is limited to {}", issue.issue_key)
}

async fn record_verdict(engine: &Engine, run: &Run, verdict: &str) -> Result<Value> {
    if !VERDICTS.contains(&verdict) {
        bail!("the verdict is one of {}", VERDICTS.join(", "));
    }
    upsert(
        engine,
        run.id,
        "verdict = excluded.verdict, question = null",
        Some(verdict),
        None,
        None,
    )
    .await?;
    Ok(json!({ "recorded": "verdict", "verdict": verdict, "takes_effect": "when the turn ends" }))
}

async fn ask_question(engine: &Engine, run: &Run, question: &str) -> Result<Value> {
    let question = question.trim();
    if question.is_empty() {
        bail!("a question needs words");
    }
    if question.len() > QUESTION_MAX_BYTES {
        bail!("a question is at most {QUESTION_MAX_BYTES} bytes");
    }
    upsert(
        engine,
        run.id,
        "question = excluded.question, verdict = null",
        None,
        Some(question),
        None,
    )
    .await?;
    Ok(json!({ "recorded": "question", "takes_effect": "when the turn ends" }))
}

async fn name_commit(engine: &Engine, run: &Run, title: &str) -> Result<Value> {
    let Some(title) = hulahoop_core::clean_commit_subject(title) else {
        bail!("a commit title needs words");
    };
    upsert(
        engine,
        run.id,
        "commit_title = excluded.commit_title",
        None,
        None,
        Some(&title),
    )
    .await?;
    Ok(json!({ "recorded": "commit", "title": title }))
}

/// Writes one turn result; `set` says which columns an existing row takes.
async fn upsert(
    engine: &Engine,
    run_id: Uuid,
    set: &str,
    verdict: Option<&str>,
    question: Option<&str>,
    commit_title: Option<&str>,
) -> Result<()> {
    sqlx::query(&format!(
        "insert into run_turn_results (run_id, verdict, question, commit_title, updated_at)
         values (?, ?, ?, ?, ?)
         on conflict(run_id) do update set {set}, updated_at = excluded.updated_at"
    ))
    .bind(run_id)
    .bind(verdict)
    .bind(question)
    .bind(commit_title)
    .bind(crate::db::now_rfc3339())
    .execute(&engine.db.pool)
    .await?;
    Ok(())
}

/// Saved at once, with the near-duplicate rule every note follows.
async fn save_note(engine: &Engine, run: &Run, issue: &Issue, args: &Args) -> Result<Value> {
    let saved: i64 = sqlx::query_scalar(
        "select coalesce((select notes_saved from run_turn_results where run_id = ?), 0)",
    )
    .bind(run.id)
    .fetch_one(&engine.db.pool)
    .await?;
    if saved >= MEMORY_WRITES_PER_RUN as i64 {
        bail!("a run saves at most {MEMORY_WRITES_PER_RUN} notes");
    }
    let line = MemoryLine {
        scope: args.given("scope").trim().to_string(),
        kind: args.given("kind").to_string(),
        title: hulahoop_core::memory::one_line(args.given("title")),
        body: hulahoop_core::memory::one_line(args.given("body")),
    };
    let base = line.scope.split(':').next().unwrap_or_default();
    if !hulahoop_core::memory::SCOPES.contains(&base) {
        bail!("scope is workspace, project, agent, agent:<name> or person:<name>");
    }
    if !KINDS.contains(&line.kind.as_str()) {
        bail!("kind must be one of {}", KINDS.join(", "));
    }
    if line.title.is_empty() || line.title.chars().count() > MEMORY_TITLE_MAX {
        bail!("a title has 1 to {MEMORY_TITLE_MAX} characters");
    }
    if line.body.is_empty() || line.body.chars().count() > MEMORY_BODY_MAX {
        bail!("a body has 1 to {MEMORY_BODY_MAX} characters");
    }
    let note = engine.memory_from_line(run, issue, line).await?;
    let (outcome, id) = match engine.save_memory(&note).await? {
        Saved::Added(id) => ("added", Some(id)),
        Saved::Updated(id) => ("updated", Some(id)),
        Saved::Replaced { new, .. } => ("replaced", Some(new)),
        Saved::Skipped => ("unchanged", None),
    };
    sqlx::query(
        "insert into run_turn_results (run_id, notes_saved, updated_at) values (?, 1, ?)
         on conflict(run_id) do update set notes_saved = notes_saved + 1, updated_at = excluded.updated_at",
    )
    .bind(run.id)
    .bind(crate::db::now_rfc3339())
    .execute(&engine.db.pool)
    .await?;
    Ok(json!({ "saved": outcome, "id": id }))
}

/// The notes in the run's reach: the workspace's, the people's, its project's
/// and its own agent's.
async fn search_notes(engine: &Engine, run: &Run, issue: &Issue, args: &Args) -> Result<Value> {
    let limit = args
        .number("limit")
        .unwrap_or(SEARCH_LIMIT)
        .clamp(1, SEARCH_LIMIT_MAX);
    let agent: String = sqlx::query_scalar("select name from agents where id = ?")
        .bind(run.agent_id)
        .fetch_one(&engine.db.pool)
        .await?;
    let project = issue
        .project_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    let notes: Vec<Value> = engine
        .memories(issue.workspace_id, None, Some(args.given("query")), false)
        .await?
        .into_iter()
        .filter(|note| match note.scope.as_str() {
            "workspace" | "person" => true,
            "project" => note.scope_ref == project,
            "agent" => note.scope_ref == agent,
            _ => false,
        })
        .take(limit as usize)
        .map(|note| {
            json!({ "id": note.id, "scope": note.scope, "kind": note.kind, "title": note.title,
                    "body": note.body, "updated_at": note.updated_at.to_rfc3339() })
        })
        .collect();
    Ok(json!({ "notes": notes }))
}

/// `read_task`'s answer, for either token kind.
pub(super) async fn task_json(engine: &Engine, issue: &Issue) -> Result<Value> {
    let project: Option<(Uuid, String)> = match issue.project_id {
        Some(id) => {
            sqlx::query_as("select id, name from projects where id = ?")
                .bind(id)
                .fetch_optional(&engine.db.pool)
                .await?
        }
        None => None,
    };
    let plan = crate::api::run_plan(engine, issue.id).await?;
    let (merge_order, siblings) = engine.split_of(issue.id).await?;
    let siblings: Vec<Value> = siblings
        .into_iter()
        .map(|s| {
            json!({ "key": s.key, "title": s.title, "status": s.status, "repository": s.repo_name,
                    "merge_order": s.merge_order,
                    "pull_request": s.pr_number.map(|number| json!({ "number": number, "url": s.pr_url })),
                    "settled": s.settled })
        })
        .collect();
    let repository = match issue.repo_id {
        Some(repo_id) => {
            let name: String = sqlx::query_scalar("select name from repos where id = ?")
                .bind(repo_id)
                .fetch_one(&engine.db.pool)
                .await?;
            let choice = engine.repository_choice(issue.id).await?;
            json!({ "name": name, "chosen_by": choice.as_ref().map(|c| &c.agent),
                    "reason": choice.as_ref().map(|c| &c.reason) })
        }
        None => Value::Null,
    };
    Ok(json!({
        "id": issue.id,
        "key": issue.issue_key,
        "title": issue.title,
        "body": issue.body,
        "status": issue.status,
        "priority": issue.priority,
        "project": project.map(|(id, name)| json!({ "id": id, "name": name })),
        "repository": repository,
        "pull_request": issue.pr_number.map(|number| json!({ "number": number, "url": issue.pr_url })),
        "plan": plan.map(|plan| json!({ "title": plan.title, "author": plan.author,
                                         "updated_at": plan.updated_at, "content": plan.content })),
        "merge_order": merge_order,
        "siblings": siblings,
    }))
}

/// `read_comments`' answer, for either token kind: every comment on the task,
/// oldest first, or those after `since`.
pub(super) async fn comments_json(
    engine: &Engine,
    issue_id: Uuid,
    since: Option<&str>,
) -> Result<Value> {
    let rows: Vec<(Uuid, String, Option<String>, String, bool, String)> = sqlx::query_as(
        "select id, author_type, author_id, body, pinned, created_at from comments
          where issue_id = ? and julianday(created_at) > coalesce(julianday(?), 0)
          order by julianday(created_at), rowid",
    )
    .bind(issue_id)
    .bind(since)
    .fetch_all(&engine.db.pool)
    .await?;
    let mut comments = Vec::with_capacity(rows.len());
    for (id, author_type, author_id, body, pinned, created_at) in rows {
        comments.push(json!({
            "id": id,
            "author": engine.author_name(&author_type, author_id.as_deref()).await?,
            "author_type": author_type,
            "body": cut(&body, MAX_COMMENT_BYTES),
            "pinned": pinned,
            "created_at": created_at,
        }));
    }
    Ok(json!({ "comments": comments }))
}

/// `text` cut to at most `limit` bytes, on a character boundary.
fn cut(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// One artifact a run may read, with where its bytes are.
struct Listed {
    entry: Value,
    /// A document's text, when the artifact is one.
    document: Option<String>,
    path: PathBuf,
}

/// A `list_artifacts` entry.
fn entry(id: Uuid, title: &str, filename: &str, mime: &str, size: i64, from: &str) -> Value {
    json!({ "id": id, "title": title, "filename": filename, "mime": mime, "size": size, "from": from })
}

/// The task's files, its plan, and its project's artifacts with their files.
async fn artifacts(engine: &Engine, issue: &Issue) -> Result<Vec<Listed>> {
    let mut out = Vec::new();
    for file in engine.issue_files(issue.id).await? {
        out.push(Listed {
            entry: entry(
                file.id,
                &file.title,
                &file.filename,
                &file.mime,
                file.size,
                "task",
            ),
            document: None,
            path: engine.artifact_path(&file),
        });
    }
    if let Some(plan) = engine.issue_plan(issue.id).await? {
        let size = plan.content.len() as i64;
        out.push(Listed {
            entry: entry(
                plan.id,
                &plan.title,
                "plan.md",
                "text/markdown",
                size,
                "plan",
            ),
            path: engine.artifact_path(&plan),
            document: Some(plan.content),
        });
    }
    let Some(project) = issue.project_id else {
        return Ok(out);
    };
    let project_artifacts: Vec<crate::model::Artifact> = sqlx::query_as(
        "select * from artifacts where project_id = ? and issue_id is null order by created_at, id",
    )
    .bind(project)
    .fetch_all(&engine.db.pool)
    .await?;
    for artifact in project_artifacts {
        let a = &artifact;
        out.push(Listed {
            entry: entry(a.id, &a.title, &a.filename, &a.mime, a.size, "project"),
            document: (!a.content.trim().is_empty()).then(|| a.content.clone()),
            path: engine.artifact_path(a),
        });
        for file in engine.artifact_files(a.id).await? {
            out.push(Listed {
                entry: entry(
                    file.id,
                    &a.title,
                    &file.filename,
                    &file.mime,
                    file.size,
                    "project",
                ),
                document: None,
                path: engine.artifact_file_path(&file),
            });
        }
    }
    Ok(out)
}

async fn read_artifact(engine: &Engine, issue: &Issue, id: &str) -> Result<Value> {
    let wanted = id.trim();
    let Some(found) = artifacts(engine, issue)
        .await?
        .into_iter()
        .find(|a| a.entry["id"].as_str() == Some(wanted))
    else {
        bail!("{wanted} is not one of this task's artifacts");
    };
    let (id, filename) = (&found.entry["id"], &found.entry["filename"]);
    let mime = found.entry["mime"].as_str().unwrap_or_default();
    let size = found.entry["size"].as_i64().unwrap_or_default();
    if let Some(text) = found.document {
        return Ok(json!({ "id": id, "filename": filename, "mime": mime, "text": text }));
    }
    let texty = mime.starts_with("text/") || mime.contains("json") || mime.contains("markdown");
    if texty && size <= ARTIFACT_TEXT_MAX {
        if let Ok(text) = std::fs::read_to_string(&found.path) {
            return Ok(json!({ "id": id, "filename": filename, "mime": mime, "text": text }));
        }
    }
    Ok(json!({ "id": id, "filename": filename, "mime": mime, "size": size, "path": found.path }))
}

async fn read_pull_request(engine: &Engine, run: &Run, issue: &Issue) -> Result<Value> {
    let (Some(repo), Some(number)) = (run.repo_id, issue.pr_number) else {
        return Ok(json!({ "pull_request": null }));
    };
    let feedback = engine.pull_request_feedback(repo, number).await?;
    Ok(json!({ "pull_request": feedback }))
}
