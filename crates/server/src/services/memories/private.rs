//! A person's notes: the private ones only they see, and a person's save,
//! which replaces a note rather than rewriting it so that Undo can bring the
//! old one back.

use super::{MemoryService, NewMemory, SELECT};
use crate::model::Memory;
use crate::services::ProjectService;
use anyhow::{bail, Result};
use hulahoop_core::memory::{
    fts_query, normalize_tokens, similarity, MEMORY_DEDUPE_MIN, ONBOARDING,
};
use sqlx::AssertSqlSafe;
use std::cmp::Reverse;
use uuid::Uuid;

/// What a person's save did to the note it returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Added,
    /// The new note took the place of this one, which stays on record.
    Replaced(Uuid),
    /// A live note already says this; nothing was written.
    AlreadySaved,
}

/// The note a person's save leaves live, and how it got there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remembered {
    pub id: Uuid,
    pub outcome: Outcome,
}

/// A live note that a new one may take the place of.
#[derive(sqlx::FromRow)]
struct Live {
    id: Uuid,
    title: String,
    body: String,
}

impl MemoryService<'_> {
    /// `list`, plus `user`'s own private notes when `scope` is none or
    /// `person`, newest change first. Nobody else's private note is ever in it.
    pub async fn list_for(
        &self,
        workspace_id: Uuid,
        user: Uuid,
        scope: Option<&str>,
        query: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<Memory>> {
        let mut notes = self
            .list(workspace_id, scope, query, include_archived)
            .await?;
        if scope.is_none_or(|scope| scope == "person") {
            notes.extend(
                self.own_private(workspace_id, user, query, include_archived)
                    .await?,
            );
            notes.sort_by_key(|note| Reverse(note.updated_at));
        }
        Ok(notes)
    }

    async fn own_private(
        &self,
        workspace_id: Uuid,
        user: Uuid,
        query: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<Memory>> {
        let words = query.and_then(fts_query);
        if query.is_some_and(|q| !q.trim().is_empty()) && words.is_none() {
            return Ok(Vec::new());
        }
        let mut sql = format!("{SELECT} where m.workspace_id = ? and m.private_to = ?");
        if words.is_some() {
            sql.push_str(
                " and m.rowid in (select rowid from memories_fts where memories_fts match ?)",
            );
        }
        if !include_archived {
            sql.push_str(" and m.replaced_by is null and m.archived_at is null");
        }
        let mut rows = sqlx::query_as::<_, Memory>(AssertSqlSafe(sql))
            .bind(workspace_id)
            .bind(user);
        if let Some(words) = words {
            rows = rows.bind(words);
        }
        Ok(rows.fetch_all(&self.db.pool).await?)
    }

    /// Whether the note is another person's private note. A note that does
    /// not exist is not hidden: the caller's own lookup answers for it.
    pub async fn hidden_from(&self, id: Uuid, user: Uuid) -> Result<bool> {
        let owner: Option<Option<Uuid>> =
            sqlx::query_scalar("select private_to from memories where id = ?")
                .bind(id)
                .fetch_optional(&self.db.pool)
                .await?;
        Ok(owner.flatten().is_some_and(|owner| owner != user))
    }

    /// The `scope_ref` and `private_to` of a note `user` saves in `scope`. A
    /// project or repository must be given and be in the workspace.
    pub async fn scope_ref_for(
        &self,
        workspace_id: Uuid,
        user: Uuid,
        scope: &str,
        project: Option<Uuid>,
        repository: Option<Uuid>,
    ) -> Result<(String, Option<Uuid>)> {
        match scope {
            "person" => Ok((user.to_string(), Some(user))),
            "workspace" => Ok((String::new(), None)),
            "project" => {
                let Some(project) = project else {
                    bail!("a project note needs project");
                };
                let found = ProjectService::new(self.db).find(project).await?;
                if found.is_none_or(|found| found.workspace_id != workspace_id) {
                    bail!("Project not found");
                }
                Ok((project.to_string(), None))
            }
            "repository" => {
                let Some(repository) = repository else {
                    bail!("a repository note needs repository");
                };
                let scope_ref = repository.to_string();
                self.check_repository(workspace_id, &scope_ref).await?;
                Ok((scope_ref, None))
            }
            other => bail!("a person saves no {other} note"),
        }
    }

    /// A person's save. It never rewrites a note: the note named in
    /// `replaces`, or a near-duplicate with a changed body, is replaced; a
    /// near-duplicate saying the same is left as it is. `viewer` must be able
    /// to see the note it replaces. The text is the caller's to check.
    pub async fn remember(
        &self,
        new: &NewMemory,
        replaces: Option<Uuid>,
        viewer: Uuid,
    ) -> Result<Remembered> {
        if new.kind == ONBOARDING {
            bail!("a person saves no onboarding note");
        }
        if let Some(old) = replaces {
            self.check_replaceable(new, old, viewer).await?;
            return self.replace(new, old).await;
        }
        let Some(twin) = self.twin(new).await? else {
            let id = self.insert(new).await?;
            return Ok(Remembered {
                id,
                outcome: Outcome::Added,
            });
        };
        if normalize_tokens(&twin.body) == normalize_tokens(&new.body) {
            return Ok(Remembered {
                id: twin.id,
                outcome: Outcome::AlreadySaved,
            });
        }
        self.replace(new, twin.id).await
    }

    async fn check_replaceable(&self, new: &NewMemory, old: Uuid, viewer: Uuid) -> Result<()> {
        let same_place: Option<Uuid> = sqlx::query_scalar(
            "select id from memories
             where id = ? and workspace_id = ? and scope = ? and scope_ref = ?
               and private_to is ? and replaced_by is null and archived_at is null
               and (private_to is null or private_to = ?)",
        )
        .bind(old)
        .bind(new.workspace_id)
        .bind(&new.scope)
        .bind(&new.scope_ref)
        .bind(new.private_to)
        .bind(viewer)
        .fetch_optional(&self.db.pool)
        .await?;
        if same_place.is_none() {
            bail!("replaces must name a live note in the same place: {old}");
        }
        Ok(())
    }

    /// The newest live note in the same place that nearly repeats `new`. A
    /// private note only ever twins the same person's private notes.
    async fn twin(&self, new: &NewMemory) -> Result<Option<Live>> {
        let live: Vec<Live> = sqlx::query_as(
            "select id, title, body from memories
             where workspace_id = ? and scope = ? and scope_ref = ? and private_to is ?
               and kind <> 'onboarding' and replaced_by is null and archived_at is null
             order by updated_at desc",
        )
        .bind(new.workspace_id)
        .bind(&new.scope)
        .bind(&new.scope_ref)
        .bind(new.private_to)
        .fetch_all(&self.db.pool)
        .await?;
        let both = format!("{} {}", new.title, new.body);
        Ok(live.into_iter().find(|note| {
            similarity(&note.title, &new.title) >= MEMORY_DEDUPE_MIN
                || similarity(&format!("{} {}", note.title, note.body), &both) >= MEMORY_DEDUPE_MIN
        }))
    }

    /// Inserts `new` and points `old` at it, in one transaction. The old
    /// note's `updated_at` is left alone, so deleting the new note brings the
    /// old one back exactly as it was.
    async fn replace(&self, new: &NewMemory, old: Uuid) -> Result<Remembered> {
        let mut tx = self.db.pool.begin().await?;
        let id = Self::insert_in(&mut tx, new).await?;
        sqlx::query("update memories set replaced_by = ? where id = ?")
            .bind(id)
            .bind(old)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Remembered {
            id,
            outcome: Outcome::Replaced(old),
        })
    }
}
