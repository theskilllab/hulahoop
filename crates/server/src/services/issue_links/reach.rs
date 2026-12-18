//! The walk along `after` links: every task a task reaches through them, in
//! any number of steps. It is one recursive query, so it reads the links as
//! they stand at one moment.

use anyhow::Result;
use hulahoop_entity::issue_links::Column;
use hulahoop_entity::prelude::IssueLinks;
use sea_orm::sea_query::{
    Alias, CommonTableExpression, Expr, ExprTrait, JoinType, Query, UnionType, WithClause,
    WithQuery,
};
use sea_orm::{ConnectionTrait, TryGetable};
use uuid::Uuid;

/// The table the walk fills, with its one column `id`.
pub(super) fn reached() -> Alias {
    Alias::new("reach")
}

/// The `id` column of `reached()`.
pub(super) fn reached_id() -> Expr {
    Expr::col((reached(), Alias::new("id")))
}

/// The tasks `issue_id` reaches as the table `reached()`: those it comes
/// after (`before`), or those that come after it.
pub(super) fn reach(issue_id: Uuid, before: bool) -> WithClause {
    let (from, to) = if before {
        (Column::IssueId, Column::LinkedId)
    } else {
        (Column::LinkedId, Column::IssueId)
    };
    let mut first = Query::select()
        .column((IssueLinks, to))
        .from(IssueLinks)
        .and_where(Expr::col((IssueLinks, from)).eq(issue_id))
        .and_where(Expr::col((IssueLinks, Column::Kind)).eq("after"))
        .to_owned();
    let step = Query::select()
        .column((IssueLinks, to))
        .from(IssueLinks)
        .join(
            JoinType::InnerJoin,
            reached(),
            reached_id().equals((IssueLinks, from)),
        )
        .and_where(Expr::col((IssueLinks, Column::Kind)).eq("after"))
        .to_owned();
    let walk = CommonTableExpression::new()
        .query(first.union(UnionType::Distinct, step).to_owned())
        .column(Alias::new("id"))
        .table_name(reached())
        .to_owned();
    WithClause::new().recursive(true).cte(walk).to_owned()
}

/// The first column of every row `query` reads.
pub(super) async fn first_column<T: TryGetable, C: ConnectionTrait>(
    connection: &C,
    query: &WithQuery,
) -> Result<Vec<T>> {
    let rows = connection.query_all(query).await?;
    Ok(rows
        .iter()
        .map(|row| row.try_get_by_index::<T>(0))
        .collect::<Result<_, _>>()?)
}
