//! Agents: who can take a turn in a workspace, and how each one is run.

use crate::db::{now_rfc3339, Db};
use crate::model::{Agent, AgentPreflight};
use anyhow::{anyhow, Result};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// An agent to create.
pub struct NewAgent<'a> {
    pub workspace_id: Uuid,
    pub name: &'a str,
    pub adapter: &'a str,
    pub model: &'a str,
    /// Which connector it signs in with; `None` leaves the choice to the server.
    pub connector: Option<&'a str>,
}

/// What to change on an agent. A field left as `None` keeps its value.
#[derive(Default)]
pub struct AgentChanges {
    pub name: Option<String>,
    pub adapter: Option<String>,
    pub model: Option<String>,
    pub connector: Option<String>,
}

/// Every read and write of an agent. It holds the database; what it returns
/// is plain data.
pub struct AgentService<'a> {
    db: &'a Db,
}

impl<'a> AgentService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One agent by id, or `None` when it has been removed.
    pub async fn find(&self, id: Uuid) -> Result<Option<Agent>> {
        Ok(
            sqlx::query_as::<_, Agent>("select * from agents where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?,
        )
    }

    /// One agent by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Agent> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("agent {id} not found"))
    }

    /// A workspace's agents, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Agent>> {
        Ok(sqlx::query_as::<_, Agent>(
            "select * from agents where workspace_id = ? order by created_at",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The agent a workflow document means by `name`. `Test Author`,
    /// `test author` and `TestAuthor` are the same agent: case and spaces are
    /// how people write, not identity.
    pub async fn find_by_name(&self, workspace_id: Uuid, name: &str) -> Result<Option<Uuid>> {
        let found: Option<(Uuid,)> = sqlx::query_as(
            "select id from agents where workspace_id = ? and lower(replace(name, ' ', '')) = lower(replace(?, ' ', '')) limit 1",
        )
        .bind(workspace_id)
        .bind(name)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(found.map(|(id,)| id))
    }

    /// The agent whose last run is oldest, or that has never run. A status
    /// that says `any` rotates through the roster this way, not to one
    /// favourite.
    pub async fn least_recently_run(&self, workspace_id: Uuid) -> Result<Option<Uuid>> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "select a.id from agents a
               left join (select agent_id, max(created_at) as ran_at from runs group by agent_id) r
                 on r.agent_id = a.id
              where a.workspace_id = ?
              order by coalesce(r.ran_at, '') asc, a.name asc
              limit 1",
        )
        .bind(workspace_id)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(row.map(|(id,)| id))
    }

    /// The workspace's agents, the one whose last run is oldest (or that never
    /// ran) first.
    pub async fn by_longest_wait(&self, workspace_id: Uuid) -> Result<Vec<Uuid>> {
        let rows: Vec<(Uuid,)> = sqlx::query_as(
            "select a.id from agents a
               left join (select agent_id, max(created_at) as ran_at from runs group by agent_id) r
                 on r.agent_id = a.id
              where a.workspace_id = ?
              order by coalesce(r.ran_at, '') asc, a.name asc",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?;
        Ok(rows.into_iter().map(|(id,)| id).collect())
    }

    pub async fn create(&self, new: NewAgent<'_>) -> Result<Agent> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into agents (id, workspace_id, name, adapter, model, connector, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(new.workspace_id)
        .bind(new.name)
        .bind(new.adapter)
        .bind(new.model)
        .bind(new.connector)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    pub async fn update(&self, id: Uuid, changes: AgentChanges) -> Result<()> {
        for (column, value) in [
            ("name", changes.name),
            ("adapter", changes.adapter),
            ("model", changes.model),
            ("connector", changes.connector),
        ] {
            if let Some(value) = value {
                // `column` is one of the four names above, never a caller's text.
                sqlx::query(AssertSqlSafe(format!(
                    "update agents set {column} = ?, updated_at = ? where id = ?"
                )))
                .bind(value)
                .bind(now_rfc3339())
                .bind(id)
                .execute(&self.db.pool)
                .await?;
            }
        }
        Ok(())
    }

    /// Replace the agent's instructions, its `AGENTS.md`.
    pub async fn set_instructions(&self, id: Uuid, agents_md: &str) -> Result<()> {
        sqlx::query("update agents set agents_md = ?, updated_at = ? where id = ?")
            .bind(agents_md)
            .bind(now_rfc3339())
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// Remove an agent, with its preflight results and its skill attachments.
    /// Its runs keep their history. Returns whether there was one to remove.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        sqlx::query("delete from agent_preflight where agent_id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        sqlx::query("delete from agent_skills where agent_id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        let done = sqlx::query("delete from agents where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// Whether an agent's command line started in a repository when it was
    /// last probed: `(ok, detail)`. `None` when it was never probed there.
    pub async fn preflight(
        &self,
        id: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<(i64, Option<String>)>> {
        Ok(sqlx::query_as(
            "select ok, detail from agent_preflight where agent_id = ? and repo_id = ?",
        )
        .bind(id)
        .bind(repo_id)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Record the result of probing an agent in a repository, replacing the
    /// one before.
    pub async fn record_preflight(
        &self,
        id: Uuid,
        repo_id: Uuid,
        ok: bool,
        detail: &str,
    ) -> Result<()> {
        sqlx::query(
            "insert into agent_preflight (agent_id, repo_id, ok, detail, checked_at)
             values (?, ?, ?, ?, ?)
             on conflict(agent_id, repo_id) do update set ok = excluded.ok, detail = excluded.detail, checked_at = excluded.checked_at",
        )
        .bind(id)
        .bind(repo_id)
        .bind(ok)
        .bind(detail)
        .bind(now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Forget every probe of an agent: its command line changed, so none of
    /// them says anything about it any more.
    pub async fn forget_preflights(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from agent_preflight where agent_id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The adapters some agent runs on, each once. Empty when the database
    /// has no agents yet: `doctor` reads databases of any age.
    pub async fn adapters_in_use(&self) -> Result<Vec<String>> {
        let tables: i64 = sqlx::query_scalar(
            "select count(*) from sqlite_master where type = 'table' and name = 'agents'",
        )
        .fetch_one(&self.db.pool)
        .await?;
        if tables == 0 {
            return Ok(Vec::new());
        }
        Ok(
            sqlx::query_scalar("select distinct adapter from agents order by adapter")
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// Every probe result for the repositories of a project.
    pub async fn preflights_in_project(&self, project_id: Uuid) -> Result<Vec<AgentPreflight>> {
        Ok(sqlx::query_as::<_, AgentPreflight>(
            "select p.* from agent_preflight p join repos r on r.id = p.repo_id where r.project_id = ?",
        )
        .bind(project_id)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;
