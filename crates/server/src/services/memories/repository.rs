//! Notes that belong to one repository, and its onboarding note: how to work
//! there, given whole to every run in the repository.

use super::{MemoryIndex, MemoryService, NewMemory, Saved, SELECT};
use crate::db::now_rfc3339;
use crate::model::Memory;
use crate::services::RepoService;
use anyhow::{bail, Result};
use hulahoop_core::memory::{body_max, clean_body, normalize_tokens, ONBOARDING_FILE};
use hulahoop_core::runspec::MemoryNote;
use sqlx::{AssertSqlSafe, SqliteConnection};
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
        Ok(sqlx::query_as::<_, Memory>(AssertSqlSafe(format!(
            "{SELECT} where m.scope = 'repository' and m.scope_ref = ? and m.kind = 'onboarding'
               and m.replaced_by is null and m.archived_at is null
             order by m.created_at desc, m.rowid desc limit 1"
        )))
        .bind(repo_id.to_string())
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// Saves an onboarding note. One that says what the live one says is
    /// skipped; otherwise it is added and every older live one of the
    /// repository points at it, so the history stays.
    pub(super) async fn save_onboarding(&self, new: &NewMemory) -> Result<Saved> {
        // The write lock is taken before the read: a deferred transaction that
        // reads and then writes while another connection writes (two
        // repositories onboarded at once) fails at once with `database is
        // locked`, where `busy_timeout` would have waited.
        let mut tx = self.db.pool.begin_with("BEGIN IMMEDIATE").await?;
        let live: Vec<(Uuid, String)> = sqlx::query_as(
            "select id, body from memories
             where workspace_id = ? and scope = 'repository' and scope_ref = ?
               and kind = 'onboarding' and replaced_by is null and archived_at is null
             order by created_at desc, rowid desc",
        )
        .bind(new.workspace_id)
        .bind(&new.scope_ref)
        .fetch_all(&mut *tx)
        .await?;
        if let Some((_, body)) = live.first() {
            if normalize_tokens(body) == normalize_tokens(&new.body) {
                return Ok(Saved::Skipped);
            }
        }
        let id = Self::insert_in(&mut tx, new).await?;
        let now = now_rfc3339();
        for (old, _) in &live {
            sqlx::query("update memories set replaced_by = ?, updated_at = ? where id = ?")
                .bind(id)
                .bind(&now)
                .bind(old)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(match live.first() {
            Some((old, _)) => Saved::Replaced { new: id, old: *old },
            None => Saved::Added(id),
        })
    }

    /// Deletes a repository's notes inside the caller's transaction.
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
