//! The `part_of` side of `issue_links`: which task is a sub-task of which, and
//! in what order. A task has at most one parent, which the database enforces
//! with `issue_links_one_parent`; the other rules are the engine's.

use super::IssueLinkService;
use crate::model::Issue;
use anyhow::{Context, Result};
use hulahoop_entity::issue_links::{ActiveModel, Column, Model, Relation};
use hulahoop_entity::issues;
use hulahoop_entity::prelude::{IssueLinks, Issues};
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, RelationTrait, SqliteTransactionMode, TransactionOptions,
    TransactionTrait,
};
use uuid::Uuid;

/// The order of a parent's sub-tasks, on the unaliased `issue_links` rows.
/// Positions can have gaps after a detach.
pub(super) fn in_order<Q: QueryOrder>(query: Q) -> Q {
    query
        .order_by_asc(Column::Position)
        .order_by_asc(Column::CreatedAt)
        .order_by_asc(Column::IssueId)
}

/// The `issue_links` rows that make `parent` a parent, one per sub-task.
/// Whatever asks whether a task has sub-tasks asks this.
pub(crate) fn sub_task_link(parent: Expr) -> Condition {
    Condition::all()
        .add(Expr::col((IssueLinks, Column::LinkedId)).eq(parent))
        .add(Expr::col((IssueLinks, Column::Kind)).eq("part_of"))
}

/// Which end of a `part_of` link a list of ids names.
#[derive(Clone, Copy)]
enum Owner {
    /// The ids are parents; their sub-tasks are read.
    Parent,
    /// The ids are sub-tasks; their parents are read.
    Child,
}

impl Owner {
    fn column(self) -> Column {
        match self {
            Owner::Parent => Column::LinkedId,
            Owner::Child => Column::IssueId,
        }
    }

    /// The relation to the task at the other end.
    fn other(self) -> Relation {
        match self {
            Owner::Parent => Relation::Issues1,
            Owner::Child => Relation::Issues2,
        }
    }

    fn of(self, link: &Model) -> Uuid {
        match self {
            Owner::Parent => link.linked_id,
            Owner::Child => link.issue_id,
        }
    }
}

/// The parent of `child`, read on `connection`.
async fn parent_in<C: ConnectionTrait>(connection: &C, child: Uuid) -> Result<Option<Uuid>> {
    Ok(IssueLinks::find()
        .select_only()
        .column(Column::LinkedId)
        .filter(Column::IssueId.eq(child))
        .filter(Column::Kind.eq("part_of"))
        .into_tuple()
        .one(connection)
        .await?)
}

/// Remove `child` from the parent it has.
async fn take_out<C: ConnectionTrait>(connection: &C, child: Uuid) -> Result<()> {
    IssueLinks::delete_many()
        .filter(Column::IssueId.eq(child))
        .filter(Column::Kind.eq("part_of"))
        .exec(connection)
        .await?;
    Ok(())
}

/// Write `child` under `parent` at `position`.
async fn put_under<C: ConnectionTrait>(
    connection: &C,
    child: Uuid,
    parent: Uuid,
    position: i64,
    at: &str,
) -> Result<()> {
    let link = ActiveModel {
        issue_id: Set(child),
        linked_id: Set(parent),
        kind: Set("part_of".to_owned()),
        position: Set(Some(position)),
        created_at: Set(at.to_owned()),
    };
    IssueLinks::insert(link)
        .exec_without_returning(connection)
        .await?;
    Ok(())
}

/// Give the sub-tasks of `parent` the positions of `order`, from 0.
async fn number<C: ConnectionTrait>(connection: &C, parent: Uuid, order: &[Uuid]) -> Result<()> {
    for (position, child) in order.iter().enumerate() {
        IssueLinks::update_many()
            .col_expr(Column::Position, Expr::val(position as i64))
            .filter(Column::IssueId.eq(*child))
            .filter(Column::LinkedId.eq(parent))
            .filter(Column::Kind.eq("part_of"))
            .exec(connection)
            .await?;
    }
    Ok(())
}

impl IssueLinkService<'_> {
    /// The task this one is a sub-task of.
    pub async fn parent_of(&self, issue_id: Uuid) -> Result<Option<Uuid>> {
        parent_in(&self.db.orm, issue_id).await
    }

    /// Whether the task has any sub-task.
    pub async fn has_sub_tasks(&self, issue_id: Uuid) -> Result<bool> {
        let one: Option<Uuid> = IssueLinks::find()
            .select_only()
            .column(Column::IssueId)
            .filter(sub_task_link(Expr::val(issue_id)))
            .limit(1)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(one.is_some())
    }

    /// Make `child` the last sub-task of `parent`, taking it from the parent
    /// it had. Returns that old parent; `None` when it had none, or had
    /// `parent` already, in which case nothing is written.
    pub async fn place_under(&self, child: Uuid, parent: Uuid, at: &str) -> Result<Option<Uuid>> {
        let tx = self
            .db
            .orm
            .begin_with_options(TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..Default::default()
            })
            .await?;
        let old = parent_in(&tx, child).await?;
        if old == Some(parent) {
            return Ok(None);
        }
        take_out(&tx, child).await?;
        // Null over no rows, so read as an option.
        let last: Option<Option<i64>> = IssueLinks::find()
            .select_only()
            .expr(Func::max(Expr::col(Column::Position)))
            .filter(Column::LinkedId.eq(parent))
            .filter(Column::Kind.eq("part_of"))
            .into_tuple()
            .one(&tx)
            .await?;
        let position = last.flatten().map_or(0, |last| last + 1);
        put_under(&tx, child, parent, position, at).await?;
        tx.commit().await?;
        Ok(old)
    }

    /// Make `child` a sub-task of `parent` right after `sibling`, or last when
    /// `sibling` is not one, and number every sub-task's position again from 0.
    pub async fn place_after(
        &self,
        child: Uuid,
        parent: Uuid,
        sibling: Uuid,
        at: &str,
    ) -> Result<()> {
        let tx = self
            .db
            .orm
            .begin_with_options(TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..Default::default()
            })
            .await?;
        let others = IssueLinks::find()
            .select_only()
            .column(Column::IssueId)
            .filter(Column::LinkedId.eq(parent))
            .filter(Column::Kind.eq("part_of"))
            .filter(Column::IssueId.ne(child));
        let mut order: Vec<Uuid> = in_order(others).into_tuple().all(&tx).await?;
        let place = order
            .iter()
            .position(|id| *id == sibling)
            .map_or(order.len(), |index| index + 1);
        order.insert(place, child);
        take_out(&tx, child).await?;
        put_under(&tx, child, parent, 0, at).await?;
        number(&tx, parent, &order).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Take `child` out of its parent; returns the parent it had.
    pub async fn detach(&self, child: Uuid) -> Result<Option<Uuid>> {
        // Built rather than executed by SeaORM: this build has no `RETURNING`
        // support, and one statement reads the parent it removes.
        let detach = IssueLinks::delete_many()
            .filter(Column::IssueId.eq(child))
            .filter(Column::Kind.eq("part_of"))
            .into_query()
            .returning_col(Column::LinkedId)
            .to_owned();
        let row = self.db.orm.query_one(&detach).await?;
        Ok(row.map(|row| row.try_get_by_index::<Uuid>(0)).transpose()?)
    }

    /// Give `parent`'s sub-tasks the positions of `order`, from 0. The caller
    /// has checked that `order` names each sub-task exactly once.
    pub async fn set_order(&self, parent: Uuid, order: &[Uuid]) -> Result<()> {
        let tx = self
            .db
            .orm
            .begin_with_options(TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..Default::default()
            })
            .await?;
        number(&tx, parent, order).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The ids of `parent`'s sub-tasks, in order.
    pub async fn sub_task_ids(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        let children = IssueLinks::find()
            .select_only()
            .column(Column::IssueId)
            .filter(Column::LinkedId.eq(parent))
            .filter(Column::Kind.eq("part_of"));
        Ok(in_order(children).into_tuple().all(&self.db.orm).await?)
    }

    /// The sub-tasks of many parents in one query: `(parent id, sub-task)`,
    /// each parent's in order.
    pub async fn sub_tasks_of(&self, parents: &[Uuid]) -> Result<Vec<(Uuid, Issue)>> {
        self.linked(parents, Owner::Parent).await
    }

    /// The parents of many sub-tasks in one query: `(sub-task id, parent)`.
    pub async fn parents_of(&self, children: &[Uuid]) -> Result<Vec<(Uuid, Issue)>> {
        self.linked(children, Owner::Child).await
    }

    /// Tasks across `part_of` rows whose `owner` end is one of `ids`, read
    /// from the other end, with the owner they belong to.
    async fn linked(&self, ids: &[Uuid], owner: Owner) -> Result<Vec<(Uuid, Issue)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let links = IssueLinks::find()
            .select_also(Issues)
            .join(JoinType::InnerJoin, owner.other().def())
            .filter(Column::Kind.eq("part_of"))
            .filter(owner.column().is_in(ids.iter().copied()))
            .order_by_asc(owner.column());
        let rows: Vec<(Model, Option<issues::Model>)> = in_order(links).all(&self.db.orm).await?;
        rows.into_iter()
            .map(|(link, task)| {
                let task = task.context("a linked task the join found")?;
                Ok((owner.of(&link), Issue::try_from(task)?))
            })
            .collect()
    }
}
