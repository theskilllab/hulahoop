//! Agents: who can take a turn in a workspace, and how each one is run.

use crate::db::{now_rfc3339, Db};
use crate::model::{Agent, AgentPreflight};
use anyhow::{anyhow, Context, Result};
use hulahoop_entity::agents::{ActiveModel, Column};
use hulahoop_entity::prelude::{AgentPreflight as Preflights, AgentSkills, Agents, Runs};
use hulahoop_entity::{agent_preflight, agent_skills, repos, runs};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Func, OnConflict, Query, SimpleExpr};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QueryResult, QuerySelect, RelationTrait, Select, Statement,
};
use uuid::Uuid;

mod rows;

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
        Agents::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Agent::try_from)
            .transpose()
    }

    /// One agent by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Agent> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("agent {id} not found"))
    }

    /// A workspace's agents, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<Agent>> {
        Agents::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(Column::CreatedAt)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(Agent::try_from)
            .collect()
    }

    /// The agent a workflow document means by `name`. `Test Author`,
    /// `test author` and `TestAuthor` are the same agent: case and spaces are
    /// how people write, not identity.
    pub async fn find_by_name(&self, workspace_id: Uuid, name: &str) -> Result<Option<Uuid>> {
        // Both sides are folded by SQLite: its `lower` folds ASCII only, and
        // folding the name in Rust would fold more than the stored side.
        Ok(Agents::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Expr::expr(squashed(Expr::col(Column::Name))).eq(squashed(Expr::val(name))))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The agent whose last run is oldest, or that has never run. A status
    /// that says `any` rotates through the roster this way, not to one
    /// favourite.
    pub async fn least_recently_run(&self, workspace_id: Uuid) -> Result<Option<Uuid>> {
        Ok(longest_wait_first(workspace_id)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The workspace's agents, the one whose last run is oldest (or that never
    /// ran) first.
    pub async fn by_longest_wait(&self, workspace_id: Uuid) -> Result<Vec<Uuid>> {
        Ok(longest_wait_first(workspace_id)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    pub async fn create(&self, new: NewAgent<'_>) -> Result<Agent> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        // `agents_md` is left to the column's default, an empty text.
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(new.workspace_id),
            name: Set(new.name.to_string()),
            adapter: Set(new.adapter.to_string()),
            model: Set(new.model.to_string()),
            connector: Set(new.connector.map(str::to_string)),
            created_at: Set(now.clone()),
            updated_at: Set(now),
            ..Default::default()
        };
        Agents::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        self.get(id).await
    }

    pub async fn update(&self, id: Uuid, changes: AgentChanges) -> Result<()> {
        let fields = [
            (Column::Name, changes.name),
            (Column::Adapter, changes.adapter),
            (Column::Model, changes.model),
            (Column::Connector, changes.connector),
        ];
        let mut update = Agents::update_many().filter(Column::Id.eq(id));
        let mut changed = false;
        for (column, value) in fields {
            if let Some(value) = value {
                update = update.col_expr(column, Expr::val(value));
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        update
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Replace the agent's instructions, its `AGENTS.md`.
    pub async fn set_instructions(&self, id: Uuid, agents_md: &str) -> Result<()> {
        Agents::update_many()
            .col_expr(Column::AgentsMd, Expr::val(agents_md))
            .col_expr(Column::UpdatedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Remove an agent, with its preflight results and its skill attachments.
    /// Its runs keep their history. Returns whether there was one to remove.
    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        self.forget_preflights(id).await?;
        AgentSkills::delete_many()
            .filter(agent_skills::Column::AgentId.eq(id))
            .exec(&self.db.orm)
            .await?;
        let done = Agents::delete_many()
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(done.rows_affected > 0)
    }

    /// Whether an agent's command line started in a repository when it was
    /// last probed: `(ok, detail)`. `None` when it was never probed there.
    pub async fn preflight(
        &self,
        id: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<(i64, Option<String>)>> {
        Ok(Preflights::find()
            .select_only()
            .column(agent_preflight::Column::Ok)
            .column(agent_preflight::Column::Detail)
            .filter(agent_preflight::Column::AgentId.eq(id))
            .filter(agent_preflight::Column::RepoId.eq(repo_id))
            .into_tuple()
            .one(&self.db.orm)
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
        let row = agent_preflight::ActiveModel {
            agent_id: Set(id),
            repo_id: Set(repo_id),
            ok: Set(i64::from(ok)),
            detail: Set(detail.to_string()),
            checked_at: Set(now_rfc3339()),
        };
        Preflights::insert(row)
            .on_conflict(
                OnConflict::columns([
                    agent_preflight::Column::AgentId,
                    agent_preflight::Column::RepoId,
                ])
                .update_columns([
                    agent_preflight::Column::Ok,
                    agent_preflight::Column::Detail,
                    agent_preflight::Column::CheckedAt,
                ])
                .to_owned(),
            )
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Forget every probe of an agent: its command line changed, so none of
    /// them says anything about it any more.
    pub async fn forget_preflights(&self, id: Uuid) -> Result<()> {
        Preflights::delete_many()
            .filter(agent_preflight::Column::AgentId.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The adapters some agent runs on, each once. Empty when the database
    /// has no agents yet: `doctor` reads databases of any age.
    pub async fn adapters_in_use(&self) -> Result<Vec<String>> {
        // Raw: reads the schema itself (sqlite_master), which has no entity.
        let tables = count(
            self.db
                .orm
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "select count(*) from sqlite_master where type = 'table' and name = 'agents'",
                ))
                .await?,
        )?;
        if tables == 0 {
            return Ok(Vec::new());
        }
        Ok(Agents::find()
            .select_only()
            .column(Column::Adapter)
            .distinct()
            .order_by_asc(Column::Adapter)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Every probe result for the repositories of a project.
    pub async fn preflights_in_project(&self, project_id: Uuid) -> Result<Vec<AgentPreflight>> {
        Preflights::find()
            .join(JoinType::InnerJoin, agent_preflight::Relation::Repos.def())
            .filter(repos::Column::ProjectId.eq(project_id))
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(AgentPreflight::try_from)
            .collect()
    }
}

/// A name as `find_by_name` compares it: spaces gone, ASCII lowercased.
fn squashed(name: SimpleExpr) -> SimpleExpr {
    Func::lower(Func::cust("replace").arg(name).arg(" ").arg("")).into()
}

/// The workspace's agent ids, the one whose last run is oldest (or that never
/// ran) first, then by name.
fn longest_wait_first(workspace_id: Uuid) -> Select<Agents> {
    let last = Alias::new("r");
    let ran_at = Alias::new("ran_at");
    let last_runs = Query::select()
        .column(runs::Column::AgentId)
        .expr_as(
            Func::max(Expr::col(runs::Column::CreatedAt)),
            ran_at.clone(),
        )
        .from(Runs)
        .group_by_col(runs::Column::AgentId)
        .to_owned();
    let mut select = Agents::find()
        .select_only()
        .column(Column::Id)
        .filter(Column::WorkspaceId.eq(workspace_id))
        .order_by_asc(Func::coalesce([
            Expr::col((last.clone(), ran_at)),
            Expr::val(""),
        ]))
        .order_by_asc(Column::Name);
    QuerySelect::query(&mut select).join_subquery(
        JoinType::LeftJoin,
        last_runs,
        last.clone(),
        Expr::col((last, runs::Column::AgentId)).equals((Agents, Column::Id)),
    );
    select
}

/// The one count a `select count(*)` reads.
fn count(row: Option<QueryResult>) -> Result<i64> {
    let row = row.context("select count(*) gave no row")?;
    Ok(row.try_get_by_index::<i64>(0)?)
}

#[cfg(test)]
mod tests;
