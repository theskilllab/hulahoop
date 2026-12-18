//! What a run is given from memory: which notes are in reach, which fit the
//! budget, and what reading them changes.

use super::rows::{live, rowid};
use super::MemoryService;
use crate::db::now_rfc3339;
use crate::model::Issue;
use anyhow::Result;
use chrono::DateTime;
use hulahoop_core::memory::{
    fts_query, note_file_name, render_index, select_index, IndexCandidate, MEMORY_ARCHIVE_RUNS,
    MEMORY_STALE_RUNS,
};
use hulahoop_core::runspec::MemoryNote;
use hulahoop_entity::memories::Column;
use hulahoop_entity::prelude::{Issues, Memories, Runs};
use hulahoop_entity::{issues, runs};
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, Func, Query, SimpleExpr};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QuerySelect};
use std::collections::HashMap;
use uuid::Uuid;

/// What a run is told about memory: the index for the prompt and the notes the
/// runner writes into `.hulahoop/memory/`.
#[derive(Debug, Clone, Default)]
pub struct MemoryIndex {
    pub index: String,
    pub notes: Vec<MemoryNote>,
    /// The notes listed, to be counted as used once the run is claimed.
    pub used: Vec<Uuid>,
    /// Notes idle for so long they are due for archiving at the claim.
    pub expired: Vec<Uuid>,
    /// The body of the run's repository's onboarding note, for its own prompt
    /// section; empty when there is none.
    pub onboarding: String,
}

/// How many full-text matches count as "relevant to the task".
pub(super) const MATCH_LIMIT: i64 = 100;

/// A live memory in reach of a run, as the index query returns it.
type Reachable = (i64, Uuid, String, String, String, String, i64, String, i64);

impl MemoryService<'_> {
    /// The memory index for a run on `issue` in `repo_id` by `agent_name`,
    /// within `budget` tokens. A run reaches the workspace's notes, its
    /// project's, its repository's, its own agent's and the people's; another
    /// project's or repository's never. The repository's onboarding note is
    /// given apart from the budget. This only reads: `record_use` applies the
    /// index's effects when a run is claimed.
    pub async fn index(
        &self,
        issue: &Issue,
        repo_id: Option<Uuid>,
        agent_name: &str,
        budget: usize,
    ) -> Result<MemoryIndex> {
        let project_ref = issue
            .project_id
            .map(|id| id.to_string())
            .unwrap_or_default();
        // No repository note has an empty ref, so a run with no repository
        // reaches none.
        let repo_ref = repo_id.map(|id| id.to_string()).unwrap_or_default();
        let reach = Condition::any()
            .add(Column::Scope.is_in(["workspace", "person"]))
            .add(in_scope("project", project_ref))
            .add(in_scope("repository", repo_ref).add(Column::Kind.ne("onboarding")))
            .add(in_scope("agent", agent_name.to_owned()));
        let rows: Vec<Reachable> = Memories::find()
            .select_only()
            .expr(rowid())
            .columns([
                Column::Id,
                Column::Scope,
                Column::Kind,
                Column::Title,
                Column::Body,
                Column::UseCount,
                Column::UpdatedAt,
            ])
            .expr_as(runs_since_used(), "idle")
            .filter(Column::WorkspaceId.eq(issue.workspace_id))
            .filter(live())
            .filter(Column::PrivateTo.is_null())
            .filter(reach)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let matches = self.matching_rows(issue).await?;
        let mut candidates = Vec::new();
        let mut expired = Vec::new();
        let mut notes = HashMap::new();
        for (seq, id, scope, kind, title, body, use_count, updated, idle) in rows {
            if idle >= MEMORY_ARCHIVE_RUNS {
                expired.push(id);
                continue;
            }
            let text = format!("# {title}\n\n{scope} {kind}\n\n{body}\n");
            notes.insert(seq, (id, text));
            candidates.push(IndexCandidate {
                seq,
                scope,
                kind,
                title,
                stale: idle >= MEMORY_STALE_RUNS,
                match_rank: matches
                    .iter()
                    .position(|rowid| *rowid == seq)
                    .map(|p| p as i64),
                use_count,
                updated_at: DateTime::parse_from_rfc3339(&updated).map_or(0, |at| at.timestamp()),
            });
        }
        let chosen = select_index(candidates, budget);
        let mut listed = Vec::new();
        let mut used = Vec::new();
        for candidate in &chosen {
            let (id, text) = notes.remove(&candidate.seq).unwrap_or_default();
            used.push(id);
            listed.push(MemoryNote {
                file: note_file_name(candidate.seq, &candidate.title),
                body: text,
            });
        }
        let mut index = MemoryIndex {
            index: render_index(&chosen),
            notes: listed,
            used,
            expired,
            onboarding: String::new(),
        };
        self.give_onboarding(repo_id, &mut index).await?;
        Ok(index)
    }

    /// Applies what an index implies once its run is claimed: every note listed
    /// counts as used (which keeps it out of the stale tail) and notes idle past
    /// `MEMORY_ARCHIVE_RUNS` are archived. One statement each, however many notes.
    pub async fn record_use(&self, index: &MemoryIndex) -> Result<()> {
        let now = now_rfc3339();
        if !index.used.is_empty() {
            Memories::update_many()
                .col_expr(Column::LastUsedAt, Expr::value(now.as_str()))
                .col_expr(Column::UseCount, Expr::col(Column::UseCount).add(1))
                .filter(Column::Id.is_in(index.used.iter().copied()))
                .exec(&self.db.orm)
                .await?;
        }
        if !index.expired.is_empty() {
            Memories::update_many()
                .col_expr(Column::ArchivedAt, Expr::value(now.as_str()))
                .filter(Column::Id.is_in(index.expired.iter().copied()))
                .exec(&self.db.orm)
                .await?;
        }
        Ok(())
    }

    /// Row ids of the notes that match the task's words, best first.
    pub(super) async fn matching_rows(&self, issue: &Issue) -> Result<Vec<i64>> {
        let Some(query) = fts_query(&format!("{} {}", issue.title, issue.body)) else {
            return Ok(Vec::new());
        };
        // sqlx: full-text search (memories_fts) has no entity and stays on sqlx.
        Ok(sqlx::query_scalar(
            "select memories_fts.rowid from memories_fts
             join memories m on m.rowid = memories_fts.rowid
             where memories_fts match ? and m.workspace_id = ?
               and m.replaced_by is null and m.archived_at is null and m.private_to is null
             order by memories_fts.rank limit ?",
        )
        .bind(query)
        .bind(issue.workspace_id)
        .bind(MATCH_LIMIT)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

/// Notes of one `scope` whose `scope_ref` is `scope_ref`.
fn in_scope(scope: &str, scope_ref: String) -> Condition {
    Condition::all()
        .add(Column::Scope.eq(scope))
        .add(Column::ScopeRef.eq(scope_ref))
}

/// How many of the workspace's runs started since the note was last used,
/// or since it was written when it never was.
fn runs_since_used() -> SimpleExpr {
    let runs_since = Query::select()
        .expr(Expr::col(Asterisk).count())
        .from(Runs)
        .inner_join(
            Issues,
            Expr::col((Issues, issues::Column::Id)).equals((Runs, runs::Column::IssueId)),
        )
        .and_where(
            Expr::col((Issues, issues::Column::WorkspaceId))
                .equals((Memories, Column::WorkspaceId)),
        )
        .and_where(
            Expr::col((Runs, runs::Column::CreatedAt)).gt(Func::coalesce([
                Expr::col((Memories, Column::LastUsedAt)),
                Expr::col((Memories, Column::CreatedAt)),
            ])),
        )
        .to_owned();
    SimpleExpr::from(runs_since)
}
