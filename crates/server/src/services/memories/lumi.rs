//! The notes Lumi is given with a question: the asker's own private notes and
//! the workspace's shared ones. These reads never count a use: a note given
//! to Lumi is not a note a run was given.

use super::MemoryService;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_core::memory::ONBOARDING;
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
        let notes = sqlx::query_as(AssertSqlSafe(format!(
            "select m.id, m.scope, null as of, m.kind, m.title, m.body, m.updated_at
             from memories m where {LIVE} and m.private_to = ?
             order by m.updated_at desc, m.id limit ?"
        )))
        .bind(workspace)
        .bind(user)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?;
        let total = sqlx::query_scalar(AssertSqlSafe(format!(
            "select count(*) from memories m where {LIVE} and m.private_to = ?"
        )))
        .bind(workspace)
        .bind(user)
        .fetch_one(&self.db.pool)
        .await?;
        Ok((notes, total))
    }

    /// The shared notes that match `words` (an `fts_query`), best rank first,
    /// at most `limit`, and how many match in all.
    pub async fn shared_matching(
        &self,
        workspace: Uuid,
        words: &str,
        limit: i64,
    ) -> Result<(Vec<LumiNote>, i64)> {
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
        Ok(sqlx::query_as(AssertSqlSafe(format!(
            "{SHARED_SELECT} where {LIVE} and {SHARED}
             order by m.updated_at desc, m.id limit ?"
        )))
        .bind(workspace)
        .bind(ONBOARDING)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }
}
