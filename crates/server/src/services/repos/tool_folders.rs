//! Folders on the runner's machine a repository's runs may read: a run asks
//! for one, a person decides it, and only an approved one reaches a run.
//!
//! The server checks only a folder's form. Whether a folder may be read at
//! all (the home folder, Hulahoop's data, credentials) is the runner's call,
//! since only the runner knows its machine.

use super::rows::ToolFolderRow;
use super::RepoService;
use crate::db::now_rfc3339;
use anyhow::{anyhow, bail, Result};
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::environment;
use hulahoop_entity::prelude::RepoToolFolders;
use hulahoop_entity::repo_tool_folders::{ActiveModel, Column, Relation};
use hulahoop_entity::{agents, issues, runs, users};
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait, Select,
};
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

/// Every folder with the names of who asked for and decided it; callers add
/// filters and read it with `.into_model::<ToolFolderRow>()`.
fn joined() -> Select<RepoToolFolders> {
    RepoToolFolders::find()
        .column_as(agents::Column::Name, "asked_by")
        .column_as(issues::Column::IssueKey, "issue_key")
        .column_as(users::Column::Name, "decider")
        .join(JoinType::LeftJoin, Relation::Runs.def())
        .join(JoinType::LeftJoin, runs::Relation::Agents.def())
        .join(JoinType::LeftJoin, Relation::Issues.def())
        .join(JoinType::LeftJoin, Relation::Users.def())
}

/// Rows turned into folders, in the order they came.
fn folders(rows: Vec<ToolFolderRow>) -> Result<Vec<ToolFolder>> {
    rows.into_iter().map(ToolFolder::try_from).collect()
}

impl RepoService<'_> {
    /// Every folder a repository records, whatever its state, oldest first.
    pub async fn tool_folders(&self, repo_id: Uuid) -> Result<Vec<ToolFolder>> {
        folders(
            joined()
                .filter(Column::RepoId.eq(repo_id))
                .order_by_asc(Column::CreatedAt)
                .order_by_asc(Column::Id)
                .into_model::<ToolFolderRow>()
                .all(&self.db.orm)
                .await?,
        )
    }

    /// The folder with that id.
    pub async fn tool_folder(&self, id: Uuid) -> Result<ToolFolder> {
        let row = joined()
            .filter(Column::Id.eq(id))
            .into_model::<ToolFolderRow>()
            .one(&self.db.orm)
            .await?
            .ok_or_else(|| anyhow!("no tool folder with that id"))?;
        ToolFolder::try_from(row)
    }

    /// The folders run `run_id` asked for that nobody has decided yet.
    pub async fn pending_asked_by(&self, run_id: Uuid) -> Result<Vec<ToolFolder>> {
        folders(
            joined()
                .filter(Column::AskedByRun.eq(run_id))
                .filter(Column::State.eq("pending"))
                .order_by_asc(Column::CreatedAt)
                .order_by_asc(Column::Id)
                .into_model::<ToolFolderRow>()
                .all(&self.db.orm)
                .await?,
        )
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
        let row = ActiveModel {
            id: Set(id),
            repo_id: Set(repo_id),
            path: Set(asked.path.clone()),
            on_path: Set(asked.on_path.join("\n")),
            why: Set(why.to_owned()),
            state: Set("pending".to_owned()),
            asked_by_run: Set(Some(asked.run_id)),
            asked_in_issue: Set(Some(asked.issue_id)),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        RepoToolFolders::insert(row)
            .exec_without_returning(&self.db.orm)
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
            RepoToolFolders::update_many()
                .col_expr(Column::OnPath, Expr::val(on_path.join("\n")))
                .col_expr(Column::Why, Expr::val(why))
                .col_expr(Column::State, Expr::val("approved"))
                .col_expr(Column::DecidedBy, Expr::val(user_id))
                .col_expr(Column::DecidedAt, Expr::val(&now))
                .filter(Column::Id.eq(existing.id))
                .exec(&self.db.orm)
                .await?;
            return self.tool_folder(existing.id).await;
        }
        self.check_room(repo_id).await?;
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            repo_id: Set(repo_id),
            path: Set(path.to_owned()),
            on_path: Set(on_path.join("\n")),
            why: Set(why.to_owned()),
            state: Set("approved".to_owned()),
            decided_by: Set(Some(user_id)),
            created_at: Set(now.clone()),
            decided_at: Set(Some(now)),
            ..Default::default()
        };
        RepoToolFolders::insert(row)
            .exec_without_returning(&self.db.orm)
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
        let updated = RepoToolFolders::update_many()
            .col_expr(Column::State, Expr::val(state))
            .col_expr(Column::DecidedBy, Expr::val(user_id))
            .col_expr(Column::DecidedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        if updated.rows_affected == 0 {
            bail!("no tool folder with that id");
        }
        self.tool_folder(id).await
    }

    /// Forget a folder; no run reads it again.
    pub async fn remove_tool_folder(&self, id: Uuid) -> Result<()> {
        RepoToolFolders::delete_by_id(id).exec(&self.db.orm).await?;
        Ok(())
    }

    async fn folder_at(&self, repo_id: Uuid, path: &str) -> Result<Option<ToolFolder>> {
        let row = joined()
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Path.eq(path))
            .into_model::<ToolFolderRow>()
            .one(&self.db.orm)
            .await?;
        row.map(ToolFolder::try_from).transpose()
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
        let count: Option<i64> = RepoToolFolders::find()
            .select_only()
            .expr(Expr::col(Asterisk).count())
            .filter(Column::RepoId.eq(repo_id))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        if count.unwrap_or_default() >= FOLDER_LIMIT {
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
