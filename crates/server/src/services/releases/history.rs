//! A repository's base line and tags as the last fetch reported them.

use crate::db::Db;
use anyhow::Result;
use hulahoop_entity::prelude::{RepoCommits, RepoTags};
use hulahoop_entity::{repo_commits, repo_tags};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use uuid::Uuid;

/// Rows per insert, well under SQLite's limit on bound parameters.
const BATCH: usize = 500;

/// One tag as the runner reports it, peeled to its commit.
#[derive(Debug, Clone)]
pub struct RecordedTag {
    pub name: String,
    pub revision: String,
    pub tagged_at: Option<String>,
}

/// Every write of a repository's recorded history.
pub struct ReleaseHistoryService<'a> {
    db: &'a Db,
}

impl<'a> ReleaseHistoryService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The newest stored line commit and its position.
    pub async fn head(&self, repo_id: Uuid) -> Result<Option<(String, i64)>> {
        Ok(RepoCommits::find()
            .select_only()
            .column(repo_commits::Column::Revision)
            .column(repo_commits::Column::Position)
            .filter(repo_commits::Column::RepoId.eq(repo_id))
            .order_by_desc(repo_commits::Column::Position)
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Whether the stored line holds `revision`.
    pub async fn holds(&self, repo_id: Uuid, revision: &str) -> Result<bool> {
        let found = RepoCommits::find()
            .select_only()
            .column(repo_commits::Column::Position)
            .filter(repo_commits::Column::RepoId.eq(repo_id))
            .filter(repo_commits::Column::Revision.eq(revision))
            .into_tuple::<i64>()
            .one(&self.db.orm)
            .await?;
        Ok(found.is_some())
    }

    /// Whether the repository has a tag named `name`, a release or not.
    pub async fn has_tag(&self, repo_id: Uuid, name: &str) -> Result<bool> {
        let found = RepoTags::find()
            .select_only()
            .column(repo_tags::Column::Name)
            .filter(repo_tags::Column::RepoId.eq(repo_id))
            .filter(repo_tags::Column::Name.eq(name))
            .into_tuple::<String>()
            .one(&self.db.orm)
            .await?;
        Ok(found.is_some())
    }

    /// Store the line from position `from` on (1 replaces the whole line)
    /// and replace the tags. An append that does not follow the stored head
    /// came from a fetch that started before another one finished; its
    /// commits are skipped and the next fetch repairs the line.
    pub async fn record(
        &self,
        repo_id: Uuid,
        from: i64,
        commits: &[String],
        tags: &[RecordedTag],
    ) -> Result<()> {
        let tx = self.db.orm.begin().await?;
        let stored: Option<Option<i64>> = RepoCommits::find()
            .select_only()
            .expr(Func::max(Expr::col(repo_commits::Column::Position)))
            .filter(repo_commits::Column::RepoId.eq(repo_id))
            .into_tuple()
            .one(&tx)
            .await?;
        if from <= 1 || stored.flatten() == Some(from - 1) {
            replace_line(&tx, repo_id, from.max(1), commits).await?;
        }
        replace_tags(&tx, repo_id, tags).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forget the repository's line and tags, for a repository that now
    /// points somewhere else.
    pub async fn clear(&self, repo_id: Uuid) -> Result<()> {
        let tx = self.db.orm.begin().await?;
        RepoCommits::delete_many()
            .filter(repo_commits::Column::RepoId.eq(repo_id))
            .exec(&tx)
            .await?;
        RepoTags::delete_many()
            .filter(repo_tags::Column::RepoId.eq(repo_id))
            .exec(&tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn replace_line<C: ConnectionTrait>(
    conn: &C,
    repo_id: Uuid,
    from: i64,
    commits: &[String],
) -> Result<()> {
    RepoCommits::delete_many()
        .filter(repo_commits::Column::RepoId.eq(repo_id))
        .filter(repo_commits::Column::Position.gte(from))
        .exec(conn)
        .await?;
    let numbered: Vec<(i64, &String)> = (from..).zip(commits).collect();
    for batch in numbered.chunks(BATCH) {
        let rows = batch
            .iter()
            .map(|(position, revision)| repo_commits::ActiveModel {
                repo_id: Set(repo_id),
                position: Set(*position),
                revision: Set(revision.to_string()),
            });
        RepoCommits::insert_many(rows)
            .exec_without_returning(conn)
            .await?;
    }
    Ok(())
}

async fn replace_tags<C: ConnectionTrait>(
    conn: &C,
    repo_id: Uuid,
    tags: &[RecordedTag],
) -> Result<()> {
    RepoTags::delete_many()
        .filter(repo_tags::Column::RepoId.eq(repo_id))
        .exec(conn)
        .await?;
    for batch in tags.chunks(BATCH) {
        let rows = batch.iter().map(|tag| repo_tags::ActiveModel {
            repo_id: Set(repo_id),
            name: Set(tag.name.clone()),
            revision: Set(tag.revision.clone()),
            tagged_at: Set(tag.tagged_at.clone()),
        });
        RepoTags::insert_many(rows)
            .exec_without_returning(conn)
            .await?;
    }
    Ok(())
}
