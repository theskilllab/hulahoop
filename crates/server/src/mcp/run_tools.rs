//! The tools a run token has. Every one acts on the token's own run and task.
//! Turn results are recorded here and applied by `Engine::complete_run`.

use super::change_tools::{assignee_json, milestone_json};
use super::marker_tools::add_ready;
use super::tools::{Args, VERDICTS};
use super::{
    ask_tools, branch_tools, checklist_tools, folder_tools, link_tools, proposal_tools,
    pull_request_tools, release_tools, repository_tools, return_tools, room_tools, split_tools,
};
use crate::api;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::comments::Said;
use crate::services::memories::Saved;
use crate::services::IssueService;
use crate::services::{
    AgentService, ArtifactService, CommentService, MemoryService, ProjectService, RepoService,
    RunService,
};
use crate::splits::{Merge, OtherEntry};
use anyhow::{bail, Result};
use hulahoop_core::memory;
use hulahoop_core::memory::SCOPES;
use hulahoop_core::memory::{MemoryLine, KINDS, MEMORY_TITLE_MAX, MEMORY_WRITES_PER_RUN};
use hulahoop_core::runspec::MAX_COMMENT_BYTES;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

pub(super) const QUESTION_MAX_BYTES: usize = 4096;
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
        "return_task" => return_tools::record(engine, run, issue, args).await,
        "ask_for_build_room" => room_tools::ask(engine, run).await,
        "ask_for_folder" => folder_tools::ask(engine, run, args).await,
        "record_repository" => repository_tools::record(engine, run, args).await,
        "name_commit" => name_commit(engine, run, args.given("title")).await,
        "name_branch" => branch_tools::name(engine, issue, args).await,
        "describe_pull_request" => pull_request_tools::describe(engine, issue, args).await,
        "save_note" => save_note(engine, run, issue, args).await,
        "search_notes" => search_notes(engine, run, issue, args).await,
        "read_task" => task_json(engine, &IssueService::new(&engine.db).get(issue.id).await?).await,
        "read_comments" => comments_json(engine, issue.id, args.text("since")).await,
        "list_artifacts" => {
            let listed = artifacts(engine, issue).await?;
            Ok(json!({ "artifacts": listed.iter().map(|a| a.entry.clone()).collect::<Vec<_>>() }))
        }
        "read_artifact" => read_artifact(engine, issue, args.given("id")).await,
        "read_pull_request" => read_pull_request(engine, run, issue).await,
        "choose_repository" => choose_repository(engine, run, issue, args).await,
        "propose_task" => proposal_tools::propose(engine, run, issue, args).await,
        "propose_split" => split_tools::propose(engine, run, issue, args).await,
        "read_checklist" => checklist_tools::read(engine, issue, args).await,
        "check_item" => checklist_tools::check(engine, run, issue, args).await,
        "list_releases" | "preview_release" => release_tools::run(engine, issue, tool, args).await,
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
    let issue = IssueService::new(&engine.db).get(issue.id).await?;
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
    RunService::new(&engine.db)
        .record_verdict(run.id, verdict)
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
    RunService::new(&engine.db)
        .record_question(run.id, question)
        .await?;
    Ok(json!({ "recorded": "question", "takes_effect": "when the turn ends" }))
}

async fn name_commit(engine: &Engine, run: &Run, title: &str) -> Result<Value> {
    let Some(title) = hulahoop_core::clean_commit_subject(title) else {
        bail!("a commit title needs words");
    };
    RunService::new(&engine.db)
        .record_commit_title(run.id, &title)
        .await?;
    Ok(json!({ "recorded": "commit", "title": title }))
}

/// Saved at once, with the near-duplicate rule every note follows.
async fn save_note(engine: &Engine, run: &Run, issue: &Issue, args: &Args) -> Result<Value> {
    let saved = RunService::new(&engine.db).notes_saved(run.id).await?;
    if saved >= MEMORY_WRITES_PER_RUN as i64 {
        bail!("a run saves at most {MEMORY_WRITES_PER_RUN} notes");
    }
    let kind = args.given("kind");
    let line = MemoryLine {
        scope: args.given("scope").trim().to_string(),
        kind: kind.to_string(),
        title: memory::one_line(args.given("title")),
        body: memory::clean_body(kind, args.given("body")),
    };
    let base = line.scope.split(':').next().unwrap_or_default();
    if !SCOPES.contains(&base) {
        bail!("scope is workspace, project, repository, agent, agent:<name> or person:<name>");
    }
    if !KINDS.contains(&line.kind.as_str()) {
        bail!("kind must be one of {}", KINDS.join(", "));
    }
    if line.title.is_empty() || line.title.chars().count() > MEMORY_TITLE_MAX {
        bail!("a title has 1 to {MEMORY_TITLE_MAX} characters");
    }
    let body_max = memory::body_max(kind);
    if line.body.is_empty() || line.body.chars().count() > body_max {
        bail!("a body has 1 to {body_max} characters");
    }
    let note = MemoryService::new(&engine.db)
        .from_line(run, issue, line)
        .await?;
    let (outcome, id) = match MemoryService::new(&engine.db).save(&note).await? {
        Saved::Added(id) => ("added", Some(id)),
        Saved::Updated(id) => ("updated", Some(id)),
        Saved::Replaced { new, .. } => ("replaced", Some(new)),
        Saved::Skipped => ("unchanged", None),
    };
    RunService::new(&engine.db).count_note(run.id).await?;
    Ok(json!({ "saved": outcome, "id": id }))
}

/// The notes in the run's reach: the workspace's, the people's, its project's,
/// its own agent's and those of every repository of its project, each of the
/// last named by its repository.
async fn search_notes(engine: &Engine, run: &Run, issue: &Issue, args: &Args) -> Result<Value> {
    let limit = args
        .number("limit")
        .unwrap_or(SEARCH_LIMIT)
        .clamp(1, SEARCH_LIMIT_MAX);
    let agent = AgentService::new(&engine.db).get(run.agent_id).await?.name;
    let project = issue
        .project_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    let repositories = sibling_repositories(engine, run).await?;
    let notes: Vec<Value> = MemoryService::new(&engine.db)
        .list(issue.workspace_id, None, Some(args.given("query")), false)
        .await?
        .into_iter()
        .filter(|note| match note.scope.as_str() {
            "workspace" | "person" => true,
            "project" => note.scope_ref == project,
            "agent" => note.scope_ref == agent,
            "repository" => repositories.contains_key(&note.scope_ref),
            _ => false,
        })
        .take(limit as usize)
        .map(|note| {
            let mut found = json!({ "id": note.id, "scope": note.scope, "kind": note.kind,
                "title": note.title, "body": note.body, "updated_at": note.updated_at.to_rfc3339() });
            if let Some(name) = repositories.get(&note.scope_ref) {
                found["repository"] = json!(name);
            }
            found
        })
        .collect();
    Ok(json!({ "notes": notes }))
}

/// The names of the repositories of the run's project, by id as a note's
/// `scope_ref` holds it. A run with no repository reaches none.
async fn sibling_repositories(engine: &Engine, run: &Run) -> Result<HashMap<String, String>> {
    let Some(repo_id) = run.repo_id else {
        return Ok(HashMap::new());
    };
    let repos = RepoService::new(&engine.db);
    let project_id = repos.get(repo_id).await?.project_id;
    Ok(repos
        .of_project(project_id)
        .await?
        .into_iter()
        .map(|repo| (repo.id.to_string(), repo.name))
        .collect())
}

/// `read_task`'s answer, for either token kind.
pub(super) async fn task_json(engine: &Engine, issue: &Issue) -> Result<Value> {
    let project: Option<(Uuid, String)> = match issue.project_id {
        Some(id) => ProjectService::new(&engine.db)
            .find(id)
            .await?
            .map(|project| (project.id, project.name)),
        None => None,
    };
    let plan = api::run_plan(engine, issue.id).await?;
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
            let name = RepoService::new(&engine.db).get(repo_id).await?.name;
            let choice = engine.repository_choice(issue.id).await?;
            json!({ "name": name, "chosen_by": choice.as_ref().map(|c| &c.agent),
                    "reason": choice.as_ref().map(|c| &c.reason) })
        }
        None => Value::Null,
    };
    let mut task = json!({
        "id": issue.id,
        "key": issue.issue_key,
        "title": issue.title,
        "body": issue.body,
        "status": issue.status,
        "priority": issue.priority,
        "milestone": milestone_json(engine, issue).await?,
        "assignee": assignee_json(engine, issue).await?,
        "project": project.map(|(id, name)| json!({ "id": id, "name": name })),
        "repository": repository,
        "pull_request": issue.pr_number.map(|number| json!({ "number": number, "url": issue.pr_url })),
        "plan": plan.map(|plan| json!({ "title": plan.title, "author": plan.author,
                                         "updated_at": plan.updated_at, "content": plan.content })),
        "merge_order": merge_order,
        "siblings": siblings,
        "lumi_question": ask_tools::open_question_json(engine, issue).await?,
    });
    if let Some(fields) = task.as_object_mut() {
        fields.extend(link_tools::link_fields(engine, issue).await?);
    }
    add_ready(&mut task, issue);
    Ok(task)
}

/// `read_comments`' answer, for either token kind: every comment on the task,
/// oldest first, or those after `since`.
pub(super) async fn comments_json(
    engine: &Engine,
    issue_id: Uuid,
    since: Option<&str>,
) -> Result<Value> {
    let rows = CommentService::new(&engine.db)
        .since(issue_id, since)
        .await?;
    let mut comments = Vec::with_capacity(rows.len());
    for Said {
        id,
        author_type,
        author_id,
        body,
        pinned,
        created_at,
        replies_to_comment_id,
    } in rows
    {
        comments.push(json!({
            "id": id,
            "author": engine.author_name(&author_type, author_id.as_deref()).await?,
            "author_type": author_type,
            "body": cut(&body, MAX_COMMENT_BYTES),
            "pinned": pinned,
            "created_at": created_at,
            "replies_to": replies_to_comment_id,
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
    /// Where a file's bytes sit on disk; `None` for a document.
    path: Option<PathBuf>,
}

/// A `list_artifacts` entry.
fn entry(id: Uuid, title: &str, filename: &str, mime: &str, size: i64, from: &str) -> Value {
    json!({ "id": id, "title": title, "filename": filename, "mime": mime, "size": size, "from": from })
}

/// A document's text as a `list_artifacts` entry named `filename`.
fn document(id: Uuid, title: &str, filename: &str, text: String, from: &str) -> Listed {
    Listed {
        entry: entry(
            id,
            title,
            filename,
            "text/markdown",
            text.len() as i64,
            from,
        ),
        document: Some(text),
        path: None,
    }
}

/// The task's files, its plan, and its project's artifacts with their files.
async fn artifacts(engine: &Engine, issue: &Issue) -> Result<Vec<Listed>> {
    let store = ArtifactService::new(&engine.db);
    let mut out = Vec::new();
    for file in store.files_of_issue(issue.id).await? {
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
            path: Some(store.task_file_path(&file)),
        });
    }
    if let Some(plan) = store.plan_of_issue(issue.id).await? {
        out.push(document(
            plan.id,
            &plan.title,
            "plan.md",
            plan.content,
            "plan",
        ));
    }
    let Some(project) = issue.project_id else {
        return Ok(out);
    };
    for artifact in store.of_project(project).await? {
        // A project artifact with no text is only the files it holds.
        if !artifact.content.trim().is_empty() {
            let filename = format!("{}.md", artifact.title);
            out.push(document(
                artifact.id,
                &artifact.title,
                &filename,
                artifact.content.clone(),
                "project",
            ));
        }
        for file in store.files(artifact.id).await? {
            out.push(Listed {
                entry: entry(
                    file.id,
                    &artifact.title,
                    &file.filename,
                    &file.mime,
                    file.size,
                    "project",
                ),
                document: None,
                path: Some(store.file_path(&file)),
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
        if let Some(Ok(text)) = found.path.as_ref().map(fs::read_to_string) {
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
