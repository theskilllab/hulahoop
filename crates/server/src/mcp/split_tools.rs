//! The tools for a split into sub-tasks. The planning turn proposes one; a
//! person reads it, accepts or rejects it, or sends a parent back to
//! planning. The rules and refusals are the engine's (`split_proposals.rs`).

use super::person_tools::task;
use super::tools::{optional, required, Args, Kind, Param, Tool, Type, When, OWN_TASK, TASK};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Issue, Run};
use crate::services::split_proposals::SplitProposal;
use crate::services::{
    AgentService, IssueLinkService, IssueService, RepoService, SplitProposalService,
};
use crate::split_proposals::{After, Entry, ProposedEntry};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// One `propose_split` entry.
const SUB_TASK: &[Param] = &[
    required("title", Type::Text, "The sub-task's title, at most 200 characters."),
    required("plan", Type::Text, "Its part of the plan; it becomes the sub-task's description. At most 65536 bytes."),
    optional("repository", Type::Text, "The repository it works in, by name. Required when the project has several."),
    optional("after", Type::Text, "Sub-tasks it must start after, beyond the order: positions in this list (from 1) or keys of this task's sub-tasks, separated by commas. Use it whenever two sub-tasks in different repositories touch the same thing; inside one repository the order already keeps them apart."),
];

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "propose_split",
        kind: Kind::Run,
        when: When::Always,
        about: "Propose splitting this task into sub-tasks, for work that is better done as several tasks. Only the turn that writes the task's plan may: leave `plan.md` and change no files. Nothing is created: when the turn ends with a verdict a person accepts or rejects the split. A later call replaces an earlier one. At most 8 sub-tasks per task.",
        params: &[
            required("sub_tasks", Type::Objects(SUB_TASK), "The sub-tasks in the order they should start."),
            required("reason", Type::Text, "One line: why this is better as several tasks."),
            OWN_TASK,
        ],
    },
    Tool {
        name: "read_split",
        kind: Kind::Person,
        when: When::Always,
        about: "Read the newest split into sub-tasks proposed for a task: its state, why, and each sub-task in order with its part of the plan.",
        params: &[TASK],
    },
    Tool {
        name: "accept_split",
        kind: Kind::Person,
        when: When::Always,
        about: "Accept the split into sub-tasks proposed for a task. The sub-tasks are created under it in order and start by their rules; sub-tasks that had not started are replaced. The task gets no run and finishes when its last sub-task merges. `reject_split` rejects it.",
        params: &[TASK],
    },
    Tool {
        name: "reject_split",
        kind: Kind::Person,
        when: When::Always,
        about: "Reject the split into sub-tasks proposed for a task. The task resumes and its next planning turn reads the reason; with none it reads that no reason was given.",
        params: &[TASK, optional("reason", Type::Text, "Why, or what should be different.")],
    },
    Tool {
        name: "plan_again",
        kind: Kind::Person,
        when: When::Always,
        about: "Send a task with sub-tasks back to planning: its planner runs again and is given the sub-tasks and whether each has started. A split it proposes replaces only the sub-tasks that have not started.",
        params: &[TASK],
    },
];

/// Whether `tool` is one of the person tools here.
pub(super) fn offers(tool: &str) -> bool {
    TOOLS
        .iter()
        .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

/// `propose_split`.
pub(super) async fn propose(
    engine: &Engine,
    run: &Run,
    issue: &Issue,
    args: &Args,
) -> Result<Value> {
    let issue = IssueService::new(&engine.db).get(issue.id).await?;
    let entries: Vec<ProposedEntry> = args
        .items("sub_tasks")
        .iter()
        .map(|item| ProposedEntry {
            title: item.given("title").to_string(),
            plan: item.given("plan").to_string(),
            repository: item.text("repository").map(str::to_string),
            after: item.text("after").map(str::to_string),
        })
        .collect();
    let recorded = engine
        .record_split(run, &issue, args.given("reason"), &entries)
        .await?;
    let mut result = json!({
        "recorded": "split",
        "sub_tasks": recorded.sub_tasks,
        "takes_effect": "when the turn ends with a verdict and a plan.md; a person then accepts or rejects it",
    });
    if let Some(warning) = recorded.warning {
        result["warning"] = json!(warning);
    }
    Ok(result)
}

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let issue = task(engine, user, args, touched).await?;
    match tool {
        "read_split" => read(engine, &issue).await,
        "accept_split" => accept(engine, user, &issue).await,
        "reject_split" => {
            let resumed = engine
                .reject_split(issue.id, args.text("reason"), user)
                .await?;
            Ok(json!({ "key": resumed.issue_key, "status": resumed.status }))
        }
        "plan_again" => plan_again(engine, user, &issue).await,
        other => bail!("no split tool {other}"),
    }
}

async fn read(engine: &Engine, issue: &Issue) -> Result<Value> {
    let Some(split) = SplitProposalService::new(&engine.db)
        .newest_of(issue.id)
        .await?
    else {
        bail!("no split was proposed for {}", issue.issue_key);
    };
    let proposed_by = match split.agent_id {
        Some(agent) => AgentService::new(&engine.db)
            .find(agent)
            .await?
            .map(|agent| agent.name),
        None => None,
    };
    Ok(json!({
        "key": issue.issue_key,
        "state": split.state,
        "reason": split.reason,
        "proposed_by": proposed_by,
        "dismiss_reason": split.dismiss_reason,
        "sub_tasks": entries_json(engine, &split).await?,
    }))
}

async fn entries_json(engine: &Engine, split: &SplitProposal) -> Result<Vec<Value>> {
    let entries: Vec<Entry> = serde_json::from_str(&split.entries)?;
    let mut listed = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let repository = match entry.repo_id {
            Some(id) => RepoService::new(&engine.db)
                .find(id)
                .await?
                .map(|repo| repo.name),
            None => None,
        };
        let mut after = Vec::with_capacity(entry.after.len());
        for link in &entry.after {
            after.push(match link {
                After::Position { position } => json!(position),
                After::Task { task } => json!(key_of(engine, *task).await?),
            });
        }
        let task = match entry.task_id {
            Some(id) => key_of(engine, id).await?,
            None => None,
        };
        listed.push(json!({
            "position": index + 1,
            "title": entry.title,
            "plan": entry.plan,
            "repository": repository,
            "after": after,
            "task": task,
        }));
    }
    Ok(listed)
}

async fn key_of(engine: &Engine, id: Uuid) -> Result<Option<String>> {
    Ok(IssueService::new(&engine.db)
        .find(id)
        .await?
        .map(|issue| issue.issue_key))
}

async fn accept(engine: &Engine, user: Uuid, issue: &Issue) -> Result<Value> {
    let accepted = engine.accept_split(issue.id, user).await?;
    let sub_tasks: Vec<Value> = accepted
        .sub_tasks
        .iter()
        .map(|sub| json!({ "key": sub.issue_key, "title": sub.title, "status": sub.status }))
        .collect();
    let mut result = json!({
        "key": accepted.task.issue_key,
        "status": accepted.task.status,
        "sub_tasks": sub_tasks,
        "cancelled": accepted.cancelled,
    });
    if let Some(parent) = IssueLinkService::new(&engine.db)
        .parent_of(accepted.task.id)
        .await?
    {
        result["part_of"] = json!(key_of(engine, parent).await?);
    }
    Ok(result)
}

async fn plan_again(engine: &Engine, user: Uuid, issue: &Issue) -> Result<Value> {
    let run = engine.plan_again(issue.id, user).await?;
    let agent = AgentService::new(&engine.db)
        .find(run.agent_id)
        .await?
        .map(|agent| agent.name);
    Ok(json!({ "key": issue.issue_key, "run": run.id, "agent": agent, "status": run.status }))
}
