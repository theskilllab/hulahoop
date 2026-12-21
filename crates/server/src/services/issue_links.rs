//! Links between tasks. Two kinds exist: `part_of` makes a task a sub-task of
//! another, in a position among its siblings, and `after` says a task starts
//! and merges after another.
//!
//! What a split is and what its merge order means is decided in `splits.rs`,
//! the rules for sub-tasks in `sub_tasks.rs`. This holds the table; the
//! `part_of` side is in `issue_links/sub_tasks.rs`.

use crate::db::{now_rfc3339, Db};
use crate::model::Issue;
use anyhow::Result;
use async_graphql::SimpleObject;
use hulahoop_entity::issue_links::{ActiveModel, Column, Relation};
use hulahoop_entity::prelude::{IssueLinks, Issues};
use hulahoop_entity::{issues, repos};
use reach::{first_column, reach, reached, reached_id};
use rows::MemberRow;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, InsertStatement, OnConflict, Order, Query};
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QuerySelect, RelationTrait, TransactionTrait,
};
use uuid::Uuid;

/// Merged or cancelled: a task (`issues`) that no longer holds anything back.
fn settled() -> Expr {
    Expr::col((Issues, issues::Column::MergedAt))
        .is_not_null()
        .or(Expr::col((Issues, issues::Column::Status)).eq("cancelled"))
}

/// A link that is there already is left as it is. The values written are
/// never null and `issue_links_one_parent` covers `part_of` rows only, so the
/// primary key is the one thing an `after` link can conflict on.
fn keep_the_link() -> OnConflict {
    OnConflict::columns([Column::IssueId, Column::LinkedId, Column::Kind])
        .do_nothing()
        .to_owned()
}

/// Another task in the same split, as the card, the panel and `read_task`
/// read it.
#[derive(Debug, Clone, SimpleObject)]
pub struct Sibling {
    pub id: Uuid,
    pub key: String,
    pub title: String,
    pub status: String,
    pub repo_name: Option<String>,
    /// Its place in the merge order, from 1.
    pub merge_order: i64,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    /// Merged or cancelled: it no longer holds anything back.
    pub settled: bool,
}

/// A member of a split with when its task was filed, as stored. The merge
/// order is not filled in yet.
pub struct Member {
    pub sibling: Sibling,
    pub created_at: String,
}

/// Reads and writes of the links between tasks. It holds the database.
pub struct IssueLinkService<'a> {
    db: &'a Db,
}

impl<'a> IssueLinkService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// `issue_id` comes after `linked_id`. Adding it twice changes nothing.
    pub async fn add_after(&self, issue_id: Uuid, linked_id: Uuid, at: &str) -> Result<()> {
        let link = ActiveModel {
            issue_id: Set(issue_id),
            linked_id: Set(linked_id),
            kind: Set("after".to_owned()),
            position: NotSet,
            created_at: Set(at.to_owned()),
        };
        IssueLinks::insert(link)
            .on_conflict(keep_the_link())
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Remove the link that `issue_id` comes after `linked_id`; whether there
    /// was one.
    pub async fn remove_after(&self, issue_id: Uuid, linked_id: Uuid) -> Result<bool> {
        let done = IssueLinks::delete_many()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::LinkedId.eq(linked_id))
            .filter(Column::Kind.eq("after"))
            .exec(&self.db.orm)
            .await?;
        Ok(done.rows_affected > 0)
    }

    /// The tasks this one has a direct `after` link to (`before`), or those
    /// with one to it, oldest link first, settled tasks included.
    pub async fn direct(&self, issue_id: Uuid, before: bool) -> Result<Vec<Issue>> {
        let (own, other) = if before {
            (Column::IssueId, Relation::Issues2)
        } else {
            (Column::LinkedId, Relation::Issues1)
        };
        let rows = Issues::find()
            .join(JoinType::InnerJoin, other.def().rev())
            .filter(own.eq(issue_id))
            .filter(Column::Kind.eq("after"))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(issues::Column::Id)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Issue::try_from).collect()
    }

    /// Take a task out of every link. The `after` chain is bridged around it
    /// first, so the task after it still waits on the one before it.
    pub async fn unlink(&self, issue_id: Uuid) -> Result<()> {
        let tx = self.db.orm.begin().await?;
        tx.execute(&bridge_around(issue_id)?).await?;
        IssueLinks::delete_many()
            .filter(
                Condition::any()
                    .add(Column::IssueId.eq(issue_id))
                    .add(Column::LinkedId.eq(issue_id)),
            )
            .exec(&tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The task split off from `origin` for a repository, with its key.
    pub async fn split_for_repo(
        &self,
        origin: Uuid,
        repo_id: Uuid,
    ) -> Result<Option<(Uuid, String)>> {
        Ok(IssueLinks::find()
            .select_only()
            .column(issues::Column::Id)
            .column(issues::Column::IssueKey)
            .join(JoinType::InnerJoin, Relation::Issues1.def())
            .filter(Column::LinkedId.eq(origin))
            .filter(Column::Kind.eq("part_of"))
            .filter(issues::Column::RepoId.eq(repo_id))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The tasks split off from the root of a split: its sub-tasks. The root
    /// is their parent and has no place in the merge order.
    pub async fn members(&self, root: Uuid) -> Result<Vec<Member>> {
        let parts = Query::select()
            .column((IssueLinks, Column::IssueId))
            .from(IssueLinks)
            .and_where(Expr::col((IssueLinks, Column::LinkedId)).eq(root))
            .and_where(Expr::col((IssueLinks, Column::Kind)).eq("part_of"))
            .to_owned();
        let rows = Issues::find()
            .select_only()
            .column(issues::Column::Id)
            .column_as(issues::Column::IssueKey, "key")
            .column(issues::Column::Title)
            .column(issues::Column::Status)
            .column_as(repos::Column::Name, "repo_name")
            .column(issues::Column::PrNumber)
            .column(issues::Column::PrUrl)
            .column_as(settled(), "settled")
            .column(issues::Column::CreatedAt)
            .join(JoinType::LeftJoin, issues::Relation::Repos1.def())
            .filter(issues::Column::Id.in_subquery(parts))
            .into_model::<MemberRow>()
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(Member::from).collect())
    }

    /// Every task an `after` link from this one reaches, in any number of
    /// steps, settled tasks included: the tasks before it (`before`), or
    /// those after it.
    pub async fn reach(&self, issue_id: Uuid, before: bool) -> Result<Vec<Uuid>> {
        let query = Query::select()
            .expr(reached_id())
            .from(reached())
            .and_where(reached_id().ne(issue_id))
            .to_owned()
            .with(reach(issue_id, before));
        first_column(&self.db.orm, &query).await
    }

    /// Keys of the unsettled tasks before (`true`) or after (`false`) this
    /// one in the merge order, oldest first.
    pub async fn unsettled_keys(&self, issue_id: Uuid, before: bool) -> Result<Vec<String>> {
        let query = Query::select()
            .column((Issues, issues::Column::IssueKey))
            .from(Issues)
            .join(
                JoinType::InnerJoin,
                reached(),
                reached_id().equals((Issues, issues::Column::Id)),
            )
            .and_where(Expr::col((Issues, issues::Column::Id)).ne(issue_id))
            .and_where(settled().not())
            .order_by((Issues, issues::Column::CreatedAt), Order::Asc)
            .order_by((Issues, issues::Column::Id), Order::Asc)
            .to_owned()
            .with(reach(issue_id, before));
        first_column(&self.db.orm, &query).await
    }
}

/// The `after` links that bridge around `issue_id`: each task after it comes
/// after each task before it. SQLite parses an `on conflict` after a join's
/// `on` as the join's, so every condition is in the `where`.
fn bridge_around(issue_id: Uuid) -> Result<InsertStatement> {
    let (after, before) = (Alias::new("a"), Alias::new("b"));
    let bridges = Query::select()
        .column((after.clone(), Column::IssueId))
        .column((before.clone(), Column::LinkedId))
        .expr(Expr::val("after"))
        .expr(Expr::val(now_rfc3339()))
        .from_as(IssueLinks, after.clone())
        .join_as(
            JoinType::InnerJoin,
            IssueLinks,
            before.clone(),
            Expr::col((after.clone(), Column::LinkedId)).equals((before.clone(), Column::IssueId)),
        )
        .and_where(Expr::col((after.clone(), Column::LinkedId)).eq(issue_id))
        .and_where(Expr::col((before.clone(), Column::IssueId)).eq(issue_id))
        .and_where(Expr::col((after, Column::Kind)).eq("after"))
        .and_where(Expr::col((before, Column::Kind)).eq("after"))
        .to_owned();
    Ok(Query::insert()
        .into_table(IssueLinks)
        .columns([
            Column::IssueId,
            Column::LinkedId,
            Column::Kind,
            Column::CreatedAt,
        ])
        .select_from(bridges)?
        .on_conflict(keep_the_link())
        .to_owned())
}

mod holds;
mod reach;
mod rows;
mod standing;
mod sub_tasks;

pub(crate) use holds::underway_of;
pub use standing::SubStanding;
pub(crate) use sub_tasks::sub_task_link;

#[cfg(test)]
mod tests;
