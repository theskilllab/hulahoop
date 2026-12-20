//! Workspaces: the top of the tree. Projects, tasks, agents and notes all
//! belong to one.

use crate::db::{now_rfc3339, Db};
use crate::model::Workspace;
use anyhow::{anyhow, bail, Context, Result};
use hulahoop_entity::prelude::{Users, WorkspaceMembers, Workspaces};
use hulahoop_entity::users::ActiveModel as UserRow;
use hulahoop_entity::workspace_members::{ActiveModel as MemberRow, Column as MemberColumn};
use hulahoop_entity::workspaces::{ActiveModel, Column, Model, Relation};
use sea_orm::sea_query::Expr;
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbBackend, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QueryResult, QuerySelect, RelationTrait, Select, Statement,
};
use uuid::Uuid;

mod rows;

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
        let row = Workspaces::find_by_id(id).one(&self.db.orm).await?;
        row.map(Workspace::try_from).transpose()
    }

    /// One workspace by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Workspace> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("workspace {id} not found"))
    }

    /// Every workspace on the server, oldest first.
    pub async fn list(&self) -> Result<Vec<Workspace>> {
        workspaces(oldest_first(Workspaces::find()).all(&self.db.orm).await?)
    }

    /// The workspaces a person is a member of, oldest first.
    pub async fn of_member(&self, user: Uuid) -> Result<Vec<Workspace>> {
        let rows = oldest_first(Workspaces::find())
            .join(JoinType::InnerJoin, Relation::WorkspaceMembers.def())
            .filter(MemberColumn::UserId.eq(user))
            .all(&self.db.orm)
            .await?;
        workspaces(rows)
    }

    /// The ids of every workspace, read through a transaction the caller
    /// holds: the pool would wait on the lock that transaction has.
    pub async fn ids_in<C: ConnectionTrait>(connection: &C) -> Result<Vec<Uuid>> {
        Ok(Workspaces::find()
            .select_only()
            .column(Column::Id)
            .into_tuple()
            .all(connection)
            .await?)
    }

    /// The workspace new people join. A server has one in practice; the
    /// oldest is the one every existing client already shows.
    pub async fn primary(&self) -> Result<Uuid> {
        let first: Option<Uuid> = oldest_first(Workspaces::find())
            .select_only()
            .column(Column::Id)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        first.context("the server has no workspace")
    }

    /// One user, one workspace, one membership: local mode with rows that are
    /// real, so remote mode does not need a migration. The workspace's id;
    /// the one already there when there is one.
    pub async fn seed_local(&self) -> Result<Uuid> {
        let existing: Option<Uuid> = Workspaces::find()
            .select_only()
            .column(Column::Id)
            .limit(1)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        if let Some(id) = existing {
            return Ok(id);
        }

        let now = now_rfc3339();
        let user_id = Uuid::now_v7();
        let workspace_id = Uuid::now_v7();
        // `Local` gives `LOC`, so an issue filed with no project reads `LOC-3`
        // rather than `WS-3`. The name is the input; the prefix follows it.
        let prefix: String = "Local".chars().take(3).collect::<String>().to_uppercase();
        Users::insert(UserRow {
            id: Set(user_id),
            name: Set("you".to_string()),
            email: Set(None),
            created_at: Set(now.clone()),
            ..Default::default()
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        Workspaces::insert(ActiveModel {
            id: Set(workspace_id),
            name: Set("Local".to_string()),
            slug: Set("local".to_string()),
            default_prefix: Set(prefix),
            created_at: Set(now),
            ..Default::default()
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        WorkspaceMembers::insert(MemberRow {
            workspace_id: Set(workspace_id),
            user_id: Set(user_id),
            role: Set("owner".to_string()),
        })
        .exec_without_returning(&self.db.orm)
        .await?;
        Ok(workspace_id)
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
            let taken: Option<Uuid> = Workspaces::find()
                .select_only()
                .column(Column::Id)
                .filter(Column::Slug.eq(&candidate))
                .into_tuple()
                .one(&self.db.orm)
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
        let row = ActiveModel {
            id: Set(id),
            name: Set(name.to_string()),
            slug: Set(slug),
            default_prefix: Set(prefix.to_string()),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        Workspaces::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// Store a workspace's name and prefix. The caller has checked both and
    /// rewrites the task keys that carried the old prefix.
    pub async fn rename(&self, id: Uuid, name: &str, prefix: &str) -> Result<()> {
        Workspaces::update_many()
            .col_expr(Column::Name, Expr::val(name))
            .col_expr(Column::DefaultPrefix, Expr::val(prefix))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The harnesses Lumi answers with in some workspace, each once. `None`
    /// when the database is older than Lumi, so nothing tells which harness
    /// it would use; empty when it has no workspaces table.
    pub async fn lumi_harnesses_in_use(&self) -> Result<Option<Vec<String>>> {
        // Raw: reads the schema itself (sqlite_master / pragma_table_info), which has no entity.
        let tables = count(
            self.db
                .orm
                .query_one_raw(Statement::from_string(
                    DbBackend::Sqlite,
                    "select count(*) from sqlite_master where type = 'table' and name = 'workspaces'",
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
                    "select count(*) from pragma_table_info('workspaces') where name = 'lumi_harness'",
                ))
                .await?,
        )?;
        if recorded == 0 {
            return Ok(None);
        }
        let harnesses = Workspaces::find()
            .select_only()
            .column(Column::LumiHarness)
            .distinct()
            .filter(Column::LumiHarness.is_not_null())
            .order_by_asc(Column::LumiHarness)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(Some(harnesses))
    }

    /// Choose the harness and model Lumi answers with in this workspace.
    pub async fn set_lumi(&self, id: Uuid, harness: &str, model: &str) -> Result<Workspace> {
        Workspaces::update_many()
            .col_expr(Column::LumiHarness, Expr::val(harness))
            .col_expr(Column::LumiModel, Expr::val(model))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// Set the time zone routines keep time in, by its IANA name.
    pub async fn set_time_zone(&self, id: Uuid, zone: &str) -> Result<Workspace> {
        Workspaces::update_many()
            .col_expr(Column::TimeZone, Expr::val(zone))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }
}

/// Oldest first, the order every list of workspaces is shown in.
fn oldest_first(select: Select<Workspaces>) -> Select<Workspaces> {
    select
        .order_by_asc(Column::CreatedAt)
        .order_by_asc(Column::Id)
}

/// The one count a `select count(*)` reads.
fn count(row: Option<QueryResult>) -> Result<i64> {
    let row = row.context("select count(*) gave no row")?;
    Ok(row.try_get_by_index::<i64>(0)?)
}

fn workspaces(rows: Vec<Model>) -> Result<Vec<Workspace>> {
    rows.into_iter().map(Workspace::try_from).collect()
}

#[cfg(test)]
mod tests;
