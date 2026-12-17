//! Folders on the runner's machine a repository's runs may read: a run asks
//! for one, a person decides it, and only an approved one reaches a run.
//!
//! The server checks only a folder's form. Whether a folder may be read at
//! all (the home folder, Hulahoop's data, credentials) is the runner's call,
//! since only the runner knows its machine.

use super::RepoService;
use crate::db::now_rfc3339;
use anyhow::{anyhow, bail, Result};
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::environment;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// The longest folder path, in bytes.
const PATH_LIMIT: usize = 1024;
/// The most sub-folders of one folder on a run's PATH.
const ON_PATH_LIMIT: usize = 16;
/// The longest reason, in bytes.
const WHY_LIMIT: usize = 500;
/// The most folders one repository records.
const FOLDER_LIMIT: i64 = 32;

/// A folder a repository's runs may read once it is approved.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct ToolFolder {
    pub id: Uuid,
    #[graphql(skip)]
    pub repo_id: Uuid,
    /// The folder, absolute, on the runner's machine.
    pub path: String,
    /// Sub-folders of `path` that go on a run's PATH, in order; `.` is the
    /// folder itself.
    pub on_path: Vec<String>,
    /// Why the folder is needed, as whoever recorded it said.
    pub why: String,
    /// `pending`, `approved` or `refused`.
    pub state: String,
    /// The name of the agent whose run asked for it.
    pub asked_by: Option<String>,
    /// The key of the task that run worked on.
    pub issue_key: Option<String>,
    #[graphql(skip)]
    pub asked_by_run: Option<Uuid>,
    #[graphql(skip)]
    pub asked_in_issue: Option<Uuid>,
    #[graphql(skip)]
    pub decided_by: Option<Uuid>,
    /// The name of the person who decided it.
    #[graphql(name = "decidedBy")]
    pub decider: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

/// A folder as the database holds it, before `on_path` is split.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    repo_id: Uuid,
    path: String,
    on_path: String,
    why: String,
    state: String,
    asked_by: Option<String>,
    issue_key: Option<String>,
    asked_by_run: Option<Uuid>,
    asked_in_issue: Option<Uuid>,
    decided_by: Option<Uuid>,
    decider: Option<String>,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
}

impl From<Row> for ToolFolder {
    fn from(row: Row) -> Self {
        ToolFolder {
            id: row.id,
            repo_id: row.repo_id,
            path: row.path,
            on_path: row.on_path.lines().map(str::to_string).collect(),
            why: row.why,
            state: row.state,
            asked_by: row.asked_by,
            issue_key: row.issue_key,
            asked_by_run: row.asked_by_run,
            asked_in_issue: row.asked_in_issue,
            decided_by: row.decided_by,
            decider: row.decider,
            created_at: row.created_at,
            decided_at: row.decided_at,
        }
    }
}

/// What a run asks for.
#[derive(Debug, Clone)]
pub struct Asked {
    pub path: String,
    pub on_path: Vec<String>,
    pub why: String,
    pub run_id: Uuid,
    pub issue_id: Uuid,
}

/// Where a run's ask stands. Only `New` wrote anything.
// Returned once per ask and matched at once, so the size of `New` costs
// nothing worth a box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Asking {
    /// The folder is recorded as pending, for a person to decide.
    New(ToolFolder),
    /// The folder was asked for before and waits for a person.
    Waiting,
    /// A person approved the folder; the next run reads it.
    Approved,
    /// A person refused the folder.
    Refused,
}

const SELECT: &str = "select f.id, f.repo_id, f.path, f.on_path, f.why, f.state,
        a.name as asked_by, i.issue_key, f.asked_by_run, f.asked_in_issue,
        f.decided_by, u.name as decider, f.created_at, f.decided_at
    from repo_tool_folders f
    left join runs r on r.id = f.asked_by_run
    left join agents a on a.id = r.agent_id
    left join issues i on i.id = f.asked_in_issue
    left join users u on u.id = f.decided_by";

impl RepoService<'_> {
    /// Every folder a repository records, whatever its state, oldest first.
    pub async fn tool_folders(&self, repo_id: Uuid) -> Result<Vec<ToolFolder>> {
        let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "{SELECT} where f.repo_id = ? order by f.created_at, f.id"
        )))
        .bind(repo_id)
        .fetch_all(&self.db.pool)
        .await?;
        Ok(rows.into_iter().map(ToolFolder::from).collect())
    }

    /// The folder with that id.
    pub async fn tool_folder(&self, id: Uuid) -> Result<ToolFolder> {
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!("{SELECT} where f.id = ?")))
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("no tool folder with that id"))?;
        Ok(row.into())
    }

    /// The folders run `run_id` asked for that nobody has decided yet.
    pub async fn pending_asked_by(&self, run_id: Uuid) -> Result<Vec<ToolFolder>> {
        let rows = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "{SELECT} where f.asked_by_run = ? and f.state = 'pending'
             order by f.created_at, f.id"
        )))
        .bind(run_id)
        .fetch_all(&self.db.pool)
        .await?;
        Ok(rows.into_iter().map(ToolFolder::from).collect())
    }

    /// A run asks for a folder. A folder the repository already records is
    /// left as it is and its state is told; a new one is stored as pending.
    pub async fn ask_for_folder(&self, repo_id: Uuid, asked: Asked) -> Result<Asking> {
        self.check_records_tools(repo_id).await?;
        check_form(&asked.path, &asked.on_path)?;
        let why = asked.why.trim();
        if why.is_empty() {
            bail!("say why a run needs the folder");
        }
        check_why(why)?;
        if let Some(existing) = self.folder_at(repo_id, &asked.path).await? {
            return Ok(match existing.state.as_str() {
                "approved" => Asking::Approved,
                "refused" => Asking::Refused,
                _ => Asking::Waiting,
            });
        }
        self.check_room(repo_id).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into repo_tool_folders
               (id, repo_id, path, on_path, why, state, asked_by_run, asked_in_issue, created_at)
             values (?, ?, ?, ?, ?, 'pending', ?, ?, ?)",
        )
        .bind(id)
        .bind(repo_id)
        .bind(&asked.path)
        .bind(asked.on_path.join("\n"))
        .bind(why)
        .bind(asked.run_id)
        .bind(asked.issue_id)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(Asking::New(self.tool_folder(id).await?))
    }

    /// A person records a folder, which approves it. A folder already
    /// recorded at that path takes the new sub-folders and reason.
    pub async fn add_tool_folder(
        &self,
        repo_id: Uuid,
        user_id: Uuid,
        path: &str,
        on_path: &[String],
        why: &str,
    ) -> Result<ToolFolder> {
        self.check_records_tools(repo_id).await?;
        check_form(path, on_path)?;
        let why = why.trim();
        check_why(why)?;
        let now = now_rfc3339();
        if let Some(existing) = self.folder_at(repo_id, path).await? {
            sqlx::query(
                "update repo_tool_folders set on_path = ?, why = ?, state = 'approved',
                   decided_by = ?, decided_at = ? where id = ?",
            )
            .bind(on_path.join("\n"))
            .bind(why)
            .bind(user_id)
            .bind(&now)
            .bind(existing.id)
            .execute(&self.db.pool)
            .await?;
            return self.tool_folder(existing.id).await;
        }
        self.check_room(repo_id).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into repo_tool_folders
               (id, repo_id, path, on_path, why, state, decided_by, created_at, decided_at)
             values (?, ?, ?, ?, ?, 'approved', ?, ?, ?)",
        )
        .bind(id)
        .bind(repo_id)
        .bind(path)
        .bind(on_path.join("\n"))
        .bind(why)
        .bind(user_id)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        self.tool_folder(id).await
    }

    /// A person approves or refuses a folder, whatever its state was.
    pub async fn decide_tool_folder(
        &self,
        id: Uuid,
        user_id: Uuid,
        approve: bool,
    ) -> Result<ToolFolder> {
        let state = if approve { "approved" } else { "refused" };
        let updated = sqlx::query(
            "update repo_tool_folders set state = ?, decided_by = ?, decided_at = ? where id = ?",
        )
        .bind(state)
        .bind(user_id)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        if updated.rows_affected() == 0 {
            bail!("no tool folder with that id");
        }
        self.tool_folder(id).await
    }

    /// Forget a folder; no run reads it again.
    pub async fn remove_tool_folder(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from repo_tool_folders where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    async fn folder_at(&self, repo_id: Uuid, path: &str) -> Result<Option<ToolFolder>> {
        let row = sqlx::query_as::<_, Row>(AssertSqlSafe(format!(
            "{SELECT} where f.repo_id = ? and f.path = ?"
        )))
        .bind(repo_id)
        .bind(path)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(ToolFolder::from))
    }

    /// Refuse unless the repository's recorded environment takes tool folders.
    async fn check_records_tools(&self, repo_id: Uuid) -> Result<()> {
        let recorded = self.get(repo_id).await?.environment;
        let Some(name) = recorded else {
            bail!("this repository's environment is not recorded yet");
        };
        if !environment::kind(&name).is_some_and(|kind| kind.records_tools) {
            bail!("a repository in the `{name}` environment records no tool folders");
        }
        Ok(())
    }

    async fn check_room(&self, repo_id: Uuid) -> Result<()> {
        let count: i64 =
            sqlx::query_scalar("select count(*) from repo_tool_folders where repo_id = ?")
                .bind(repo_id)
                .fetch_one(&self.db.pool)
                .await?;
        if count >= FOLDER_LIMIT {
            bail!("a repository records at most {FOLDER_LIMIT} tool folders");
        }
        Ok(())
    }
}

/// Refuse a folder path or a sub-folder of the wrong form.
fn check_form(path: &str, on_path: &[String]) -> Result<()> {
    let well_formed = path.strip_prefix('/').is_some_and(is_names);
    if path.len() > PATH_LIMIT || !well_formed {
        bail!("`{path}` is not an absolute folder path in normal form");
    }
    if on_path.len() > ON_PATH_LIMIT {
        bail!("at most {ON_PATH_LIMIT} sub-folders of one folder go on the PATH");
    }
    for entry in on_path {
        if !is_sub_folder(entry) {
            bail!("`{entry}` is not `.` or a sub-folder of the folder");
        }
    }
    Ok(())
}

/// `.`, or a relative path of plain names.
fn is_sub_folder(entry: &str) -> bool {
    entry == "." || is_names(entry)
}

/// A relative path of one or more plain names: no empty part, no `.` or `..`.
fn is_names(relative: &str) -> bool {
    relative
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn check_why(why: &str) -> Result<()> {
    if why.len() > WHY_LIMIT {
        bail!("say why in at most {WHY_LIMIT} bytes");
    }
    Ok(())
}
