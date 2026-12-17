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
use repository::checked_body;
use sqlx::{AssertSqlSafe, SqliteConnection};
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

const SELECT: &str = "select m.id, m.workspace_id, m.scope, m.scope_ref, m.kind, m.title, m.body,
        m.source_issue_id, i.issue_key as source_issue_key, m.source_run_id, m.author,
        m.created_at, m.updated_at, m.last_used_at, m.use_count, m.replaced_by, m.archived_at,
        m.private_to
    from memories m left join issues i on i.id = m.source_issue_id";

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
        Ok(sqlx::query_scalar(
            "select workspace_id from memories where id = ?
                and workspace_id in (select workspace_id from workspace_members where user_id = ?)
                and (private_to is null or private_to = ?)",
        )
        .bind(id)
        .bind(user_id)
        .bind(user_id)
        .fetch_optional(&self.db.pool)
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
        let mut sql = format!("{SELECT} where m.workspace_id = ? and m.private_to is null");
        if scope.is_some() {
            sql.push_str(" and m.scope = ?");
        }
        if words.is_some() {
            sql.push_str(
                " and m.rowid in (select rowid from memories_fts where memories_fts match ?)",
            );
        }
        if !include_archived {
            sql.push_str(" and m.replaced_by is null and m.archived_at is null");
        }
        sql.push_str(" order by m.updated_at desc");
        let mut rows = sqlx::query_as::<_, Memory>(AssertSqlSafe(sql)).bind(workspace_id);
        if let Some(scope) = scope {
            rows = rows.bind(scope);
        }
        if let Some(words) = words {
            rows = rows.bind(words);
        }
        Ok(rows.fetch_all(&self.db.pool).await?)
    }

    pub async fn get(&self, id: Uuid) -> Result<Memory> {
        sqlx::query_as::<_, Memory>(AssertSqlSafe(format!("{SELECT} where m.id = ?")))
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("Memory not found"))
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
        sqlx::query(
            "update memories set kind = ?, title = ?, body = ?, author = 'human', updated_at = ?
             where id = ?",
        )
        .bind(kind)
        .bind(title)
        .bind(body)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        self.get(id).await
    }

    /// Archive a memory, or bring an archived one back. Archived notes stay on
    /// record but leave the index.
    pub async fn archive(&self, id: Uuid, archived: bool) -> Result<Memory> {
        let at = archived.then(now_rfc3339);
        let done = sqlx::query("update memories set archived_at = ? where id = ?")
            .bind(at)
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        if done.rows_affected() == 0 {
            bail!("Memory not found");
        }
        self.get(id).await
    }

    /// Forget a memory for good.
    pub async fn forget(&self, id: Uuid) -> Result<bool> {
        let done = sqlx::query("delete from memories where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(done.rows_affected() > 0)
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
        let live: Vec<Existing> = sqlx::query_as(
            "select id, kind, title, body from memories
             where workspace_id = ? and scope = ? and scope_ref = ? and kind <> 'onboarding'
               and replaced_by is null and archived_at is null and private_to is null
             order by updated_at desc",
        )
        .bind(new.workspace_id)
        .bind(&new.scope)
        .bind(&new.scope_ref)
        .fetch_all(&self.db.pool)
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
                    sqlx::query("update memories set replaced_by = ?, updated_at = ? where id = ?")
                        .bind(id)
                        .bind(now_rfc3339())
                        .bind(old)
                        .execute(&self.db.pool)
                        .await?;
                    return Ok(Saved::Replaced { new: id, old: *old });
                }
                self.overwrite(*old, new).await?;
                Ok(Saved::Updated(*old))
            }
        }
    }

    async fn insert(&self, new: &NewMemory) -> Result<Uuid> {
        let mut connection = self.db.pool.acquire().await?;
        Self::insert_in(&mut connection, new).await
    }

    /// Inserts a note inside the caller's connection or transaction.
    async fn insert_in(connection: &mut SqliteConnection, new: &NewMemory) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let now = now_rfc3339();
        sqlx::query(
            "insert into memories (id, workspace_id, scope, scope_ref, kind, title, body,
                source_issue_id, source_run_id, source_comment_id, author, created_at, updated_at,
                private_to)
             values (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(id)
        .bind(new.workspace_id)
        .bind(&new.scope)
        .bind(&new.scope_ref)
        .bind(&new.kind)
        .bind(&new.title)
        .bind(&new.body)
        .bind(new.source_issue_id)
        .bind(new.source_run_id)
        .bind(new.source_comment_id)
        .bind(&new.author)
        .bind(&now)
        .bind(&now)
        .bind(new.private_to)
        .execute(&mut *connection)
        .await?;
        Ok(id)
    }

    async fn overwrite(&self, id: Uuid, new: &NewMemory) -> Result<()> {
        sqlx::query(
            "update memories set kind = ?, title = ?, body = ?, source_issue_id = ?,
                source_run_id = ?, source_comment_id = ?, author = ?, updated_at = ?
             where id = ?",
        )
        .bind(&new.kind)
        .bind(&new.title)
        .bind(&new.body)
        .bind(new.source_issue_id)
        .bind(new.source_run_id)
        .bind(new.source_comment_id)
        .bind(&new.author)
        .bind(now_rfc3339())
        .bind(id)
        .execute(&self.db.pool)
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

pub use index::MemoryIndex;
pub use lumi::LumiNote;
pub use private::{Outcome, Remembered};

#[cfg(test)]
mod tests;
