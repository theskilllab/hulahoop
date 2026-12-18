//! A person's notes: the private ones only they see, and a person's save,
//! which replaces a note rather than rewriting it so that Undo can bring the
//! old one back.

use super::rows::{joined, live, memories, Row};
use super::{MemoryService, NewMemory};
use crate::model::Memory;
use crate::services::ProjectService;
use anyhow::{bail, Result};
use hulahoop_core::memory::{
    fts_query, normalize_tokens, similarity, MEMORY_DEDUPE_MIN, ONBOARDING,
};
use hulahoop_entity::memories::Column;
use hulahoop_entity::prelude::Memories;
use sea_orm::sea_query::{Expr, SimpleExpr};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
    TransactionTrait,
};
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
        let rows = joined()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::PrivateTo.eq(user))
            .apply_if((!include_archived).then(live), |select, live| {
                select.filter(live)
            })
            .into_model::<Row>()
            .all(&self.db.orm)
            .await?;
        self.narrowed(workspace_id, memories(rows)?, words.as_deref())
            .await
    }

    /// Whether the note is another person's private note. A note that does
    /// not exist is not hidden: the caller's own lookup answers for it.
    pub async fn hidden_from(&self, id: Uuid, user: Uuid) -> Result<bool> {
        let owner: Option<Option<Uuid>> = Memories::find_by_id(id)
            .select_only()
            .column(Column::PrivateTo)
            .into_tuple()
            .one(&self.db.orm)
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
        let same_place: Option<Uuid> = Memories::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::Id.eq(old))
            .filter(in_place(new))
            .filter(live())
            .filter(
                Condition::any()
                    .add(Column::PrivateTo.is_null())
                    .add(Column::PrivateTo.eq(viewer)),
            )
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        if same_place.is_none() {
            bail!("replaces must name a live note in the same place: {old}");
        }
        Ok(())
    }

    /// The newest live note in the same place that nearly repeats `new`. A
    /// private note only ever twins the same person's private notes.
    async fn twin(&self, new: &NewMemory) -> Result<Option<Live>> {
        let live: Vec<(Uuid, String, String)> = Memories::find()
            .select_only()
            .columns([Column::Id, Column::Title, Column::Body])
            .filter(in_place(new))
            .filter(Column::Kind.ne(ONBOARDING))
            .filter(live())
            .order_by_desc(Column::UpdatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let both = format!("{} {}", new.title, new.body);
        let mut live = live
            .into_iter()
            .map(|(id, title, body)| Live { id, title, body });
        Ok(live.find(|note| {
            similarity(&note.title, &new.title) >= MEMORY_DEDUPE_MIN
                || similarity(&format!("{} {}", note.title, note.body), &both) >= MEMORY_DEDUPE_MIN
        }))
    }

    /// Inserts `new` and points `old` at it, in one transaction. The old
    /// note's `updated_at` is left alone, so deleting the new note brings the
    /// old one back exactly as it was.
    async fn replace(&self, new: &NewMemory, old: Uuid) -> Result<Remembered> {
        let tx = self.db.orm.begin().await?;
        let id = Self::insert_in(&tx, new).await?;
        Memories::update_many()
            .col_expr(Column::ReplacedBy, Expr::value(id))
            .filter(Column::Id.eq(old))
            .exec(&tx)
            .await?;
        tx.commit().await?;
        Ok(Remembered {
            id,
            outcome: Outcome::Replaced(old),
        })
    }
}

/// Notes in the same place as `new`: its workspace, scope and owner. A
/// shared note's place has no owner, so `private_to` is compared with `is`.
fn in_place(new: &NewMemory) -> Condition {
    let owner: SimpleExpr = match new.private_to {
        Some(id) => Column::PrivateTo.eq(id),
        None => Column::PrivateTo.is_null(),
    };
    Condition::all()
        .add(Column::WorkspaceId.eq(new.workspace_id))
        .add(Column::Scope.eq(&new.scope))
        .add(Column::ScopeRef.eq(&new.scope_ref))
        .add(owner)
}
