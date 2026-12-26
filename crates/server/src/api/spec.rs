//! The run spec: everything the runner needs to execute one run.

use super::spec_parts::{
    clone_token, project_repos, project_repos_envelope, record_credential, record_sandbox,
    run_comments, run_files, run_plan, run_project_files, run_pull_request,
};
use super::{
    blocked_answer, clone_url, commit_title, host_path, part_of, repository, returned, started_by,
    sub_tasks_input,
};
use crate::engine::Engine;
use crate::mcp;
use crate::model::{Repo, Run};
use crate::services::memories::MemoryIndex;
use crate::services::{
    AgentService, IssueService, MemoryService, ProjectService, RepoService, ReviewService,
    RunService,
};
use crate::skills::TOOLS_SKILL;
use hulahoop_core::contract;
use hulahoop_core::memory::MEMORY_INDEX_BUDGET_TOKENS;
use hulahoop_core::runspec::{
    CheckoutInput, IssueInput, Limits, ParentInput, PreviousReview, ProjectRepoInput, RepoInput,
    RunSpec,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path as FsPath;
use std::path::PathBuf;

/// Everything the runner needs to execute one run, plus the `input.json` the
/// server writes for the agent. Building it here means the runner never reads
/// the database.
/// The run's own agent's newest earlier review of this task and the handover
/// that answers it. Keyed by agent identity, so it holds for any agent name.
async fn previous_review(engine: &Engine, run: &Run) -> anyhow::Result<Option<PreviousReview>> {
    let review = ReviewService::new(&engine.db)
        .previous_by_agent(run.issue_id, run.agent_id, run.id, run.created_at)
        .await?;
    let Some(review) = review else {
        return Ok(None);
    };
    let handover = RunService::new(&engine.db)
        .summary_by_another(
            run.issue_id,
            run.agent_id,
            review.created_at,
            run.created_at,
        )
        .await?;
    Ok(Some(PreviousReview {
        verdict: review.verdict,
        body: review.body,
        handover: handover.flatten().unwrap_or_default(),
    }))
}

pub(super) async fn build_run_spec(engine: &Engine, run: &Run) -> anyhow::Result<Value> {
    Ok(build_spec(engine, run).await?.0)
}

/// `build_run_spec`, plus the memory index it shipped so the claim can record
/// the notes as used.
#[expect(
    clippy::too_many_lines,
    reason = "longer than the limit when it was set; split it"
)]
pub(super) async fn build_spec(engine: &Engine, run: &Run) -> anyhow::Result<(Value, MemoryIndex)> {
    let issue = IssueService::new(&engine.db).get(run.issue_id).await?;
    // A run on a task with no repository has no checkout: the runner gives it an
    // empty scratch directory instead.
    let repo: Option<Repo> = match run.repo_id {
        Some(repo_id) => Some(RepoService::new(&engine.db).get(repo_id).await?),
        None => None,
    };
    let unfinished = match repo {
        Some(_) => RunService::new(&engine.db).unfinished_before(run).await?,
        None => None,
    };
    let mut agent = AgentService::new(&engine.db).get(run.agent_id).await?;
    // The queued run owns the execution identity and its price snapshot.
    // Agent edits after dispatch affect only future runs.
    agent.adapter = run.adapter_snapshot.clone().unwrap_or(agent.adapter);
    agent.model = run.model.clone();
    // The choice made when the run was queued; `connector_id` becomes the
    // connector actually used once the run is claimed. Runs queued before the
    // choice had its own column still read it from `connector_id`.
    agent.connector = run.chosen_connector.clone().or(run.connector_id.clone());
    let (checkout_project, checkout_path) = match &repo {
        Some(repo) => {
            // A task attached to a repository before projects were required may
            // still have none; the repository's own project names the checkout.
            let project = ProjectService::new(&engine.db)
                .get(issue.project_id.unwrap_or(repo.project_id))
                .await?;
            // One checkout per task, shared by its turns. The runner derives the
            // same path from the project and the task itself; this one is for
            // the record.
            let path =
                contract::checkout_dir(&engine.db.data_dir, &project.id.to_string(), &issue.id);
            (Some(project.id), path)
        }
        None => (None, contract::scratch_dir(&engine.db.data_dir, &run.id)),
    };

    // The parent run carries the review body the next attempt has to answer.
    let parent = match run.parent_run_id {
        Some(parent_id) => {
            let parent_run = RunService::new(&engine.db).find(parent_id).await?;
            match parent_run {
                Some(parent_run) => {
                    // The parent is usually the reviewer's own run (the turn
                    // before this one), so the review it wrote counts first; a
                    // review of the parent's work is the older way in.
                    let review = ReviewService::new(&engine.db)
                        .by_or_of_run(parent_run.id)
                        .await?;
                    // A reviewer's verdict is the handover when there is one. Any
                    // other turn hands over through the message it left behind, so
                    // the next agent reads what was decided instead of guessing.
                    let (verdict, body) = match review {
                        Some(review) => (review.verdict, review.body),
                        None => (
                            "handover".to_string(),
                            parent_run.summary.clone().unwrap_or_default(),
                        ),
                    };
                    // A review publishes no head; the work it read is the
                    // newest head the task has.
                    let head_bookmark = match parent_run.head_bookmark {
                        Some(head) => head,
                        None => RunService::new(&engine.db)
                            .newest_head_bookmark(issue.id)
                            .await?
                            .unwrap_or_default(),
                    };
                    Some(ParentInput {
                        head_bookmark,
                        verdict,
                        body,
                    })
                }
                None => None,
            }
        }
        None => None,
    };

    let blocked_answer = blocked_answer::hand_over(engine, &issue, run).await?;

    // Committing is the app's act, so the run gets the app's token. An agent that
    // cannot log in produces nothing, so the adapter's own credential always
    // travels too: a token for the app, a login for the harness.
    let credential = {
        let adapter =
            hulahoop_core::Adapter::parse(&agent.adapter).unwrap_or(hulahoop_core::Adapter::Pi);
        let credential = engine
            .agent_credential(adapter, agent.connector.as_deref(), Some(&agent.model))
            .await?;
        record_credential(engine, run, &credential).await?;
        credential.to_spec()
    };
    // The agent's own token is an installation token for this run's repository,
    // read-only; the app's JWT stays in the runner's job payloads. A repo-less
    // run, or one GitHub would not mint for, gets none.
    let github_token = engine.agent_github_token(repo.as_ref()).await;
    record_sandbox(engine, run).await?;

    let skills = engine.skill_inputs(agent.id).await?;
    // The runner writes these into the checkout before the agent starts; a skill
    // that only exists inside input.json is advertised in the prompt but absent
    // from the path the prompt names.
    let skill_files = serde_json::to_value(&skills)?;
    let memory = MemoryService::new(&engine.db)
        .index(&issue, run.repo_id, &agent.name, MEMORY_INDEX_BUDGET_TOKENS)
        .await?;
    let siblings = project_repos(
        engine,
        issue
            .project_id
            .or(repo.as_ref().map(|repo| repo.project_id)),
    )
    .await?;

    let spec = RunSpec {
        run_id: run.id,
        issue_id: issue.id,
        attempt: run.attempt,
        issue: IssueInput {
            title: issue.title.clone(),
            body: issue.body.clone(),
            priority: issue.priority.clone(),
        },
        repo: repo.as_ref().map(|repo| RepoInput {
            name: repo.name.clone(),
            base_bookmark: repo.base_bookmark.clone(),
        }),
        checkout: CheckoutInput {
            path: checkout_path.clone(),
            base_bookmark: run.base_bookmark.clone(),
        },
        parent,
        previous_review: previous_review(engine, run).await?,
        blocked_answer,
        returned: returned::run_returned(engine, issue.id, run).await?,
        limits: Limits::default(),
        skills,
        memories: memory.notes.clone(),
        files: run_files(engine, issue.id).await?,
        project_files: run_project_files(engine, &issue, FsPath::new(&run.artifact_dir)).await?,
        comments: run_comments(engine, issue.id, run.id).await?,
        plan: run_plan(engine, issue.id).await?,
        pull_request: run_pull_request(engine, &issue, run).await,
        project_repos: siblings
            .iter()
            .map(|sibling| ProjectRepoInput {
                name: sibling.name.clone(),
                description: sibling.description.clone().unwrap_or_default(),
                path: contract::reference_dir(&engine.db.data_dir, &sibling.id),
                base_bookmark: sibling.base_bookmark.clone(),
                own: Some(sibling.id) == run.repo_id,
                full_name: sibling.full_name(),
                empty: sibling.base_empty,
            })
            .collect(),
        part_of: part_of::run_part_of(engine, issue.id).await?,
        sub_tasks: sub_tasks_input::run_sub_tasks(engine, issue.id).await?,
        started_by: started_by::run_started_by(engine, run).await?,
    }
    .truncate_text();
    // The run's own directory is already the run's to read; the artifact
    // store is not, so its files are named one by one.
    let store = engine.db.data_dir.join("artifacts");
    let reference_files: Vec<&PathBuf> = spec
        .files
        .iter()
        .chain(&spec.project_files)
        .map(|file| &file.path)
        .filter(|path| path.starts_with(&store))
        .collect();
    let reference_files = serde_json::to_value(&reference_files)?;

    let input_path = FsPath::new(&run.artifact_dir).join("input.json");
    spec.write(&input_path)?;
    let prompt_path = FsPath::new(&run.artifact_dir).join("prompt.md");
    let choose_from = engine.open_repository_choice(&issue).await?;
    let prompt = engine
        .compose_prompt(
            &agent,
            repo.is_some(),
            &choose_from,
            &memory.index,
            &memory.onboarding,
            repo.as_ref().filter(|_| issue.onboards_repo_id.is_some()),
        )
        .await?;
    let prompt = engine.told_to_ask_first(prompt, run).await?;
    let prompt = Engine::told_what_started_it(prompt, spec.started_by.as_ref());
    fs::write(&prompt_path, &prompt)?;

    // What the runner reads to find the repository. A repo-less run sends nulls
    // and `checkout: "none"`, which tells the runner to skip the clone, the
    // workspace, the checks, the diff and the push.
    let (repo_path, repo_clone_token, vcs, repo_id, repo_clone_url) = match &repo {
        Some(repo) => (
            json!(host_path(repo, &engine.db.data_dir)),
            json!(clone_token(engine, repo).await),
            json!(repo.vcs),
            json!(repo.id),
            json!(clone_url(repo)),
        ),
        None => (
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
        ),
    };
    let checkout_mode = if repo.is_some() { "repo" } else { "none" };

    let mut envelope = json!({
        "run_id": run.id,
        "issue_id": issue.id,
        "attempt": run.attempt,
        "adapter": agent.adapter,
        "model": agent.model,
        "agent_name": agent.name,
        "prompt": prompt,
        "prompt_path": prompt_path,
        "input_path": input_path,
        "repo_path": repo_path,
        "clone_token": repo_clone_token,
        "vcs": vcs,
        "repo_id": repo_id,
        "checkout": checkout_mode,
        "checkout_path": checkout_path,
        "checkout_project_id": checkout_project,
        "clone_url": repo_clone_url,
        "base_bookmark": run.base_bookmark,
        "base_revision": run.base_revision,
        // What a failed attempt at this turn had changed, for the runner to
        // bring into the checkout so the turn carries on from it.
        "unfinished_revision": unfinished,
        // The bookmark the task lands on. A rework starts from the previous head,
        // and the runner moves that work onto the newest base before the turn.
        "repo_base_bookmark": repo.as_ref().map(|repo| repo.base_bookmark.clone()),
        "repository": repository::section_for_run(
            &engine.db,
            repo.as_ref(),
            issue.onboards_repo_id.is_some(),
        )
        .await?,
        "github_token": github_token,
        "sandbox": engine.sandbox_mode(),
        // What this adapter authenticates with: a key in the environment or the
        // credentials file the CLI wrote. Empty when nothing is stored, so the run
        // falls back to whatever the machine's own login gives it.
        "credential": credential,
        "artifact_dir": run.artifact_dir,
        // What the sandbox shows read-only beyond the run's own trees: the
        // task's files and its project's, which live in the artifact store.
        "reference_files": reference_files,
        // Every repository of the project, read through its reference copy.
        "project_repos": project_repos_envelope(engine, &siblings, run.repo_id).await,
        "data_dir": engine.db.data_dir,
        "skills": skill_files,
        "memories": memory.notes.clone(),
        // A commit is named by the title its turn gave through `name_commit`;
        // the task's title is the fallback for a turn that gave none.
        "issue": { "key": issue.issue_key, "title": commit_title(&issue.title) },
        // The connector, opened server-side, travels only on this authenticated
        // channel: the runner needs it to act, the desktop never sees it.
        "caller_role": "run",
        // The address GitHub rewrites into a link to the bot user needs both
        // halves; either missing means the commit keeps the plain app address.
        "commit_app_id": engine.commit_identity().await?.0,
        "commit_app_slug": engine.commit_identity().await?.1,
        "commit_agent_name": agent.name,
        "timeout_minutes": hulahoop_core::AGENT_WALL_CLOCK_MINUTES,
        "diff_line_limit": hulahoop_core::DIFF_LINE_LIMIT,
        "prompt_revision": engine.prompt_revision(&prompt),
        // The run's only credential for the MCP endpoint. Not part of `RunSpec`,
        // so it never reaches `input.json`; the runner hands it to the agent
        // as `HULAHOOP_MCP_TOKEN`.
        "mcp_token": mcp::run_token(engine, run.id).await?,
        // The `hulahoop` skill the runner hands Pi and Claude Code beside the
        // token. Like the token, it stays out of `input.json`.
        "tools_skill": TOOLS_SKILL,
    });
    // The task's pull request branch, so the runner can see whether GitHub's
    // copy of it holds commits on top of the head the turn starts from. Set
    // apart because the literal above is at `json!`'s recursion limit.
    envelope["pr_branch"] = json!(issue.pr_branch);
    if spec.started_by.is_some() {
        envelope["first_words"] = json!(true);
    }
    Ok((envelope, memory))
}
