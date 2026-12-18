//! Every report of the cost service gives what the SQL it used to run gives,
//! on the same rows. That SQL is kept here as text and run through sqlx, so
//! a sum, a grouping or an order that changes in the service shows up as a
//! difference here.

use crate::db::Db;
use crate::services::costs::{By, CostService, Scope};
use crate::services::testing::TestDb;
use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, Column, Row, TypeInfo, ValueRef};
use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;

const MODEL: &str = "coalesce(r.actual_model, (select named.actual_model from runs named
 where named.model = r.model and named.actual_model is not null
 group by named.actual_model order by count(*) desc, named.actual_model limit 1), r.model)";

const TOTALS: &str = "count(*) as runs,
 sum(case when r.status = 'succeeded' then 1 else 0 end) as succeeded,
 sum(case when r.status in ('failed', 'timed_out') then 1 else 0 end) as failed,
 sum(case when r.status = 'cancelled' then 1 else 0 end) as cancelled,
 coalesce(sum(r.tokens_in),0) as tokens_in, coalesce(sum(r.tokens_out),0) as tokens_out,
 coalesce(sum(r.cache_read_tokens),0) as cache_read,
 coalesce(sum(r.cache_write_tokens),0) as cache_write,
 count(r.api_equivalent_usd) as known_cost_runs,
 coalesce(sum(r.api_equivalent_usd),0.0) as equivalent_usd,
 count(r.actual_cost_usd) as known_cash_runs,
 coalesce(sum(r.actual_cost_usd),0.0) as cash_usd,
 count(case when r.started_at is not null and r.finished_at is not null then 1 end) as active_runs,
 coalesce(sum(case when r.started_at is not null and r.finished_at is not null
   then max(0.0,(julianday(r.finished_at)-julianday(r.started_at))*1440) end),0.0) as active_minutes,
 count(r.model_turns) as known_turn_runs, coalesce(sum(r.model_turns),0) as turns,
 count(r.tool_calls) as known_tool_runs, coalesce(sum(r.tool_calls),0) as tools";

const COHORT: &str = "count(distinct i.id) as tasks, count(r.id) as runs,
 coalesce(sum(case when r.status in ('failed', 'timed_out') then 1 else 0 end),0) as failed_runs,
 coalesce(sum(case when r.status = 'succeeded' then 1 else 0 end),0) as succeeded_runs,
 coalesce(sum(r.tokens_in),0) as tokens_in, coalesce(sum(r.tokens_out),0) as tokens_out,
 count(case when r.started_at is not null then 1 end) as active_runs,
 coalesce(sum(case when r.started_at is not null
   then max(0.0,(julianday(r.finished_at)-julianday(r.started_at))*1440) end),0.0) as active_minutes,
 count(r.api_equivalent_usd) as known_cost_runs,
 coalesce(sum(r.api_equivalent_usd),0.0) as equivalent_usd,
 count(r.model_turns) as known_turn_runs, coalesce(sum(r.model_turns),0) as turns,
 count(r.tool_calls) as known_tool_runs, coalesce(sum(r.tool_calls),0) as tools
 from issues i join runs r on r.issue_id = i.id
   and r.finished_at is not null and julianday(r.finished_at) <= julianday(i.merged_at)
 where i.workspace_id = ? and i.merged_at is not null
   and unixepoch(i.merged_at) >= ? and unixepoch(i.merged_at) < ?
   and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)";

const IN_SCOPE: &str =
    "i.workspace_id = ? and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
 and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)";

fn named(sql: &str) -> String {
    sql.replace("{MODEL}", MODEL)
        .replace("{TOTALS}", TOTALS)
        .replace("{COHORT}", COHORT)
}

fn breakdown_sql(by: By) -> String {
    let dimension = match by {
        By::Day => "date(r.finished_at)",
        By::Agent => "coalesce(a.name, 'unknown')",
        By::Model => MODEL,
        By::FailureReason => "coalesce(r.failure_category, 'uncategorized')",
        By::Connector => "coalesce(r.connector_id, 'unknown')",
    };
    let status = if by == By::FailureReason {
        "and r.status in ('failed', 'timed_out')"
    } else {
        ""
    };
    format!(
        "select {dimension} as label, {TOTALS} from runs r join issues i on i.id = r.issue_id left join agents a on a.id = r.agent_id
        where {IN_SCOPE} {status}
        group by {dimension} order by equivalent_usd desc, runs desc"
    )
}

const PROJECT_RUNS: &str =
    "from runs r join issues i on i.id = r.issue_id left join projects p on p.id = i.project_id
 where {IN_SCOPE}";

/// The SQL each report ran, with the result fields its order puts first.
fn reports() -> Vec<(String, String, Vec<&'static str>)> {
    let mut all = vec![
        (
            "totals".to_string(),
            "select {TOTALS} from runs r join issues i on i.id = r.issue_id where {IN_SCOPE}"
                .to_string(),
            vec![],
        ),
        (
            "daily_models".to_string(),
            "select date(r.finished_at) as day, {MODEL} as model, {TOTALS}
             from runs r join issues i on i.id = r.issue_id where {IN_SCOPE}
             group by day, model order by day, model"
                .to_string(),
            vec!["day", "model"],
        ),
        ("cohort".to_string(), "select {COHORT}".to_string(), vec![]),
        (
            "model_cohorts".to_string(),
            "select {MODEL} as label, {COHORT} group by label order by label".to_string(),
            vec!["label"],
        ),
        (
            "failures".to_string(),
            "select r.id, i.id as issue_id, i.issue_key, i.title as issue_title,
             coalesce(a.name,'unknown') as agent, {MODEL} as model,
             coalesce(r.failure_category,'uncategorized') as reason,
             r.finished_at, r.api_equivalent_usd
             from runs r join issues i on i.id = r.issue_id left join agents a on a.id = r.agent_id
             where i.workspace_id = ? and r.status in ('failed', 'timed_out')
             and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
             and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)
             order by r.finished_at desc limit 15"
                .to_string(),
            vec!["finishedAt"],
        ),
        (
            "projects".to_string(),
            "select i.project_id as project_id, coalesce(p.name, '') as project, {TOTALS}
             {PROJECT_RUNS} group by i.project_id order by project, project_id"
                .to_string(),
            vec!["project", "projectId"],
        ),
        (
            "daily_projects".to_string(),
            "select date(r.finished_at) as day, i.project_id as project_id,
             coalesce(p.name, '') as project, {TOTALS}
             {PROJECT_RUNS} group by day, i.project_id order by day, project, project_id"
                .to_string(),
            vec!["day", "project", "projectId"],
        ),
    ];
    for (name, by) in BYS {
        all.push((
            format!("breakdown by {name}"),
            breakdown_sql(by),
            vec!["equivalentUsd", "runs"],
        ));
    }
    all.into_iter()
        .map(|(name, sql, order)| {
            let sql = sql.replace("{PROJECT_RUNS}", PROJECT_RUNS);
            (
                name,
                named(&named(&sql).replace("{IN_SCOPE}", IN_SCOPE)),
                order,
            )
        })
        .collect()
}

const BYS: [(&str, By); 5] = [
    ("day", By::Day),
    ("agent", By::Agent),
    ("model", By::Model),
    ("failure reason", By::FailureReason),
    ("connector", By::Connector),
];

/// What the service answers for the report named as in `reports`.
async fn service(costs: &CostService<'_>, report: &str, scope: Scope<'_>) -> Vec<Value> {
    fn rows<T: Serialize>(answer: Vec<T>) -> Vec<Value> {
        answer
            .iter()
            .map(|row| serde_json::to_value(row).unwrap())
            .collect()
    }
    match report {
        "totals" => rows(vec![costs.totals(scope).await.unwrap()]),
        "daily_models" => rows(costs.daily_models(scope).await.unwrap()),
        "cohort" => rows(vec![costs.cohort(scope).await.unwrap()]),
        "model_cohorts" => rows(costs.model_cohorts(scope).await.unwrap()),
        "failures" => rows(costs.failures(scope, 15).await.unwrap()),
        "projects" => rows(costs.projects(scope).await.unwrap()),
        "daily_projects" => rows(costs.daily_projects(scope).await.unwrap()),
        other => {
            let by = BYS
                .iter()
                .find(|(name, _)| other == format!("breakdown by {name}"))
                .unwrap_or_else(|| panic!("no report {other}"))
                .1;
            rows(costs.breakdown(scope, by).await.unwrap())
        }
    }
}

/// What the SQL answered, read as the service's types read it: each column
/// under its camelCase field name.
async fn old(db: &Db, sql: &str, scope: Scope<'_>) -> Vec<Value> {
    let found = sqlx::query(AssertSqlSafe(sql.to_string()))
        .bind(scope.workspace_id)
        .bind(scope.start)
        .bind(scope.end)
        .bind(scope.agent_id)
        .bind(scope.agent_id)
        .bind(scope.model)
        .bind(scope.model)
        .fetch_all(&db.pool)
        .await
        .unwrap();
    found.iter().map(to_json).collect()
}

fn to_json(row: &SqliteRow) -> Value {
    let mut object = Map::new();
    for column in row.columns() {
        let at = column.ordinal();
        let raw = row.try_get_raw(at).unwrap();
        let null = raw.is_null();
        let kind = raw.type_info().name().to_string();
        let value = match kind.as_str() {
            _ if null => Value::Null,
            "INTEGER" => Value::from(row.get::<i64, _>(at)),
            "REAL" => Value::from(row.get::<f64, _>(at)),
            "TEXT" => Value::from(row.get::<String, _>(at)),
            "BLOB" => Value::from(row.get::<Uuid, _>(at).to_string()),
            other => panic!("column {} is {other}", column.name()),
        };
        object.insert(camel(column.name()), value);
    }
    Value::Object(object)
}

fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Every number as a float, so `1` and `1.0` compare equal whichever side
/// wrote which. An ungrouped sum over no run is NULL in SQL and was read as 0
/// into the service's `i64` fields.
fn normal(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| {
                    let zeroed = ["succeeded", "failed", "cancelled"].contains(&key.as_str());
                    let value = if zeroed && value.is_null() {
                        Value::from(0.0)
                    } else {
                        normal(value)
                    };
                    (key, value)
                })
                .collect(),
        ),
        Value::Number(n) => Value::from(n.as_f64().unwrap()),
        other => other,
    }
}

/// The rows are the same, and in the same order up to rows the SQL's order
/// leaves tied.
fn assert_same(what: &str, service: Vec<Value>, old: Vec<Value>, order: &[&str]) {
    let (service, old): (Vec<Value>, Vec<Value>) = (
        service.into_iter().map(normal).collect(),
        old.into_iter().map(normal).collect(),
    );
    let keys = |rows: &[Value]| -> Vec<Vec<Value>> {
        rows.iter()
            .map(|row| order.iter().map(|key| row[*key].clone()).collect())
            .collect()
    };
    assert_eq!(keys(&service), keys(&old), "{what}: the order differs");
    let set = |rows: &[Value]| -> Vec<String> {
        let mut all: Vec<String> = rows.iter().map(Value::to_string).collect();
        all.sort();
        all
    };
    assert_eq!(set(&service), set(&old), "{what}: the rows differ");
}

/// Every report, and the pairs and the count of unsuccessful tasks, for one
/// scope. Returns how many rows the reports had, so a test can tell it
/// compared something.
async fn compare(db: &Db, scope: Scope<'_>, what: &str) -> usize {
    let costs = CostService::new(db);
    let mut seen = 0;
    for (report, sql, order) in reports() {
        let theirs = old(db, &sql, scope).await;
        let ours = service(&costs, &report, scope).await;
        seen += theirs.len();
        assert_same(&format!("{what}, {report}"), ours, theirs, &order);
    }
    let unsuccessful: i64 = sqlx::query_scalar(AssertSqlSafe(named(
        "select count(distinct i.id) from issues i join runs r on r.issue_id = i.id
         where i.workspace_id = ? and i.merged_at is null and i.abandon_reason is null and r.status in ('failed', 'timed_out')
         and unixepoch(r.finished_at) >= ? and unixepoch(r.finished_at) < ?
         and (? is null or r.agent_id = ?) and (? is null or {MODEL} = ?)",
    )))
    .bind(scope.workspace_id)
    .bind(scope.start)
    .bind(scope.end)
    .bind(scope.agent_id)
    .bind(scope.agent_id)
    .bind(scope.model)
    .bind(scope.model)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        costs.unsuccessful_tasks(scope).await.unwrap(),
        unsuccessful,
        "{what}, unsuccessful_tasks"
    );
    seen
}

async fn compare_pairs(db: &Db, workspace: Uuid) -> Vec<Value> {
    let found = sqlx::query(AssertSqlSafe(named(
        "select distinct r.agent_id, {MODEL} as model
         from runs r join issues i on i.id = r.issue_id
         where i.workspace_id = ? and r.agent_id is not null and r.finished_at is not null
         order by model",
    )))
    .bind(workspace)
    .fetch_all(&db.pool)
    .await
    .unwrap();
    let theirs: Vec<Value> = found.iter().map(to_json).collect();
    let ours: Vec<Value> = CostService::new(db)
        .pairs(workspace)
        .await
        .unwrap()
        .iter()
        .map(|pair| serde_json::to_value(pair).unwrap())
        .collect();
    assert_same("pairs", ours, theirs.clone(), &["model"]);
    theirs
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

/// The runs seeded, one per line: task number, agent (`b`uilder or
/// `r`eviewer), status, model, the model it reported, connector, failure
/// category, tokens in and out, cache read and write, API-equivalent and
/// cash dollars, turns, tool calls, started and finished. `-` is empty. Task
/// 6 merged before the window; the run on task 1 on day 3 finished after its
/// merge; the run on task 4 says it finished before it started.
const RUNS: &str = "
1 b failed    sonnet       claude-sonnet-x claude-sub rate_limit 100 10 5  1 0.5  -    3 7  2026-03-01T09:00:00+00:00 2026-03-01T09:30:00+00:00
1 b succeeded sonnet       claude-sonnet-x claude-sub -          200 20 50 2 1.0  0.25 5 11 2026-03-02T10:00:00+00:00 2026-03-02T10:45:00+00:00
1 r succeeded opus         -               api        -          300 30 -  - 2.0  2.0  - -  2026-03-02T11:00:00+00:00 2026-03-02T11:10:00+00:00
1 b succeeded sonnet       claude-sonnet-x -          -          400 40 -  - 4.0  -    - -  2026-03-03T08:00:00+00:00 2026-03-03T08:20:00+00:00
2 b timed_out sonnet       -               claude-sub timeout    16  1  -  - -    -    - -  2026-03-02T08:00:00+00:00 2026-03-02T09:00:00+00:00
2 r succeeded claude-haiku claude-haiku    -          -          32  3  -  - 8.0  -    2 -  2026-03-03T07:00:00+00:00 2026-03-03T07:05:00+00:00
3 b failed    sonnet       -               -          auth       64  6  -  - 16.0 -    - -  2026-03-01T12:00:00+00:00 2026-03-01T12:30:00+00:00
3 r cancelled opus         -               -          -          128 12 -  - -    -    - -  -                         2026-03-02T13:00:00+00:00
4 r failed    opus         -               api        -          256 25 -  - 32.0 -    - 1  2026-03-03T14:00:00+00:00 2026-03-03T13:00:00+00:00
5 b failed    sonnet       claude-sonnet-x -          rate_limit 512 50 -  - 64.0 -    - -  2026-03-01T15:00:00+00:00 2026-03-01T15:40:00+00:00
6 b succeeded sonnet       claude-sonnet-x -          -          1024 100 - - 128.0 -   - -  2026-02-19T10:00:00+00:00 2026-02-19T11:00:00+00:00
";

/// A field of `RUNS`, `None` when it is `-`.
fn field<'a>(fields: &[&'a str], at: usize) -> Option<&'a str> {
    Some(fields[at]).filter(|value| *value != "-")
}

fn number<T: FromStr>(fields: &[&str], at: usize) -> Option<T> {
    field(fields, at).map(|value| value.parse().ok().expect("a number"))
}

/// One line of `RUNS`, on the task and agent it names.
async fn seed_run(db: &Db, task: Uuid, agent: Uuid, fields: &[&str]) {
    sqlx::query("insert into runs (id, issue_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir,
        status, model, actual_model, connector_id, failure_category, tokens_in, tokens_out,
        cache_read_tokens, cache_write_tokens, api_equivalent_usd, actual_cost_usd, model_turns, tool_calls,
        started_at, finished_at, created_at)
        values (?,?,?,1,'main','prompt','/tmp',?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
        .bind(Uuid::now_v7()).bind(task).bind(agent)
        .bind(fields[2]).bind(fields[3]).bind(field(fields, 4)).bind(field(fields, 5)).bind(field(fields, 6))
        .bind(number::<i64>(fields, 7)).bind(number::<i64>(fields, 8))
        .bind(number::<i64>(fields, 9)).bind(number::<i64>(fields, 10))
        .bind(number::<f64>(fields, 11)).bind(number::<f64>(fields, 12))
        .bind(number::<i64>(fields, 13)).bind(number::<i64>(fields, 14))
        .bind(field(fields, 15)).bind(fields[16]).bind(fields[16])
        .execute(&db.pool).await.unwrap();
}

/// A task; `merged` and `abandoned` set those columns.
async fn seed_task(
    db: &Db,
    workspace: Uuid,
    project: Option<Uuid>,
    number: i64,
    merged: Option<&str>,
    abandoned: bool,
) -> Uuid {
    let id = Uuid::now_v7();
    let status = if merged.is_some() {
        "done"
    } else {
        "in_progress"
    };
    sqlx::query("insert into issues (id, workspace_id, project_id, issue_key, number, title, status, merged_at, abandon_reason, created_at, updated_at) values (?,?,?,?,?,?,?,?,?,?,?)")
        .bind(id).bind(workspace).bind(project).bind(format!("TSK-{number}")).bind(number)
        .bind(format!("Task {number}")).bind(status).bind(merged)
        .bind(abandoned.then_some("not needed"))
        .bind("2026-02-01T00:00:00+00:00").bind("2026-02-01T00:00:00+00:00")
        .execute(&db.pool).await.unwrap();
    id
}

async fn seed_project(db: &Db, workspace: Uuid, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into projects (id, workspace_id, name, created_at) values (?,?,?,?)")
        .bind(id)
        .bind(workspace)
        .bind(name)
        .bind(Utc::now())
        .execute(&db.pool)
        .await
        .unwrap();
    id
}

async fn seed_agent(db: &Db, workspace: Uuid, name: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','sonnet',?,?)")
        .bind(id).bind(workspace).bind(name).bind(Utc::now()).bind(Utc::now())
        .execute(&db.pool).await.unwrap();
    id
}

/// The agents seeded.
struct Seed {
    builder: Uuid,
    reviewer: Uuid,
}

/// Two projects and a task with none; merged, open and abandoned tasks; the
/// runs of `RUNS`. Another workspace has a run in the same window, on a
/// model alias it shares.
async fn seed(db: &Db, workspace: Uuid) -> Seed {
    let alpha = seed_project(db, workspace, "Alpha").await;
    let beta = seed_project(db, workspace, "Beta").await;
    let builder = seed_agent(db, workspace, "Builder").await;
    let reviewer = seed_agent(db, workspace, "Reviewer").await;
    let tasks = [
        (Some(alpha), Some("2026-03-02T12:00:00+00:00"), false),
        (Some(alpha), Some("2026-03-03T09:00:00+00:00"), false),
        (Some(beta), None, false),
        (None, None, false),
        (None, None, true),
        (Some(beta), Some("2026-02-20T09:00:00+00:00"), false),
    ];
    let mut ids = Vec::new();
    for (number, (project, merged, abandoned)) in (1..).zip(tasks) {
        ids.push(seed_task(db, workspace, project, number, merged, abandoned).await);
    }
    for line in RUNS.lines().filter(|line| !line.trim().is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let task = ids[fields[0].parse::<usize>().unwrap() - 1];
        let agent = if fields[1] == "b" { builder } else { reviewer };
        seed_run(db, task, agent, &fields).await;
    }

    let other = Uuid::now_v7();
    sqlx::query(
        "insert into workspaces (id, name, slug, created_at) values (?, 'Other', 'other', ?)",
    )
    .bind(other)
    .bind(Utc::now())
    .execute(&db.pool)
    .await
    .unwrap();
    let stranger = seed_agent(db, other, "Stranger").await;
    let elsewhere = seed_task(db, other, None, 7, Some("2026-03-02T00:00:00+00:00"), false).await;
    let line = "1 s succeeded sonnet - - - 2048 200 - - 256.0 - - - - 2026-03-01T20:00:00+00:00";
    let fields: Vec<&str> = line.split_whitespace().collect();
    seed_run(db, elsewhere, stranger, &fields).await;

    Seed { builder, reviewer }
}

#[tokio::test]
async fn every_cost_figure_is_what_the_sql_gave() {
    let (db, workspace) = TestDb::new("costs-same").await;
    let seeded = seed(&db, workspace).await;
    let window = Scope {
        workspace_id: workspace,
        start: at("2026-03-01T00:00:00+00:00").timestamp(),
        end: at("2026-03-04T00:00:00+00:00").timestamp(),
        agent_id: None,
        model: None,
    };
    let scopes = [
        ("no filter", window),
        (
            "the reviewer",
            Scope {
                agent_id: Some(seeded.reviewer),
                ..window
            },
        ),
        (
            "the builder on sonnet",
            Scope {
                agent_id: Some(seeded.builder),
                model: Some("claude-sonnet-x"),
                ..window
            },
        ),
        (
            "one model",
            Scope {
                model: Some("claude-sonnet-x"),
                ..window
            },
        ),
        (
            "an empty window",
            Scope {
                start: 0,
                end: 1,
                ..window
            },
        ),
    ];
    for (what, scope) in scopes {
        let seen = compare(&db, scope, what).await;
        if what != "an empty window" {
            assert!(seen > 0, "{what}: the reports had rows to compare");
        }
    }
    let pairs = compare_pairs(&db, workspace).await;
    assert!(pairs.len() >= 3, "pairs had rows to compare: {pairs:?}");
}

/// The five periods the cost screen offers, as `cost.rs` measures them now.
fn periods() -> Vec<(&'static str, DateTime<Utc>, DateTime<Utc>)> {
    let end = Utc::now();
    let midnight = Utc
        .with_ymd_and_hms(end.year(), end.month(), end.day(), 0, 0, 0)
        .unwrap();
    let month = Utc
        .with_ymd_and_hms(end.year(), end.month(), 1, 0, 0, 0)
        .unwrap();
    vec![
        ("today", midnight, end),
        ("3d", midnight - Duration::days(2), end),
        ("7d", midnight - Duration::days(6), end),
        ("30d", midnight - Duration::days(29), end),
        ("mtd", month, end),
    ]
}

/// For the person's check after the move: point `HULAHOOP_COST_COPY` at a
/// copy of a real data folder (it is migrated in place) and run this test
/// with `--run-ignored only`.
#[tokio::test]
#[ignore = "needs HULAHOOP_COST_COPY, a copy of a real data folder"]
async fn the_cost_report_is_the_same_on_a_copy_of_a_real_data_folder() {
    let folder =
        env::var("HULAHOOP_COST_COPY").expect("HULAHOOP_COST_COPY names a copy of a data folder");
    let db = Db::open(&PathBuf::from(folder)).await.unwrap();
    let workspaces: Vec<Uuid> = sqlx::query_scalar("select id from workspaces")
        .fetch_all(&db.pool)
        .await
        .unwrap();
    for workspace in workspaces {
        let pairs = compare_pairs(&db, workspace).await;
        let agents: BTreeSet<Uuid> = pairs
            .iter()
            .filter_map(|pair| pair["agentId"].as_str()?.parse().ok())
            .collect();
        let models: BTreeSet<String> = pairs
            .iter()
            .filter_map(|pair| Some(pair["model"].as_str()?.to_string()))
            .collect();
        for (period, start, end) in periods() {
            let window = Scope {
                workspace_id: workspace,
                start: start.timestamp(),
                end: end.timestamp(),
                agent_id: None,
                model: None,
            };
            compare(&db, window, &format!("{workspace} {period}")).await;
            for agent in &agents {
                let scope = Scope {
                    agent_id: Some(*agent),
                    ..window
                };
                compare(&db, scope, &format!("{workspace} {period} agent {agent}")).await;
            }
            for model in &models {
                let scope = Scope {
                    model: Some(model),
                    ..window
                };
                compare(&db, scope, &format!("{workspace} {period} model {model}")).await;
            }
        }
    }
}
