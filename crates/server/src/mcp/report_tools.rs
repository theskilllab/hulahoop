//! The person tools that read what work cost and how a run ended: Cost
//! control's report and one run's record.

use super::person_tools::{member, task, workspace};
use super::release_tools;
use super::tools::{required, Args, Kind, Tool, Type, When, TASK, WORKSPACE};
use super::Touched;
use crate::cost;
use crate::effort::Effort;
use crate::engine::Engine;
use crate::model::Run;
use crate::services::run_readings::RunReading;
use crate::services::{AgentService, IssueService, RunReadingService, RunService};
use crate::stuck;
use crate::tasks::IssueStats;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use uuid::Uuid;

/// The periods Cost control offers.
const PERIODS: [&str; 5] = ["today", "3d", "7d", "30d", "mtd"];

/// What Cost control's note says about every figure it shows.
const COST_NOTE: &str = "Every cost is an estimate: what the run would cost at API rates, \
whether or not a subscription paid for it. Runs without a price are left out of cost figures. \
Days are UTC, by when a run finished.";

/// The cost sources that are a bill, not a sum at list prices.
const NOT_ESTIMATED: [&str; 2] = ["reported", "never_started"];

/// The run states that carry a reason.
const ENDED_BADLY: [&str; 3] = ["failed", "timed_out", "cancelled"];

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "read_costs",
        kind: Kind::Person,
        when: When::Always,
        about: "What a workspace's runs used and cost over a period, as Cost control shows it, in total, per day, per project and per project and day. Every cost is an estimate at API rates.",
        params: &[
            required("period", Type::OneOf(&PERIODS), "today, 3d, 7d, 30d or mtd (the month so far)."),
            WORKSPACE,
        ],
    },
    Tool {
        name: "read_run",
        kind: Kind::Person,
        when: When::Always,
        about: "How one run ended: its outcome, why it failed or was stopped, its turns, tokens and cost.",
        params: &[required("run", Type::Text, "A run id, from list_runs or updates.")],
    },
    Tool {
        name: "read_effort",
        kind: Kind::Person,
        when: When::Always,
        about: "What a task and its sub-tasks took, as the task's Activity shows it: one row per task (the task itself first, then its sub-tasks in order) with runs, failed runs, turns, tool calls, tokens and cost, and their total. Costs are estimates at API rates.",
        params: &[TASK],
    },
];

/// Whether `tool` is one of this module's tools or a release tool.
pub(super) fn offers(tool: &str) -> bool {
    matches!(tool, "read_costs" | "read_run" | "read_effort") || release_tools::offers(tool)
}

/// Runs one of this module's tools.
pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "read_costs" => {
            read_costs(engine, workspace(engine, user, args, touched).await?, args).await
        }
        "read_run" => read_run(engine, user, args, touched).await,
        "read_effort" => {
            let issue = task(engine, user, args, touched).await?;
            Ok(effort_json(
                &issue.issue_key,
                &engine.effort_of(&issue).await?,
            ))
        }
        other if release_tools::offers(other) => {
            release_tools::person(engine, user, other, args, touched).await
        }
        other => bail!("no report tool {other}"),
    }
}

/// Cost control's own report for the period, under snake_case names.
async fn read_costs(engine: &Engine, workspace: Uuid, args: &Args) -> Result<Value> {
    let period = args.given("period");
    let report = cost::report(&engine.db, workspace, period, None, None)
        .await
        .map_err(|error| anyhow!(error.message))?
        .0;
    let rows = |key: &str| report[key].as_array().cloned().unwrap_or_default();
    let days: Vec<Value> = rows("daily")
        .iter()
        .map(|day| with(json!({ "day": day["label"] }), spend(day)))
        .collect();
    let projects: Vec<Value> = rows("projects")
        .iter()
        .map(|row| with(json!({ "project": project(row) }), spend(row)))
        .collect();
    let project_days: Vec<Value> = rows("dailyProjects")
        .iter()
        .map(|row| {
            with(
                json!({ "day": row["day"], "project": project(row) }),
                spend(row),
            )
        })
        .collect();
    Ok(json!({
        "period": period, "start": report["start"], "end": report["end"],
        "basis": "api_rates", "note": COST_NOTE,
        "total": spend(&report["current"]),
        "days": days, "projects": projects, "project_days": project_days,
    }))
}

/// A task's effort, every row and the total under the same names.
fn effort_json(key: &str, effort: &Effort) -> Value {
    let tasks: Vec<Value> = effort
        .tasks
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let head = json!({
                "key": row.issue.issue_key, "title": row.issue.title,
                "status": row.issue.status, "this_task": i == 0,
            });
            with(head, effort_figures(&row.stats))
        })
        .collect();
    json!({
        "key": key, "basis": "api_rates",
        "total": effort_figures(&effort.total), "tasks": tasks,
    })
}

/// The figures of one effort row.
fn effort_figures(stats: &IssueStats) -> Value {
    json!({
        "runs": stats.runs, "failed_runs": stats.failed_runs, "turns": stats.turns,
        "tool_calls": stats.tool_calls, "tokens": stats.tokens,
        "cost_usd": stats.api_equivalent_usd,
    })
}

/// One of the report's `Totals`, as a `spend` object.
fn spend(totals: &Value) -> Value {
    let count = |key: &str| totals[key].as_i64().unwrap_or_default();
    json!({
        "runs": totals["runs"], "succeeded": totals["succeeded"], "failed": totals["failed"],
        "cancelled": totals["cancelled"], "tokens_in": totals["tokensIn"],
        "tokens_out": totals["tokensOut"], "cache_read": totals["cacheRead"],
        "cache_write": totals["cacheWrite"], "cost_usd": totals["equivalentUsd"],
        "priced_runs": totals["knownCostRuns"],
        "unpriced_runs": count("runs") - count("knownCostRuns"),
    })
}

/// A report row's project, or null for tasks in none.
fn project(row: &Value) -> Value {
    match &row["projectId"] {
        Value::Null => Value::Null,
        id => json!({ "id": id, "name": row["project"] }),
    }
}

/// `head` with the fields of `spend` added.
fn with(mut head: Value, spend: Value) -> Value {
    if let (Some(head), Value::Object(fields)) = (head.as_object_mut(), spend) {
        head.extend(fields);
    }
    head
}

/// The run, when its task is in one of the caller's workspaces. Any other
/// run reads as unknown, so its existence is not given away.
async fn read_run(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let named = args.given("run").trim();
    let unknown = || anyhow!("no such run: {named}");
    let id = Uuid::try_parse(named).map_err(|_| unknown())?;
    let run = RunService::new(&engine.db)
        .find(id)
        .await?
        .ok_or_else(unknown)?;
    let issue = IssueService::new(&engine.db).get(run.issue_id).await?;
    member(engine, user, issue.workspace_id)
        .await
        .map_err(|_| unknown())?;
    touched.workspace = Some(issue.workspace_id);
    touched.issue = Some(issue.id);
    let agent = AgentService::new(&engine.db)
        .find(run.agent_id)
        .await?
        .map(|agent| agent.name);
    let reading = RunReadingService::new(&engine.db).of_run(run.id).await?;
    Ok(run_json(&run, &issue.issue_key, agent, reading.as_ref()))
}

/// The decision model's reading of why the run failed, worded as the app
/// shows it, so Lumi repeats it instead of reading the error again.
fn reading_json(reading: &RunReading) -> Value {
    json!({
        "cause": reading.cause,
        "text": stuck::cause_sentence(&reading.cause),
        "quote": reading.quote,
        "quote_from": reading.quote_from,
        "action": reading.action.as_deref().and_then(stuck::action_sentence),
        "model": reading.model,
        "probability": reading.probability,
    })
}

fn run_json(run: &Run, task: &str, agent: Option<String>, reading: Option<&RunReading>) -> Value {
    let reason = ENDED_BADLY.contains(&run.status.as_str()).then(|| {
        json!({
            "category": run.failure_category,
            "error": run.error,
            "reading": reading.map(reading_json),
        })
    });
    let estimated = run
        .cost_source
        .as_deref()
        .map(|source| !NOT_ESTIMATED.contains(&source));
    json!({
        "id": run.id, "task": task, "agent": agent, "status": run.status,
        "attempt": run.attempt, "started_at": run.started_at, "finished_at": run.finished_at,
        "summary": run.summary, "reason": reason,
        "turns": run.model_turns, "tool_calls": run.tool_calls,
        "tokens": { "in": run.tokens_in, "out": run.tokens_out,
                    "cache_read": run.cache_read_tokens, "cache_write": run.cache_write_tokens },
        "model": run.actual_model.as_deref().unwrap_or(&run.model),
        "cost": { "api_equivalent_usd": run.api_equivalent_usd, "actual_usd": run.actual_cost_usd,
                  "source": run.cost_source, "estimated": estimated },
    })
}
