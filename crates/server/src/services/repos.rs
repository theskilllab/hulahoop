//! Repositories: what a project's tasks work in, cloned from a url into a
//! mirror Hulahoop owns.

use crate::db::{now_rfc3339, Db};
use crate::model::Repo;
use anyhow::{anyhow, Result};
use hulahoop_core::contract::one_line;
use hulahoop_core::CONTRACT_VERSION;
use sqlx::SqliteConnection;
use uuid::Uuid;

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
        Ok(
            sqlx::query_as::<_, Repo>("select * from repos where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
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
        Ok(sqlx::query_as::<_, Repo>(
            "select * from repos where project_id = ? order by created_at, id",
        )
        .bind(project_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The project's repository when it has exactly one; a task filed there
    /// takes it at once. With none or several the task starts without one.
    pub async fn sole_of(&self, project_id: Uuid) -> Result<Option<Uuid>> {
        let repos: Vec<Uuid> =
            sqlx::query_scalar("select id from repos where project_id = ? limit 2")
                .bind(project_id)
                .fetch_all(&self.db.pool)
                .await?;
        Ok(match repos.as_slice() {
            [only] => Some(*only),
            _ => None,
        })
    }

    /// Every repository that has a remote url, oldest first: the ones a pull
    /// request could exist for.
    pub async fn with_remote(&self) -> Result<Vec<Repo>> {
        Ok(sqlx::query_as::<_, Repo>(
            "select * from repos where remote_url is not null order by created_at",
        )
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// Attach a repository and return its id.
    pub async fn create(&self, new: NewRepo<'_>) -> Result<Uuid> {
        let mut connection = self.db.pool.acquire().await?;
        Self::create_in(&mut connection, new).await
    }

    /// [`Self::create`] inside a transaction the caller holds, so a project
    /// and its repositories are saved together or not at all.
    pub async fn create_in(connection: &mut SqliteConnection, new: NewRepo<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into repos (id, project_id, name, remote_url, vcs, base_bookmark, contract, contract_version, created_at)
             values (?, ?, ?, ?, ?, ?, 'nix+just', ?, ?)",
        )
        .bind(id)
        .bind(new.project_id)
        .bind(new.name)
        .bind(new.remote_url)
        .bind(new.vcs)
        .bind(new.base_bookmark)
        .bind(CONTRACT_VERSION)
        .bind(now_rfc3339())
        .execute(connection)
        .await?;
        Ok(id)
    }

    pub async fn rename(&self, id: Uuid, name: &str) -> Result<()> {
        sqlx::query("update repos set name = ? where id = ?")
            .bind(name)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    pub async fn set_base_bookmark(&self, id: Uuid, bookmark: &str) -> Result<()> {
        sqlx::query("update repos set base_bookmark = ? where id = ?")
            .bind(bookmark)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Point a repository at another url. What was learned from the old one,
    /// its base revision and when it was fetched, is forgotten with it.
    pub async fn set_remote(&self, id: Uuid, remote_url: &str) -> Result<()> {
        sqlx::query(
            "update repos set remote_url = ?, base_revision = null, fetched_at = null
             where id = ?",
        )
        .bind(remote_url)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// A person writes the description. It is kept to one line, because it is
    /// shown as one line to the agents that choose a repository.
    pub async fn set_description(&self, id: Uuid, description: &str) -> Result<()> {
        sqlx::query("update repos set description = ? where id = ?")
            .bind(one_line(description))
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Give a repository its first description. One a person already chose,
    /// even an empty one, is kept.
    pub async fn seed_description(&self, id: Uuid, description: &str) -> Result<()> {
        sqlx::query("update repos set description = ? where id = ? and description is null")
            .bind(description)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The revision the repository's base bookmark is at, after a merge or a
    /// landing moved it.
    pub async fn set_base_revision(&self, id: Uuid, revision: &str) -> Result<()> {
        sqlx::query("update repos set base_revision = ? where id = ?")
            .bind(revision)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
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
        sqlx::query(
            "update repos set base_revision = case
               when ? or coalesce(base_revision, '') != ? then base_revision
               else ? end,
               fetched_at = ? where id = ?",
        )
        .bind(behind)
        .bind(compared_with)
        .bind(revision)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Remove a repository inside a transaction the caller holds, with the
    /// caller's other changes to the tasks that used it.
    pub async fn delete_in(connection: &mut SqliteConnection, id: Uuid) -> Result<()> {
        sqlx::query("delete from repos where id = ?")
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
