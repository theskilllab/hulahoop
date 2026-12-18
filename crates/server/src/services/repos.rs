//! Repositories: what a project's tasks work in, cloned from a url into a
//! mirror Hulahoop owns.

use crate::db::{now_rfc3339, Db};
use crate::model::Repo;
use anyhow::{anyhow, Context, Result};
use hulahoop_core::contract::one_line;
use hulahoop_core::CONTRACT_VERSION;
use hulahoop_entity::prelude::{RepoLocks, Repos};
use hulahoop_entity::repos::{ActiveModel, Column, Relation};
use hulahoop_entity::{projects, repo_locks};
use sea_orm::sea_query::{Expr, ExprTrait, Func, OnConflict, SimpleExpr};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QueryResult, QuerySelect, RelationTrait, Statement,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

mod cache_variables;
pub mod onboarding;
mod rows;
pub mod settings;
pub mod tool_folders;

/// A repository to attach to a project.
pub struct NewRepo<'a> {
    pub project_id: Uuid,
    pub name: &'a str,
    pub remote_url: &'a str,
    /// A mirror is always cloned with jj, so this is `jj` unless a caller
    /// says otherwise.
    pub vcs: &'a str,
    pub base_bookmark: &'a str,
}

/// Every read and write of a repository. It holds the database; what it
/// returns is plain data.
pub struct RepoService<'a> {
    db: &'a Db,
}

impl<'a> RepoService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One repository by id, or `None` when it has been unlinked.
    pub async fn find(&self, id: Uuid) -> Result<Option<Repo>> {
        // Boxed: SeaORM's future is large, and the many callers that hold it
        // inline outgrew a 2 MiB thread stack on macOS.
        let row = Box::pin(Repos::find_by_id(id).one(&self.db.orm)).await?;
        row.map(Repo::try_from).transpose()
    }

    /// One repository by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Repo> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("repository {id} not found"))
    }

    /// A project's repositories, oldest first. The oldest is the one the
    /// project started with.
    pub async fn of_project(&self, project_id: Uuid) -> Result<Vec<Repo>> {
        let rows = Repos::find()
            .filter(Column::ProjectId.eq(project_id))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Repo::try_from).collect()
    }

    /// The project's repository when it has exactly one; a task filed there
    /// takes it at once. With none or several the task starts without one.
    pub async fn sole_of(&self, project_id: Uuid) -> Result<Option<Uuid>> {
        let repos: Vec<Uuid> = Repos::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::ProjectId.eq(project_id))
            .limit(2)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(match repos.as_slice() {
            [only] => Some(*only),
            _ => None,
        })
    }

    /// Every repository that has a remote url, oldest first: the ones a pull
    /// request could exist for.
    pub async fn with_remote(&self) -> Result<Vec<Repo>> {
        let rows = Repos::find()
            .filter(Column::RemoteUrl.is_not_null())
            .order_by_asc(Column::CreatedAt)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Repo::try_from).collect()
    }

    /// Attach a repository and return its id.
    pub async fn create(&self, new: NewRepo<'_>) -> Result<Uuid> {
        Self::create_in(&self.db.orm, new).await
    }

    /// [`Self::create`] inside a transaction the caller holds, so a project
    /// and its repositories are saved together or not at all.
    pub async fn create_in<C: ConnectionTrait>(connection: &C, new: NewRepo<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            project_id: Set(new.project_id),
            name: Set(new.name.to_owned()),
            remote_url: Set(Some(new.remote_url.to_owned())),
            vcs: Set(new.vcs.to_owned()),
            base_bookmark: Set(new.base_bookmark.to_owned()),
            contract: Set("nix+just".to_owned()),
            contract_version: Set(CONTRACT_VERSION.to_owned()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        Repos::insert(row)
            .exec_without_returning(connection)
            .await?;
        Ok(id)
    }

    pub async fn rename(&self, id: Uuid, name: &str) -> Result<()> {
        self.set(id, Column::Name, Expr::val(name)).await
    }

    pub async fn set_base_bookmark(&self, id: Uuid, bookmark: &str) -> Result<()> {
        self.set(id, Column::BaseBookmark, Expr::val(bookmark))
            .await
    }

    /// Point a repository at another url. What was learned from the old one,
    /// its base revision, whether it was empty and when it was fetched, is
    /// forgotten with it.
    pub async fn set_remote(&self, id: Uuid, remote_url: &str) -> Result<()> {
        Repos::update_many()
            .col_expr(Column::RemoteUrl, Expr::val(remote_url))
            .col_expr(Column::BaseRevision, Expr::val(Option::<String>::None))
            .col_expr(Column::FetchedAt, Expr::val(Option::<String>::None))
            .col_expr(Column::BaseEmpty, Expr::val(0))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// A person writes the description. It is kept to one line, because it is
    /// shown as one line to the agents that choose a repository.
    pub async fn set_description(&self, id: Uuid, description: &str) -> Result<()> {
        self.set(id, Column::Description, Expr::val(one_line(description)))
            .await
    }

    /// Give a repository its first description. One a person already chose,
    /// even an empty one, is kept.
    pub async fn seed_description(&self, id: Uuid, description: &str) -> Result<()> {
        Repos::update_many()
            .col_expr(Column::Description, Expr::val(description))
            .filter(Column::Id.eq(id))
            .filter(Column::Description.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The revision the repository's base bookmark is at, after a merge or a
    /// landing moved it.
    pub async fn set_base_revision(&self, id: Uuid, revision: &str) -> Result<()> {
        self.set(id, Column::BaseRevision, Expr::val(revision))
            .await
    }

    /// Whether the fetched base revision has no files.
    pub async fn set_base_empty(&self, id: Uuid, empty: bool) -> Result<()> {
        self.set(id, Column::BaseEmpty, Expr::val(i64::from(empty)))
            .await
    }

    /// Record a finished fetch. The base moves to `revision` unless the mirror
    /// is `behind` the base already known, or the base changed since the fetch
    /// started (`compared_with` is what it was then): a slow fetch must not
    /// take the base backwards.
    pub async fn record_fetch(
        &self,
        id: Uuid,
        behind: bool,
        compared_with: &str,
        revision: &str,
    ) -> Result<()> {
        let known = Func::coalesce([Expr::col(Column::BaseRevision), Expr::val("")]);
        let keep = Expr::val(behind).or(Expr::expr(known).ne(compared_with));
        let base = Expr::case(keep, Expr::col(Column::BaseRevision)).finally(Expr::val(revision));
        Repos::update_many()
            .col_expr(Column::BaseRevision, base.into())
            .col_expr(Column::FetchedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Remove a repository inside a transaction the caller holds, with the
    /// caller's other changes to the tasks that used it.
    // sqlx: joins the transaction unlink_repo opens (tenancy.rs); moves when that opener does.
    pub async fn delete_in(connection: &mut SqliteConnection, id: Uuid) -> Result<()> {
        sqlx::query("delete from repos where id = ?")
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Every repository in a workspace.
    pub async fn ids_in_workspace(&self, workspace_id: Uuid) -> Result<Vec<Uuid>> {
        Ok(Repos::find()
            .select_only()
            .column(Column::Id)
            .join(JoinType::InnerJoin, Relation::Projects.def())
            .filter(projects::Column::WorkspaceId.eq(workspace_id))
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// The repository a workspace has had longest.
    pub async fn oldest_in_workspace(&self, workspace_id: Uuid) -> Result<Option<Uuid>> {
        Ok(Repos::find()
            .select_only()
            .column(Column::Id)
            .join(JoinType::InnerJoin, Relation::Projects.def())
            .filter(projects::Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Who holds the lock on a repository and until when, as stored. The lock
    /// may have expired; that is the caller's to judge.
    pub async fn lock(&self, id: Uuid) -> Result<Option<(String, String)>> {
        Ok(RepoLocks::find_by_id(id)
            .select_only()
            .columns([repo_locks::Column::Holder, repo_locks::Column::ExpiresAt])
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Give the lock on a repository to `holder`, replacing whoever had it.
    pub async fn set_lock(
        &self,
        id: Uuid,
        holder: &str,
        acquired_at: &str,
        expires_at: &str,
    ) -> Result<()> {
        let row = repo_locks::ActiveModel {
            repo_id: Set(id),
            holder: Set(holder.to_owned()),
            acquired_at: Set(acquired_at.to_owned()),
            expires_at: Set(expires_at.to_owned()),
        };
        let replace = OnConflict::column(repo_locks::Column::RepoId)
            .update_columns([
                repo_locks::Column::Holder,
                repo_locks::Column::AcquiredAt,
                repo_locks::Column::ExpiresAt,
            ])
            .to_owned();
        RepoLocks::insert(row)
            .on_conflict(replace)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Release the lock on a repository.
    pub async fn unlock(&self, id: Uuid) -> Result<()> {
        RepoLocks::delete_by_id(id).exec(&self.db.orm).await?;
        Ok(())
    }

    /// The environments some repository records, by name. `None` when the
    /// database is older than the recording, so nothing can be told about
    /// which environments are in use.
    pub async fn environments_in_use(&self) -> Result<Option<Vec<String>>> {
        // Raw: reads the schema itself (sqlite_master / pragma_table_info), which has no entity.
        let tables = count(
            self.db
                .orm
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "select count(*) from sqlite_master where type = 'table' and name = 'repos'",
                ))
                .await?,
        )?;
        if tables == 0 {
            return Ok(Some(Vec::new()));
        }
        // Raw: reads the schema itself (sqlite_master / pragma_table_info), which has no entity.
        let recorded = count(
            self.db
                .orm
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "select count(*) from pragma_table_info('repos') where name = 'environment'",
                ))
                .await?,
        )?;
        if recorded == 0 {
            return Ok(None);
        }
        // Only this column is read: `doctor` asks databases of any age.
        let environments = Repos::find()
            .select_only()
            .column(Column::Environment)
            .distinct()
            .filter(Column::Environment.is_not_null())
            .order_by_asc(Column::Environment)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(Some(environments))
    }

    /// The workspace a repository belongs to, through its project.
    pub async fn workspace_of(&self, id: Uuid) -> Result<Option<Uuid>> {
        Ok(Repos::find()
            .select_only()
            .column(projects::Column::WorkspaceId)
            .join(JoinType::InnerJoin, Relation::Projects.def())
            .filter(Column::Id.eq(id))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Store one column of a repository. A missing repository is left alone.
    async fn set(&self, id: Uuid, column: Column, value: SimpleExpr) -> Result<()> {
        Repos::update_many()
            .col_expr(column, value)
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// The one number a `select count(*)` reads.
fn count(row: Option<QueryResult>) -> Result<i64> {
    let row = row.context("select count(*) gave no row")?;
    Ok(row.try_get_by_index::<i64>(0)?)
}

#[cfg(test)]
mod tests;
