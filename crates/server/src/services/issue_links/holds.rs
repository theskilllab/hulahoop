//! What the links hold back: a task that waits for one it comes `after`, and
//! a sub-task that waits for a sibling that may work in its repository. The rules are the
//! engine's (`waits.rs`); these are the reads they need.
//!
//! In every read the unaliased `issue_links` row is the one whose task is
//! returned, and the unaliased `issues` is that task. The asking task's own
//! link is `me` and its own task `t`.

use super::reach::{first_column, reach, reached, reached_id};
use super::sub_tasks::in_order;
use super::IssueLinkService;
use anyhow::{anyhow, Result};
use hulahoop_entity::issue_links::{Column, Relation};
use hulahoop_entity::prelude::{IssueLinks, Issues, Runs};
use hulahoop_entity::{issues, runs};
use sea_orm::sea_query::{Alias, DynIden, Expr, ExprTrait, IntoIden, Order, Query};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, Select,
};
use uuid::Uuid;

/// The asking task's own `part_of` link.
fn me() -> Alias {
    Alias::new("me")
}

/// Merged, done or cancelled: a task (`issues`) that no longer holds
/// anything back. A task closed without a repository never merges, so its
/// status counts too.
fn finished() -> Expr {
    Expr::col((Issues, issues::Column::MergedAt))
        .is_not_null()
        .or(Expr::col((Issues, issues::Column::Status)).is_in(["done", "cancelled"]))
}

/// Whether the task `task` (a name for the issues table) has a run, of any
/// kind.
fn ran(task: impl IntoIden) -> Expr {
    Expr::exists(
        Query::select()
            .expr(Expr::val(1))
            .from(Runs)
            .and_where(Expr::col((Runs, runs::Column::IssueId)).equals((task, issues::Column::Id)))
            .to_owned(),
    )
}

/// Whether the family of the parent (`parent`, a name for the issues table)
/// is underway: the parent has not finished and one of its sub-tasks was
/// worked on (a claimed run, or merged or Done). A queued run alone does not
/// count, as every queued sub-task has one. The queue reads the same rule.
pub(crate) fn underway_of<T: IntoIden + Clone>(parent: T) -> Expr {
    let child = Alias::new("c");
    let claimed = Query::select()
        .expr(Expr::val(1))
        .from(Runs)
        .and_where(
            Expr::col((Runs, runs::Column::IssueId)).equals((child.clone(), issues::Column::Id)),
        )
        .and_where(Expr::col((Runs, runs::Column::StartedAt)).is_not_null())
        .to_owned();
    let worked = Query::select()
        .expr(Expr::val(1))
        .from(IssueLinks)
        .join_as(
            JoinType::InnerJoin,
            Issues,
            child.clone(),
            Expr::col((child.clone(), issues::Column::Id)).equals((IssueLinks, Column::IssueId)),
        )
        .and_where(
            Expr::col((IssueLinks, Column::LinkedId)).equals((parent.clone(), issues::Column::Id)),
        )
        .and_where(Expr::col((IssueLinks, Column::Kind)).eq("part_of"))
        .and_where(
            Expr::col((child.clone(), issues::Column::MergedAt))
                .is_not_null()
                .or(Expr::col((child, issues::Column::Status)).eq("done"))
                .or(Expr::exists(claimed)),
        )
        .to_owned();
    Expr::col((parent.clone(), issues::Column::MergedAt))
        .is_null()
        .and(Expr::col((parent, issues::Column::Status)).is_not_in(["done", "cancelled"]))
        .and(Expr::exists(worked))
}

/// The `part_of` rows of `issue_id`'s siblings with their tasks, `me` being
/// its own link.
fn siblings_of(issue_id: Uuid) -> Select<IssueLinks> {
    let mut select = IssueLinks::find()
        .select_only()
        .join(JoinType::InnerJoin, Relation::Issues1.def())
        .filter(Expr::col((me(), Column::IssueId)).eq(issue_id))
        .filter(Expr::col((me(), Column::Kind)).eq("part_of"));
    QuerySelect::query(&mut select).join_as(
        JoinType::InnerJoin,
        IssueLinks,
        me(),
        Condition::all()
            .add(Expr::col((IssueLinks, Column::LinkedId)).equals((me(), Column::LinkedId)))
            .add(Expr::col((IssueLinks, Column::Kind)).eq("part_of"))
            .add(Expr::col((IssueLinks, Column::IssueId)).ne(Expr::col((me(), Column::IssueId)))),
    );
    select
}

/// The ids of `parent`'s sub-tasks, with their tasks joined.
fn children_of(parent: Uuid) -> Select<IssueLinks> {
    IssueLinks::find()
        .select_only()
        .column(issues::Column::Id)
        .join(JoinType::InnerJoin, Relation::Issues1.def())
        .filter(Column::LinkedId.eq(parent))
        .filter(Column::Kind.eq("part_of"))
}

/// The place of the link `link` among its siblings, as a row value.
fn order_of(link: DynIden) -> Expr {
    Expr::tuple([
        Expr::col((link.clone(), Column::Position)),
        Expr::col((link.clone(), Column::CreatedAt)),
        Expr::col((link, Column::IssueId)),
    ])
}

/// Whether the sibling (`issues`) holds the asking task (`t`), as
/// `held_by_sibling` says.
fn sibling_holds(task: Alias) -> Expr {
    let earlier = order_of(IssueLinks.into_iden()).lt(order_of(me().into_iden()));
    let earlier_holds = Expr::col((Issues, issues::Column::Status))
        .ne("backlog")
        .or(ran(Issues))
        .and(ran(task.clone()).and(ran(Issues).not()).not());
    let later_holds = ran(Issues).and(ran(task).not());
    Expr::case(earlier, earlier_holds)
        .finally(later_holds)
        .into()
}

impl IssueLinkService<'_> {
    /// The key of one unfinished task this one comes after, in any number of
    /// steps; `None` when every one has finished.
    pub async fn held_by_after(&self, issue_id: Uuid) -> Result<Option<String>> {
        let query = Query::select()
            .column((Issues, issues::Column::IssueKey))
            .from(Issues)
            .join(
                JoinType::InnerJoin,
                reached(),
                reached_id().equals((Issues, issues::Column::Id)),
            )
            .and_where(Expr::col((Issues, issues::Column::Id)).ne(issue_id))
            .and_where(finished().not())
            .order_by((Issues, issues::Column::CreatedAt), Order::Asc)
            .order_by((Issues, issues::Column::Id), Order::Asc)
            .limit(1)
            .to_owned()
            .with(reach(issue_id, true));
        let mut keys = first_column(&self.db.orm, &query).await?;
        Ok(keys.pop())
    }

    /// The key of one unfinished sibling that holds this sub-task. Two
    /// siblings match unless both chose a repository and chose different
    /// ones: one with none may still choose the other's. An earlier sibling
    /// holds once it is out of Backlog or has a run, unless this one has a
    /// run and it has none; a later one holds only when it has a run and this
    /// one has none. The two cases exclude each other, so siblings never wait
    /// for each other.
    pub async fn held_by_sibling(&self, issue_id: Uuid) -> Result<Option<String>> {
        let task = Alias::new("t");
        let mut select = siblings_of(issue_id)
            .column(issues::Column::IssueKey)
            .filter(
                Condition::any()
                    .add(issues::Column::RepoId.is_null())
                    .add(Expr::col((task.clone(), issues::Column::RepoId)).is_null())
                    .add(
                        Expr::col((Issues, issues::Column::RepoId))
                            .equals((task.clone(), issues::Column::RepoId)),
                    ),
            )
            .filter(finished().not())
            .filter(sibling_holds(task.clone()));
        QuerySelect::query(&mut select).join_as(
            JoinType::InnerJoin,
            Issues,
            task.clone(),
            Expr::col((task, issues::Column::Id)).equals((me(), Column::IssueId)),
        );
        Ok(in_order(select).into_tuple().one(&self.db.orm).await?)
    }

    /// Whether a person started the task, which lets it past every hold for
    /// good.
    pub async fn let_through(&self, issue_id: Uuid) -> Result<bool> {
        let row: Option<Option<String>> = Issues::find_by_id(issue_id)
            .select_only()
            .column(issues::Column::LetThroughAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        let at = row.ok_or_else(|| anyhow!("issue {issue_id} not found"))?;
        Ok(at.is_some())
    }

    /// Whether any run was ever started on the task.
    pub async fn has_started(&self, issue_id: Uuid) -> Result<bool> {
        let one: Option<Uuid> = Runs::find()
            .select_only()
            .column(runs::Column::Id)
            .filter(runs::Column::IssueId.eq(issue_id))
            .limit(1)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(one.is_some())
    }

    /// Whether the family of `parent` is underway, as `underway_of` says.
    pub async fn family_underway(&self, parent: Uuid) -> Result<bool> {
        let found: Option<Uuid> = Issues::find_by_id(parent)
            .select_only()
            .column(issues::Column::Id)
            .filter(underway_of(Issues))
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(found.is_some())
    }

    /// The tasks a finished task may have held: those with a direct `after`
    /// link to it, then its siblings in order. Finished and blocked tasks are
    /// left out, as nothing starts on them.
    pub async fn released_by(&self, issue_id: Uuid) -> Result<Vec<Uuid>> {
        let mut released: Vec<Uuid> = IssueLinks::find()
            .select_only()
            .column(issues::Column::Id)
            .join(JoinType::InnerJoin, Relation::Issues1.def())
            .filter(Column::LinkedId.eq(issue_id))
            .filter(Column::Kind.eq("after"))
            .filter(finished().not())
            .filter(issues::Column::Status.ne("blocked"))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(issues::Column::Id)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let siblings = siblings_of(issue_id)
            .column(issues::Column::Id)
            .filter(finished().not())
            .filter(issues::Column::Status.ne("blocked"));
        let siblings: Vec<Uuid> = in_order(siblings).into_tuple().all(&self.db.orm).await?;
        for sibling in siblings {
            if !released.contains(&sibling) {
                released.push(sibling);
            }
        }
        Ok(released)
    }

    /// A parent's sub-tasks that have not finished, in order.
    pub async fn unfinished_sub_tasks(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        let children = children_of(parent).filter(finished().not());
        Ok(in_order(children).into_tuple().all(&self.db.orm).await?)
    }

    /// A parent's sub-tasks that have not finished and never started, in
    /// order.
    pub async fn unstarted_sub_tasks(&self, parent: Uuid) -> Result<Vec<Uuid>> {
        let children = children_of(parent)
            .filter(finished().not())
            .filter(ran(Issues).not());
        Ok(in_order(children).into_tuple().all(&self.db.orm).await?)
    }
}
