//! Notes that belong to one repository, and its onboarding note: how to work
//! there, given whole to every run in the repository.

use super::rows::{joined, live, rowid, Row};
use super::{MemoryIndex, MemoryService, NewMemory, Saved};
use crate::db::now_rfc3339;
use crate::model::Memory;
use crate::services::RepoService;
use anyhow::{bail, Result};
use hulahoop_core::memory::{body_max, clean_body, normalize_tokens, ONBOARDING, ONBOARDING_FILE};
use hulahoop_core::runspec::MemoryNote;
use hulahoop_entity::memories::Column;
use hulahoop_entity::prelude::Memories;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, EntityTrait, Order, QueryFilter, QueryOrder, QuerySelect, SqliteTransactionMode,
    TransactionOptions, TransactionTrait,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

/// A body a person typed, cleaned and clipped by the rule of its kind.
pub(super) fn checked_body(kind: &str, text: &str) -> Result<String> {
    let text = clean_body(kind, text);
    if text.is_empty() {
        bail!("a memory needs a body");
    }
    Ok(text.chars().take(body_max(kind)).collect())
}

impl MemoryService<'_> {
    /// The repository's live onboarding note, the newest when a race left two.
    pub async fn onboarding(&self, repo_id: Uuid) -> Result<Option<Memory>> {
        joined()
            .filter(Column::Scope.eq("repository"))
            .filter(Column::ScopeRef.eq(repo_id.to_string()))
            .filter(Column::Kind.eq(ONBOARDING))
            .filter(live())
            .order_by_desc(Column::CreatedAt)
            .order_by(rowid(), Order::Desc)
            .into_model::<Row>()
            .one(&self.db.orm)
            .await?
            .map(Memory::try_from)
            .transpose()
    }

    /// Saves an onboarding note. One that says what the live one says is
    /// skipped; otherwise it is added and every older live one of the
    /// repository points at it, so the history stays.
    pub(super) async fn save_onboarding(&self, new: &NewMemory) -> Result<Saved> {
        // The write lock is taken before the read: a deferred transaction that
        // reads and then writes while another connection writes (two
        // repositories onboarded at once) fails at once with `database is
        // locked`, where `busy_timeout` would have waited.
        let tx = self
            .db
            .orm
            .begin_with_options(TransactionOptions {
                sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                ..Default::default()
            })
            .await?;
        let live: Vec<(Uuid, String)> = Memories::find()
            .select_only()
            .columns([Column::Id, Column::Body])
            .filter(Column::WorkspaceId.eq(new.workspace_id))
            .filter(Column::Scope.eq("repository"))
            .filter(Column::ScopeRef.eq(&new.scope_ref))
            .filter(Column::Kind.eq(ONBOARDING))
            .filter(live())
            .order_by_desc(Column::CreatedAt)
            .order_by(rowid(), Order::Desc)
            .into_tuple()
            .all(&tx)
            .await?;
        if let Some((_, body)) = live.first() {
            if normalize_tokens(body) == normalize_tokens(&new.body) {
                return Ok(Saved::Skipped);
            }
        }
        let id = Self::insert_in(&tx, new).await?;
        let now = now_rfc3339();
        for (old, _) in &live {
            Memories::update_many()
                .col_expr(Column::ReplacedBy, Expr::value(id))
                .col_expr(Column::UpdatedAt, Expr::value(now.as_str()))
                .filter(Column::Id.eq(*old))
                .exec(&tx)
                .await?;
        }
        tx.commit().await?;
        Ok(match live.first() {
            Some((old, _)) => Saved::Replaced { new: id, old: *old },
            None => Saved::Added(id),
        })
    }

    /// Deletes a repository's notes inside the caller's transaction.
    // sqlx: joins the transaction unlink_repo opens (tenancy.rs); moves when that opener does.
    pub async fn forget_repository_in(
        connection: &mut SqliteConnection,
        repo_id: Uuid,
    ) -> Result<()> {
        sqlx::query("delete from memories where scope = 'repository' and scope_ref = ?")
            .bind(repo_id.to_string())
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Refuses a repository note whose repository is not one of the workspace's.
    pub(super) async fn check_repository(&self, workspace_id: Uuid, scope_ref: &str) -> Result<()> {
        let workspace = match Uuid::parse_str(scope_ref) {
            Ok(id) => RepoService::new(self.db).workspace_of(id).await?,
            Err(_) => None,
        };
        if workspace != Some(workspace_id) {
            bail!("Repository not found");
        }
        Ok(())
    }

    /// Puts the repository's onboarding note first among a run's notes,
    /// whatever the index budget left, and counts it as used.
    pub(super) async fn give_onboarding(
        &self,
        repo_id: Option<Uuid>,
        index: &mut MemoryIndex,
    ) -> Result<()> {
        let Some(repo_id) = repo_id else {
            return Ok(());
        };
        let Some(note) = self.onboarding(repo_id).await? else {
            return Ok(());
        };
        index.notes.insert(
            0,
            MemoryNote {
                file: ONBOARDING_FILE.into(),
                body: format!(
                    "# {}\n\nrepository onboarding\n\n{}\n",
                    note.title, note.body
                ),
            },
        );
        index.used.push(note.id);
        index.onboarding = note.body;
        Ok(())
    }
}
