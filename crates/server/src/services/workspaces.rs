//! Workspaces: the top of the tree. Projects, tasks, agents and notes all
//! belong to one.

use crate::db::{now_rfc3339, Db};
use crate::model::Workspace;
use anyhow::{anyhow, bail, Context, Result};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// Every read and write of a workspace. It holds the database; what it
/// returns is plain data.
pub struct WorkspaceService<'a> {
    db: &'a Db,
}

impl<'a> WorkspaceService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One workspace by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Workspace>> {
        Ok(
            sqlx::query_as::<_, Workspace>("select * from workspaces where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One workspace by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Workspace> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("workspace {id} not found"))
    }

    /// Every workspace on the server, oldest first.
    pub async fn list(&self) -> Result<Vec<Workspace>> {
        Ok(
            sqlx::query_as::<_, Workspace>("select * from workspaces order by created_at, id")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// The workspaces a person is a member of, oldest first.
    pub async fn of_member(&self, user: Uuid) -> Result<Vec<Workspace>> {
        Ok(sqlx::query_as::<_, Workspace>(
            "select w.* from workspaces w
             join workspace_members m on m.workspace_id = w.id
             where m.user_id = ?
             order by w.created_at, w.id",
        )
        .bind(user)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The ids of every workspace, read through a transaction the caller
    /// holds: the pool would wait on the lock that transaction has.
    pub async fn ids_in(connection: &mut SqliteConnection) -> Result<Vec<Uuid>> {
        Ok(sqlx::query_scalar("select id from workspaces")
            .fetch_all(connection)
            .await?)
    }

    /// The workspace new people join. A server has one in practice; the
    /// oldest is the one every existing client already shows.
    pub async fn primary(&self) -> Result<Uuid> {
        sqlx::query_scalar("select id from workspaces order by created_at, id limit 1")
            .fetch_one(&self.db.pool)
            .await
            .context("the server has no workspace")
    }

    /// A slug for `name` that no workspace uses: `local`, then `local-2`,
    /// `local-3`. The slug is what a url or a log line can carry, so it stays
    /// readable.
    pub async fn free_slug(&self, name: &str) -> Result<String> {
        let base: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let base = base.trim_matches('-').to_string();
        let base = if base.is_empty() {
            "workspace".to_string()
        } else {
            base
        };
        for attempt in 0..50 {
            let candidate = if attempt == 0 {
                base.clone()
            } else {
                format!("{base}-{}", attempt + 1)
            };
            let taken: Option<(Uuid,)> = sqlx::query_as("select id from workspaces where slug = ?")
                .bind(&candidate)
                .fetch_optional(&self.db.pool)
                .await?;
            if taken.is_none() {
                return Ok(candidate);
            }
        }
        bail!("could not find a free slug for {name}")
    }

    /// Store a workspace under a slug of its own. The caller has checked the
    /// name and settled the prefix.
    pub async fn create(&self, name: &str, prefix: &str) -> Result<Workspace> {
        let slug = self.free_slug(name).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into workspaces (id, name, slug, default_prefix, created_at) values (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(&slug)
        .bind(prefix)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    /// Store a workspace's name and prefix. The caller has checked both and
    /// rewrites the task keys that carried the old prefix.
    pub async fn rename(&self, id: Uuid, name: &str, prefix: &str) -> Result<()> {
        sqlx::query("update workspaces set name = ?, default_prefix = ? where id = ?")
            .bind(name)
            .bind(prefix)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The harnesses Lumi answers with in some workspace, each once. `None`
    /// when the database is older than Lumi, so nothing tells which harness
    /// it would use; empty when it has no workspaces table.
    pub async fn lumi_harnesses_in_use(&self) -> Result<Option<Vec<String>>> {
        let tables: i64 = sqlx::query_scalar(
            "select count(*) from sqlite_master where type = 'table' and name = 'workspaces'",
        )
        .fetch_one(&self.db.pool)
        .await?;
        if tables == 0 {
            return Ok(Some(Vec::new()));
        }
        let recorded: i64 = sqlx::query_scalar(
            "select count(*) from pragma_table_info('workspaces') where name = 'lumi_harness'",
        )
        .fetch_one(&self.db.pool)
        .await?;
        if recorded == 0 {
            return Ok(None);
        }
        Ok(Some(
            sqlx::query_scalar(
                "select distinct lumi_harness from workspaces where lumi_harness is not null
                 order by lumi_harness",
            )
            .fetch_all(&self.db.pool)
            .await?,
        ))
    }

    /// Choose the harness and model Lumi answers with in this workspace.
    pub async fn set_lumi(&self, id: Uuid, harness: &str, model: &str) -> Result<Workspace> {
        sqlx::query("update workspaces set lumi_harness = ?, lumi_model = ? where id = ?")
            .bind(harness)
            .bind(model)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        self.get(id).await
    }

    /// Set the time zone routines keep time in, by its IANA name.
    pub async fn set_time_zone(&self, id: Uuid, zone: &str) -> Result<Workspace> {
        sqlx::query("update workspaces set time_zone = ? where id = ?")
            .bind(zone)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        self.get(id).await
    }
}

#[cfg(test)]
mod tests;
