//! Comments on a task: what people, agents and the server said, in order.

use crate::db::{now_rfc3339, Db};
use crate::model::Comment;
use anyhow::{anyhow, Result};
use hulahoop_entity::comments::{ActiveModel, Column, Model};
use hulahoop_entity::prelude::Comments;
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, Order, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

mod rows;

/// A comment to store.
pub struct NewComment<'a> {
    pub issue_id: Uuid,
    /// `human`, `agent` or `server`.
    pub author_type: &'a str,
    pub author_id: Option<&'a str>,
    pub body: &'a str,
    pub pinned: bool,
    /// The run that wrote it, when one did.
    pub run_id: Option<Uuid>,
    /// The comment this one answers, when it resumes a blocked task.
    pub answers: Option<Uuid>,
    /// The comment this one replies to, when it is an agent's first words of
    /// a turn that comment started.
    pub replies: Option<Uuid>,
}

/// A comment as it is handed to an agent or an MCP client. `created_at` is
/// the stored text, because those readers pass it back as `since` and it has
/// to compare equal to what the database holds.
pub struct Said {
    pub id: Uuid,
    pub author_type: String,
    pub author_id: Option<String>,
    pub body: String,
    pub pinned: bool,
    pub created_at: String,
    /// The comment this one replies to, when it is an agent's first words.
    pub replies_to_comment_id: Option<Uuid>,
}

/// Every read and write of a comment. It holds the database; what it
/// returns is plain data.
pub struct CommentService<'a> {
    db: &'a Db,
}

impl<'a> CommentService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One comment by id, or `None` when it is gone.
    pub async fn find(&self, id: Uuid) -> Result<Option<Comment>> {
        let row = Comments::find_by_id(id).one(&self.db.orm).await?;
        row.map(Comment::try_from).transpose()
    }

    /// One comment by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Comment> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("comment {id} not found"))
    }

    /// When a comment was stored, as the text the database holds.
    pub async fn created_at(&self, id: Uuid) -> Result<String> {
        Comments::find_by_id(id)
            .select_only()
            .column(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?
            .ok_or_else(|| anyhow!("comment {id} not found"))
    }

    /// A task's whole thread. Comments stored in the same instant keep the order
    /// they were stored in.
    pub async fn thread(&self, issue_id: Uuid, newest_first: bool) -> Result<Vec<Comment>> {
        let order = if newest_first {
            Order::Desc
        } else {
            Order::Asc
        };
        Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .order_by(Column::CreatedAt, order.clone())
            .order_by(rowid(), order)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(Comment::try_from)
            .collect()
    }

    /// A task's comments after `since`, oldest first; all of them when `since`
    /// is `None`.
    pub async fn since(&self, issue_id: Uuid, since: Option<&str>) -> Result<Vec<Said>> {
        let rows = Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(after(since))
            .order_by(julianday(Expr::col(Column::CreatedAt)), Order::Asc)
            .order_by(rowid(), Order::Asc)
            .all(&self.db.orm)
            .await?;
        Ok(said(rows))
    }

    /// What people and Lumi wrote on a task after `since`, newest first, at most
    /// `limit`. Agents' and the server's own comments are left out: a turn is
    /// handed these as what changed the brief.
    pub async fn from_people_since(
        &self,
        issue_id: Uuid,
        since: Option<&str>,
        limit: i64,
    ) -> Result<Vec<Said>> {
        let people = Condition::any()
            .add(Column::AuthorType.eq("human"))
            .add(Column::AuthorId.eq("lumi"));
        let rows = Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(people)
            .filter(after(since))
            .order_by(julianday(Expr::col(Column::CreatedAt)), Order::Desc)
            .order_by(rowid(), Order::Desc)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?;
        Ok(said(rows))
    }

    /// The last `limit` comments on a task, oldest first.
    pub async fn latest(&self, issue_id: Uuid, limit: i64) -> Result<Vec<Said>> {
        let mut rows = Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?;
        // Newest first to take the last `limit`; ids are unique, so the
        // reverse is exactly oldest first.
        rows.reverse();
        Ok(said(rows))
    }

    /// The newest comment that answers `question`, with the mentions it
    /// carries. A comment written after it that answers nothing does not
    /// replace it.
    pub async fn answer_to(&self, question: Uuid) -> Result<Option<Comment>> {
        let row = Comments::find()
            .filter(Column::AnswersCommentId.eq(question))
            .order_by_desc(Column::CreatedAt)
            .order_by(rowid(), Order::Desc)
            .one(&self.db.orm)
            .await?;
        row.map(Comment::try_from).transpose()
    }

    /// The agent's reply a run has already posted, if any: a run replies once.
    pub async fn reply_of_run(&self, run_id: Uuid) -> Result<Option<Uuid>> {
        Ok(Comments::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::RunId.eq(run_id))
            .filter(Column::RepliesToCommentId.is_not_null())
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The newest thing a person wrote on a task.
    pub async fn latest_from_a_person(&self, issue_id: Uuid) -> Result<Option<String>> {
        Ok(Comments::find()
            .select_only()
            .column(Column::Body)
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::AuthorType.eq("human"))
            .order_by_desc(Column::CreatedAt)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Whether the server has already said exactly this on the task. A notice
    /// that would repeat on every sweep is posted once.
    pub async fn server_said(&self, issue_id: Uuid, body: &str) -> Result<bool> {
        let said = Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::AuthorType.eq("server"))
            .filter(Column::Body.eq(body))
            .one(&self.db.orm)
            .await?;
        Ok(said.is_some())
    }

    /// Whether any comment on the task starts with `prefix`. Like the
    /// `like` it builds, a `%` or `_` in `prefix` is a wildcard.
    pub async fn any_starts_with(&self, issue_id: Uuid, prefix: &str) -> Result<bool> {
        let found = Comments::find()
            .filter(Column::IssueId.eq(issue_id))
            .filter(Column::Body.starts_with(prefix))
            .count(&self.db.orm)
            .await?;
        Ok(found > 0)
    }

    /// Store a comment and return its id.
    pub async fn add(&self, new: NewComment<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            issue_id: Set(new.issue_id),
            author_type: Set(new.author_type.to_string()),
            author_id: Set(new.author_id.map(str::to_string)),
            body: Set(new.body.to_string()),
            pinned: Set(i64::from(new.pinned)),
            run_id: Set(new.run_id),
            answers_comment_id: Set(new.answers),
            replies_to_comment_id: Set(new.replies),
            created_at: Set(now_rfc3339()),
            ..Default::default()
        };
        Comments::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(id)
    }

    /// [`add`] inside a transaction the caller holds, so the comment is stored
    /// or dropped together with the caller's other writes.
    ///
    /// Stays on sqlx: it joins sqlx transactions opened by `lumi.rs` and
    /// `engine/lumi_questions.rs`, which a SeaORM statement cannot enter. It
    /// moves with Lumi's sub-task.
    pub async fn add_in(connection: &mut SqliteConnection, new: NewComment<'_>) -> Result<Uuid> {
        let id = Uuid::now_v7();
        sqlx::query("insert into comments (id, issue_id, author_type, author_id, body, pinned, run_id, answers_comment_id, replies_to_comment_id, created_at) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(id)
        .bind(new.issue_id)
        .bind(new.author_type)
        .bind(new.author_id)
        .bind(new.body)
        .bind(new.pinned)
        .bind(new.run_id)
        .bind(new.answers)
        .bind(new.replies)
        .bind(now_rfc3339())
        .execute(connection)
        .await?;
        Ok(id)
    }

    /// Record who a comment mentions, as the JSON the `mentions` resolver reads.
    pub async fn set_mentions(&self, id: Uuid, mentions: &str) -> Result<()> {
        Comments::update_many()
            .col_expr(Column::Mentions, Expr::val(mentions))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// SQLite's `rowid`, which keeps comments stored in the same instant in the
/// order they were stored.
fn rowid() -> Expr {
    Expr::cust("rowid")
}

fn julianday(time: Expr) -> Expr {
    Func::cust("julianday").arg(time).into()
}

/// Stored after `since`, compared as times rather than text, since stored
/// timestamps do not all share one format; everything when `since` is `None`.
fn after(since: Option<&str>) -> Expr {
    let since = julianday(Expr::val(since.map(str::to_string)));
    julianday(Expr::col(Column::CreatedAt)).gt(Func::coalesce([since, Expr::val(0)]))
}

/// A negative limit means no limit to SQLite, as it did to the query this
/// replaced.
fn row_limit(limit: i64) -> Option<u64> {
    u64::try_from(limit).ok()
}

fn said(rows: Vec<Model>) -> Vec<Said> {
    rows.into_iter().map(Said::from).collect()
}

#[cfg(test)]
mod tests;
