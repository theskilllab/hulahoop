//! The notes Lumi is given with a question: the asker's own private notes and
//! the workspace's shared ones. These reads never count a use: a note given
//! to Lumi is not a note a run was given.

use super::rows::live;
use super::MemoryService;
use crate::services::stored::stored_time;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_core::memory::ONBOARDING;
use hulahoop_entity::memories::Column;
use hulahoop_entity::prelude::{Memories, Projects, Repos};
use hulahoop_entity::{projects, repos};
use sea_orm::sea_query::{Expr, ExprTrait, Func, IntoColumnRef, SimpleExpr};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Select,
};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

/// A note as Lumi is given it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct LumiNote {
    pub id: Uuid,
    pub scope: String,
    /// The project's or repository's name, or the person's for a shared
    /// person note; none for a workspace note or one whose subject is gone.
    pub of: Option<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub updated_at: DateTime<Utc>,
}

const LIVE: &str = "m.workspace_id = ? and m.replaced_by is null and m.archived_at is null";

/// Shared notes a person may be given: agent notes are for runs, and an
/// onboarding note is a repository's setup, not something to tell a person.
const SHARED: &str = "m.private_to is null
    and m.scope in ('workspace', 'project', 'repository', 'person') and m.kind != ?";

/// Ids are stored as blobs and `scope_ref` as hyphenated text, so a note's
/// project or repository is found by its hex digits.
const SHARED_SELECT: &str = "select m.id, m.scope,
        case m.scope when 'project' then p.name when 'repository' then r.name
                     when 'person' then m.scope_ref end as of,
        m.kind, m.title, m.body, m.updated_at
    from memories m
    left join projects p on m.scope = 'project'
        and lower(hex(p.id)) = replace(lower(m.scope_ref), '-', '')
    left join repos r on m.scope = 'repository'
        and lower(hex(r.id)) = replace(lower(m.scope_ref), '-', '')";

impl MemoryService<'_> {
    /// `user`'s live private notes, newest change first, at most `limit`,
    /// and how many there are in all.
    pub async fn about(
        &self,
        workspace: Uuid,
        user: Uuid,
        limit: i64,
    ) -> Result<(Vec<LumiNote>, i64)> {
        let own = Condition::all()
            .add(Column::WorkspaceId.eq(workspace))
            .add(live())
            .add(Column::PrivateTo.eq(user));
        let rows: Vec<(Uuid, String, String, String, String, String)> = Memories::find()
            .select_only()
            .columns([
                Column::Id,
                Column::Scope,
                Column::Kind,
                Column::Title,
                Column::Body,
                Column::UpdatedAt,
            ])
            .filter(own.clone())
            .order_by_desc(Column::UpdatedAt)
            .order_by_asc(Column::Id)
            .limit(u64::try_from(limit)?)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let notes = rows
            .into_iter()
            .map(|(id, scope, kind, title, body, updated_at)| {
                note((id, scope, None, kind, title, body, updated_at))
            })
            .collect::<Result<_>>()?;
        let total = Memories::find().filter(own).count(&self.db.orm).await?;
        Ok((notes, i64::try_from(total)?))
    }

    /// The shared notes that match `words` (an `fts_query`), best rank first,
    /// at most `limit`, and how many match in all.
    pub async fn shared_matching(
        &self,
        workspace: Uuid,
        words: &str,
        limit: i64,
    ) -> Result<(Vec<LumiNote>, i64)> {
        // sqlx: full-text search (memories_fts) has no entity and stays on sqlx.
        let notes = sqlx::query_as(AssertSqlSafe(format!(
            "{SHARED_SELECT} join memories_fts on memories_fts.rowid = m.rowid
             where memories_fts match ? and {LIVE} and {SHARED}
             order by memories_fts.rank limit ?"
        )))
        .bind(words)
        .bind(workspace)
        .bind(ONBOARDING)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?;
        // sqlx: full-text search (memories_fts) has no entity and stays on sqlx.
        let total = sqlx::query_scalar(AssertSqlSafe(format!(
            "select count(*) from memories m join memories_fts on memories_fts.rowid = m.rowid
             where memories_fts match ? and {LIVE} and {SHARED}"
        )))
        .bind(words)
        .bind(workspace)
        .bind(ONBOARDING)
        .fetch_one(&self.db.pool)
        .await?;
        Ok((notes, total))
    }

    /// The shared notes changed last, newest first, at most `limit`.
    pub async fn shared_recent(&self, workspace: Uuid, limit: i64) -> Result<Vec<LumiNote>> {
        let rows: Vec<NoteRow> = shared_select()
            .filter(Column::WorkspaceId.eq(workspace))
            .filter(live())
            .filter(Column::PrivateTo.is_null())
            .filter(Column::Scope.is_in(["workspace", "project", "repository", "person"]))
            .filter(Column::Kind.ne(ONBOARDING))
            .order_by_desc(Column::UpdatedAt)
            .order_by_asc(Column::Id)
            .limit(u64::try_from(limit)?)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(note).collect()
    }
}

/// A note as the queries read it: id, scope, of, kind, title, body and the
/// stored `updated_at`.
type NoteRow = (Uuid, String, Option<String>, String, String, String, String);

fn note(row: NoteRow) -> Result<LumiNote> {
    let (id, scope, of, kind, title, body, updated_at) = row;
    Ok(LumiNote {
        updated_at: stored_time(&updated_at, "a memory's updated_at")?,
        id,
        scope,
        of,
        kind,
        title,
        body,
    })
}

/// The columns of a shared note, with the name of what it is about.
fn shared_select() -> Select<Memories> {
    let scope = || Expr::col((Memories, Column::Scope));
    let of = Expr::case(
        scope().eq("project"),
        Expr::col((Projects, projects::Column::Name)),
    )
    .case(
        scope().eq("repository"),
        Expr::col((Repos, repos::Column::Name)),
    )
    .case(
        scope().eq("person"),
        Expr::col((Memories, Column::ScopeRef)),
    );
    let mut select = Memories::find()
        .select_only()
        .columns([Column::Id, Column::Scope])
        .expr_as(of, "of")
        .columns([Column::Kind, Column::Title, Column::Body, Column::UpdatedAt]);
    QuerySelect::query(&mut select)
        .join(
            JoinType::LeftJoin,
            Projects,
            scope()
                .eq("project")
                .and(same_id((Projects, projects::Column::Id))),
        )
        .join(
            JoinType::LeftJoin,
            Repos,
            scope()
                .eq("repository")
                .and(same_id((Repos, repos::Column::Id))),
        );
    select
}

/// Ids are stored as blobs and `scope_ref` as hyphenated text, so a note's
/// project or repository is found by its hex digits.
fn same_id(id: impl IntoColumnRef) -> SimpleExpr {
    let digits = Func::lower(Func::cust("hex").arg(Expr::col(id)));
    let scope_ref = Func::cust("replace")
        .arg(Func::lower(Expr::col((Memories, Column::ScopeRef))))
        .arg("-")
        .arg("");
    SimpleExpr::from(digits).eq(scope_ref)
}
