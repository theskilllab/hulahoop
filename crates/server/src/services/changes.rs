//! Where a changed row belongs: which workspace, task and run. The change feed
//! is told a table and a rowid by SQLite's hooks and asks here for the rest.
//!
//! Two things set this service apart from the others:
//!
//! - It holds the pool, not the `Db`. The feed starts inside `Db::open`, before
//!   there is a `Db` to hold.
//! - It reads tables it does not know by name. The query for a table is built
//!   from that table's own columns, so a table a later migration adds is
//!   placed without anyone listing it here. Every name that goes into the
//!   query comes from the schema, never from a caller.
//!
//! When to look, what counts as a change and who hears of it is decided in
//! `changes.rs`.

use anyhow::Result;
use sqlx::sqlite::SqliteRow;
use sqlx::{AssertSqlSafe, Row, SqlitePool};
use uuid::Uuid;

/// Columns of `runs` a live run rewrites every few seconds. A change to these
/// alone is not something a screen shows, so it is not announced; otherwise a
/// running agent would reload every watcher on each heartbeat.
const RUN_BOOKKEEPING: &[&str] = &[
    "last_heartbeat_at",
    "pid",
    "pgid",
    "peak_memory_bytes",
    "cpu_cores",
    "disk_growth_bytes",
];

/// How to read one table's rows: the query that answers which workspace, task
/// and run a row belongs to.
pub struct Plan {
    sql: String,
    /// Whether the query also returns a fingerprint of the columns a screen
    /// shows, so a rewrite of bookkeeping columns can be told apart.
    fingerprinted: bool,
}

/// Where one row belongs, for as much as it says.
pub struct Located {
    pub workspace_id: Option<Uuid>,
    pub issue_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    /// The columns a screen shows, as one string, for a table whose rows are
    /// rewritten often by bookkeeping alone. `None` for every other table.
    pub fingerprint: Option<String>,
}

/// An id column, however the table stores it: most hold 16 bytes, a few text.
fn id(row: &SqliteRow, column: &str) -> Option<Uuid> {
    if let Ok(value) = row.try_get::<Option<Uuid>, _>(column) {
        return value;
    }
    row.try_get::<Option<String>, _>(column)
        .ok()
        .flatten()
        .and_then(|text| Uuid::parse_str(&text).ok())
}

/// Reads of where changed rows belong. It holds the pool.
pub struct ChangeService<'a> {
    pool: &'a SqlitePool,
}

impl<'a> ChangeService<'a> {
    pub fn new(pool: &'a SqlitePool) -> Self {
        Self { pool }
    }

    /// The query for one table, built from its columns. `None` for a table
    /// that does not exist.
    pub async fn plan(&self, table: &str) -> Result<Option<Plan>> {
        // sqlx: a pragma; the change feed reads a table's columns from the schema and holds only the pool.
        let columns: Vec<String> = sqlx::query_scalar("select name from pragma_table_info(?)")
            .bind(table)
            .fetch_all(self.pool)
            .await?;
        if columns.is_empty() {
            return Ok(None);
        }
        let has = |name: &str| columns.iter().any(|column| column == name);

        // The workspace, by the nearest thing the row points at.
        let mut workspace = Vec::new();
        if table == "workspaces" {
            workspace.push("t.id".to_string());
        }
        if has("workspace_id") {
            workspace.push("t.workspace_id".to_string());
        }
        if has("issue_id") {
            workspace.push("(select workspace_id from issues where id = t.issue_id)".to_string());
        }
        if has("run_id") {
            workspace.push(
                "(select i.workspace_id from runs r join issues i on i.id = r.issue_id where r.id = t.run_id)"
                    .to_string(),
            );
        }
        if has("artifact_id") {
            workspace
                .push("(select workspace_id from artifacts where id = t.artifact_id)".to_string());
        }
        if has("agent_id") {
            workspace.push("(select workspace_id from agents where id = t.agent_id)".to_string());
        }
        if has("project_id") {
            workspace
                .push("(select workspace_id from projects where id = t.project_id)".to_string());
        }
        if has("repo_id") {
            workspace.push(
                "(select p.workspace_id from repos r join projects p on p.id = r.project_id where r.id = t.repo_id)"
                    .to_string(),
            );
        }
        let workspace = match workspace.len() {
            0 => "null".to_string(),
            1 => workspace.remove(0),
            _ => format!("coalesce({})", workspace.join(", ")),
        };

        let issue = if table == "issues" {
            "t.id"
        } else if has("issue_id") {
            "t.issue_id"
        } else if has("run_id") {
            "(select issue_id from runs where id = t.run_id)"
        } else {
            "null"
        };
        let run = if table == "runs" {
            "t.id"
        } else if has("run_id") {
            "t.run_id"
        } else {
            "null"
        };

        let fingerprinted = table == "runs";
        let fingerprint = if fingerprinted {
            columns
                .iter()
                .filter(|column| !RUN_BOOKKEEPING.contains(&column.as_str()))
                .map(|column| format!("quote(t.\"{column}\")"))
                .collect::<Vec<_>>()
                .join(" || ',' || ")
        } else {
            "null".to_string()
        };

        Ok(Some(Plan {
            sql: format!(
                "select {workspace} as workspace, {issue} as issue, {run} as run, {fingerprint} as fingerprint \
                   from \"{table}\" t where t.rowid = ?"
            ),
            fingerprinted,
        }))
    }

    /// Where the row with this rowid belongs, or `None` when it is not there.
    pub async fn locate(&self, plan: &Plan, rowid: i64) -> Result<Option<Located>> {
        // sqlx: built from the schema for a table not known by name; the change feed holds only the pool.
        let Some(row) = sqlx::query(AssertSqlSafe(plan.sql.as_str()))
            .bind(rowid)
            .fetch_optional(self.pool)
            .await?
        else {
            return Ok(None);
        };
        let fingerprint = if plan.fingerprinted {
            Some(row.try_get("fingerprint")?)
        } else {
            None
        };
        Ok(Some(Located {
            workspace_id: id(&row, "workspace"),
            issue_id: id(&row, "issue"),
            run_id: id(&row, "run"),
            fingerprint,
        }))
    }
}

#[cfg(test)]
mod tests;
