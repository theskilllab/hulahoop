//! Memory: the short notes agents and people save, which later runs are given.
//! Nothing waits for approval; the rules in `hulahoop_core::memory` (a cap per
//! run, near-duplicates, replaced decisions) keep the store small.

use crate::db::{now_rfc3339, Db};
use crate::model::{Issue, Memory, Run};
use crate::services::{AgentService, ProjectService};
use anyhow::{anyhow, bail, Result};
use hulahoop_core::memory::{
    fts_query, normalize_tokens, one_line, similarity, MemoryLine, KINDS, MEMORY_BODY_MAX,
    MEMORY_DEDUPE_MIN, MEMORY_TITLE_MAX, ONBOARDING, SCOPES,
};
use hulahoop_entity::memories::{ActiveModel, Column};
use hulahoop_entity::prelude::{Memories, WorkspaceMembers};
use hulahoop_entity::workspace_members;
use repository::checked_body;
use rows::{joined, live, memories, Row};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    QueryTrait,
};
use uuid::Uuid;

/// A memory to save, with whose it is and where it came from.
#[derive(Debug, Clone)]
pub struct NewMemory {
    pub workspace_id: Uuid,
    pub scope: String,
    /// The project id for `project`, the repository id for `repository`, the
    /// name for `agent` and `person`.
    pub scope_ref: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub source_issue_id: Option<Uuid>,
    pub source_run_id: Option<Uuid>,
    pub source_comment_id: Option<Uuid>,
    pub author: String,
    /// The one person who may see the note; `None` for a shared note.
    pub private_to: Option<Uuid>,
}

/// What saving did, so a caller can tell an added note from an updated one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Added(Uuid),
    Updated(Uuid),
    /// Nothing changed: the note already says this.
    Skipped,
    /// A newer decision took the place of the older one.
    Replaced {
        new: Uuid,
        old: Uuid,
    },
}

type Existing = (Uuid, String, String, String);

/// A title or body a person typed, held to the same limits as an agent's.
fn checked(text: &str, what: &str, max: usize) -> Result<String> {
    let text = one_line(text);
    if text.is_empty() {
        bail!("a memory needs a {what}");
    }
    Ok(text.chars().take(max).collect())
}

fn check_kind(kind: &str) -> Result<()> {
    if !KINDS.contains(&kind) {
        bail!("kind must be one of {}", KINDS.join(", "));
    }
    Ok(())
}

/// Every read and write of a memory. It holds the database; what it returns
/// is plain data.
pub struct MemoryService<'a> {
    db: &'a Db,
}

impl<'a> MemoryService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The workspace of a note, when the person is a member of it. `None`
    /// for a note that does not exist and for one in someone else's
    /// workspace alike.
    pub async fn workspace_for_member(&self, id: Uuid, user_id: Uuid) -> Result<Option<Uuid>> {
        let workspaces_of_member = Query::select()
            .column(workspace_members::Column::WorkspaceId)
            .from(WorkspaceMembers)
            .and_where(Expr::col(workspace_members::Column::UserId).eq(user_id))
            .to_owned();
        Ok(Memories::find()
            .select_only()
            .column(Column::WorkspaceId)
            .filter(Column::Id.eq(id))
            .filter(Column::WorkspaceId.in_subquery(workspaces_of_member))
            .filter(
                Condition::any()
                    .add(Column::PrivateTo.is_null())
                    .add(Column::PrivateTo.eq(user_id)),
            )
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// The workspace's live memories, newest change first. `scope` narrows to one
    /// scope and `query` to notes matching those words. Replaced and archived
    /// notes are left out unless `include_archived` is set. Private notes are
    /// never listed here; `list_for` adds the reader's own.
    pub async fn list(
        &self,
        workspace_id: Uuid,
        scope: Option<&str>,
        query: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<Memory>> {
        let words = query.and_then(fts_query);
        if query.is_some_and(|q| !q.trim().is_empty()) && words.is_none() {
            return Ok(Vec::new());
        }
        let rows = joined()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::PrivateTo.is_null())
            .apply_if(scope, |select, scope| {
                select.filter(Column::Scope.eq(scope))
            })
            .apply_if((!include_archived).then(live), |select, live| {
                select.filter(live)
            })
            .order_by_desc(Column::UpdatedAt)
            .into_model::<Row>()
            .all(&self.db.orm)
            .await?;
        self.narrowed(workspace_id, memories(rows)?, words.as_deref())
            .await
    }

    pub async fn get(&self, id: Uuid) -> Result<Memory> {
        joined()
            .filter(Column::Id.eq(id))
            .into_model::<Row>()
            .one(&self.db.orm)
            .await?
            .ok_or_else(|| anyhow!("Memory not found"))?
            .try_into()
    }

    /// A person writes a memory. It goes through the same near-duplicate and
    /// replace rules as an agent's, so the note returned may be an older one.
    pub async fn create(
        &self,
        workspace_id: Uuid,
        scope: &str,
        scope_ref: &str,
        kind: &str,
        title: &str,
        body: &str,
    ) -> Result<Memory> {
        if !SCOPES.contains(&scope) {
            bail!("scope must be one of {}", SCOPES.join(", "));
        }
        check_kind(kind)?;
        let scope_ref = scope_ref.trim();
        if scope == "workspace" && !scope_ref.is_empty() {
            bail!("a workspace memory belongs to no one in particular");
        }
        if scope != "workspace" && scope_ref.is_empty() {
            bail!("a {scope} memory needs to say whose it is");
        }
        if scope == "project" {
            let found = match Uuid::parse_str(scope_ref) {
                Ok(id) => ProjectService::new(self.db)
                    .find(id)
                    .await?
                    .filter(|project| project.workspace_id == workspace_id),
                Err(_) => None,
            };
            if found.is_none() {
                bail!("Project not found");
            }
        }
        if scope == "repository" {
            self.check_repository(workspace_id, scope_ref).await?;
        }
        let saved = self
            .save(&NewMemory {
                workspace_id,
                scope: scope.into(),
                scope_ref: scope_ref.into(),
                kind: kind.into(),
                title: checked(title, "title", MEMORY_TITLE_MAX)?,
                body: checked_body(kind, body)?,
                source_issue_id: None,
                source_run_id: None,
                source_comment_id: None,
                author: "human".into(),
                private_to: None,
            })
            .await?;
        match saved {
            Saved::Added(id) | Saved::Updated(id) | Saved::Replaced { new: id, .. } => {
                self.get(id).await
            }
            Saved::Skipped => bail!("a live decision already says this"),
        }
    }

    /// A person corrects a memory. Its source stays; the author becomes them.
    pub async fn edit(
        &self,
        id: Uuid,
        kind: Option<&str>,
        title: Option<&str>,
        body: Option<&str>,
    ) -> Result<Memory> {
        let old = self.get(id).await?;
        let kind = kind.unwrap_or(&old.kind);
        check_kind(kind)?;
        if (kind == ONBOARDING) != (old.kind == ONBOARDING) {
            bail!("an onboarding note stays one");
        }
        let title = checked(title.unwrap_or(&old.title), "title", MEMORY_TITLE_MAX)?;
        let body = checked_body(kind, body.unwrap_or(&old.body))?;
        Memories::update_many()
            .col_expr(Column::Kind, Expr::value(kind))
            .col_expr(Column::Title, Expr::value(title))
            .col_expr(Column::Body, Expr::value(body))
            .col_expr(Column::Author, Expr::value("human"))
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        self.get(id).await
    }

    /// Archive a memory, or bring an archived one back. Archived notes stay on
    /// record but leave the index.
    pub async fn archive(&self, id: Uuid, archived: bool) -> Result<Memory> {
        let at = archived.then(now_rfc3339);
        let done = Memories::update_many()
            .col_expr(Column::ArchivedAt, Expr::value(at))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        if done.rows_affected == 0 {
            bail!("Memory not found");
        }
        self.get(id).await
    }

    /// Forget a memory for good.
    pub async fn forget(&self, id: Uuid) -> Result<bool> {
        let done = Memories::delete_by_id(id).exec(&self.db.orm).await?;
        Ok(done.rows_affected > 0)
    }

    /// A person's answer to a blocked question becomes a `decision` for the
    /// task's project. A task with no project has nowhere to keep it.
    pub async fn remember_answer(
        &self,
        issue: &Issue,
        comment_id: Uuid,
        question: &str,
        answer: &str,
    ) -> Result<()> {
        let Some(project_id) = issue.project_id else {
            return Ok(());
        };
        self.save(&NewMemory {
            workspace_id: issue.workspace_id,
            scope: "project".into(),
            scope_ref: project_id.to_string(),
            kind: "decision".into(),
            title: clip(&one_line(question), MEMORY_TITLE_MAX),
            body: clip(&one_line(answer), MEMORY_BODY_MAX),
            source_issue_id: Some(issue.id),
            source_run_id: None,
            source_comment_id: Some(comment_id),
            author: "human".into(),
            private_to: None,
        })
        .await?;
        Ok(())
    }

    pub async fn from_line(&self, run: &Run, issue: &Issue, line: MemoryLine) -> Result<NewMemory> {
        let agent = AgentService::new(self.db).get(run.agent_id).await?.name;
        let (base, named) = match line.scope.split_once(':') {
            Some((base, name)) => (base, Some(name)),
            None => (line.scope.as_str(), None),
        };
        let scope_ref = match (base, named) {
            ("workspace", _) => String::new(),
            ("repository", _) => run
                .repo_id
                .map(|id| id.to_string())
                .ok_or_else(|| anyhow!("this run has no repository"))?,
            ("project", _) => issue
                .project_id
                .map(|id| id.to_string())
                .ok_or_else(|| anyhow!("the task belongs to no project"))?,
            ("agent", name) => name.map_or_else(|| agent.clone(), str::to_owned),
            (_, Some(name)) => name.to_owned(),
            _ => bail!("a person memory must say whose: `person:<name>`"),
        };
        Ok(NewMemory {
            workspace_id: issue.workspace_id,
            scope: base.into(),
            scope_ref,
            kind: line.kind,
            title: line.title,
            body: line.body,
            source_issue_id: Some(issue.id),
            source_run_id: Some(run.id),
            source_comment_id: None,
            author: agent,
            private_to: None,
        })
    }

    /// Saves one memory. A note that nearly repeats a live one in the same
    /// scope updates it; a changed `decision` on the same subject replaces it, and
    /// only another `decision` may do so. A repository's onboarding note is
    /// never matched against: it is replaced only by another onboarding note.
    pub async fn save(&self, new: &NewMemory) -> Result<Saved> {
        if new.kind == ONBOARDING {
            if new.scope != "repository" {
                bail!("only a repository has an onboarding note");
            }
            return self.save_onboarding(new).await;
        }
        let live: Vec<Existing> = Memories::find()
            .select_only()
            .columns([Column::Id, Column::Kind, Column::Title, Column::Body])
            .filter(Column::WorkspaceId.eq(new.workspace_id))
            .filter(Column::Scope.eq(&new.scope))
            .filter(Column::ScopeRef.eq(&new.scope_ref))
            .filter(Column::Kind.ne(ONBOARDING))
            .filter(live())
            .filter(Column::PrivateTo.is_null())
            .order_by_desc(Column::UpdatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let both = format!("{} {}", new.title, new.body);
        let twin = live.iter().find(|(_, _, title, body)| {
            similarity(title, &new.title) >= MEMORY_DEDUPE_MIN
                || similarity(&format!("{title} {body}"), &both) >= MEMORY_DEDUPE_MIN
        });
        match twin {
            None => Ok(Saved::Added(self.insert(new).await?)),
            Some((old, kind, _, body)) => {
                let changed = normalize_tokens(body) != normalize_tokens(&new.body);
                // A live decision is never rewritten by another kind of note.
                if kind == "decision" && new.kind != "decision" {
                    if !changed {
                        return Ok(Saved::Skipped);
                    }
                    return Ok(Saved::Added(self.insert(new).await?));
                }
                if changed && kind == "decision" {
                    let id = self.insert(new).await?;
                    Memories::update_many()
                        .col_expr(Column::ReplacedBy, Expr::value(id))
                        .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
                        .filter(Column::Id.eq(*old))
                        .exec(&self.db.orm)
                        .await?;
                    return Ok(Saved::Replaced { new: id, old: *old });
                }
                self.overwrite(*old, new).await?;
                Ok(Saved::Updated(*old))
            }
        }
    }

    async fn insert(&self, new: &NewMemory) -> Result<Uuid> {
        Self::insert_in(&self.db.orm, new).await
    }

    /// Inserts a note through the caller's connection or transaction.
    async fn insert_in<C: ConnectionTrait>(connection: &C, new: &NewMemory) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        Memories::insert(ActiveModel {
            id: Set(id),
            workspace_id: Set(new.workspace_id),
            scope: Set(new.scope.clone()),
            scope_ref: Set(new.scope_ref.clone()),
            kind: Set(new.kind.clone()),
            title: Set(new.title.clone()),
            body: Set(new.body.clone()),
            source_issue_id: Set(new.source_issue_id),
            source_run_id: Set(new.source_run_id),
            source_comment_id: Set(new.source_comment_id),
            author: Set(new.author.clone()),
            created_at: Set(now.clone()),
            updated_at: Set(now),
            private_to: Set(new.private_to),
            last_used_at: NotSet,
            use_count: NotSet,
            replaced_by: NotSet,
            archived_at: NotSet,
        })
        .exec_without_returning(connection)
        .await?;
        Ok(id)
    }

    async fn overwrite(&self, id: Uuid, new: &NewMemory) -> Result<()> {
        Memories::update_many()
            .col_expr(Column::Kind, Expr::value(new.kind.as_str()))
            .col_expr(Column::Title, Expr::value(new.title.as_str()))
            .col_expr(Column::Body, Expr::value(new.body.as_str()))
            .col_expr(Column::SourceIssueId, Expr::value(new.source_issue_id))
            .col_expr(Column::SourceRunId, Expr::value(new.source_run_id))
            .col_expr(Column::SourceCommentId, Expr::value(new.source_comment_id))
            .col_expr(Column::Author, Expr::value(new.author.as_str()))
            .col_expr(Column::UpdatedAt, Expr::value(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// `text` cut to `max` characters.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

mod index;
mod lumi;
mod private;
mod repository;
mod rows;
mod search;

pub use index::MemoryIndex;
pub use lumi::LumiNote;
pub use private::{Outcome, Remembered};

#[cfg(test)]
mod tests;
