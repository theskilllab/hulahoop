//! Releases made in Hulahoop, as stored: the row and the tasks a person left
//! out of its notes. What a release holds is derived elsewhere, from the
//! repository's stored base line.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, Utc};
use sqlx::{AssertSqlSafe, Error, SqliteConnection};
use uuid::Uuid;

/// One stored release. It is a draft while `published_at` is `None`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Release {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub milestone_id: Uuid,
    pub repo_id: Uuid,
    pub version: String,
    pub name: Option<String>,
    /// What was typed: a branch or a commit.
    pub target: String,
    /// The commit the target meant when it was last saved.
    pub target_commit: String,
    /// `None` until a person edits the notes.
    pub notes: Option<String>,
    pub prerelease: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub publish_started_at: Option<DateTime<Utc>>,
    pub publish_error: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub published_by: Option<Uuid>,
    pub github_release_id: Option<i64>,
    pub github_url: Option<String>,
}

impl Release {
    /// Whether the release is still a draft.
    pub fn is_draft(&self) -> bool {
        self.published_at.is_none()
    }
}

/// What GitHub made when a release was published, and the notes it was sent.
#[derive(Debug, Clone)]
pub struct Published {
    pub at: DateTime<Utc>,
    pub by: Uuid,
    pub github_id: i64,
    pub url: String,
    pub notes: String,
}

/// Why a write was not made.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Done,
    /// Another row of the repository has the version.
    VersionTaken,
}

/// Every read and write of a stored release.
pub struct ReleaseDraftService<'a> {
    db: &'a Db,
}

impl<'a> ReleaseDraftService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One release by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Release>> {
        Ok(sqlx::query_as("select * from releases where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?)
    }

    /// A milestone's releases, newest first.
    pub async fn of_milestone(&self, milestone_id: Uuid) -> Result<Vec<Release>> {
        self.listed("milestone_id", milestone_id).await
    }

    /// A repository's releases, newest first.
    pub async fn of_repo(&self, repo_id: Uuid) -> Result<Vec<Release>> {
        self.listed("repo_id", repo_id).await
    }

    async fn listed(&self, column: &str, id: Uuid) -> Result<Vec<Release>> {
        let query =
            format!("select * from releases where {column} = ? order by created_at desc, id desc");
        Ok(sqlx::query_as(AssertSqlSafe(query))
            .bind(id)
            .fetch_all(&self.db.pool)
            .await?)
    }

    /// Whether a row of the repository other than `except` has `version`.
    pub async fn version_taken(
        &self,
        repo_id: Uuid,
        version: &str,
        except: Option<Uuid>,
    ) -> Result<bool> {
        let found: Option<Uuid> = sqlx::query_scalar(
            "select id from releases where repo_id = ? and version = ? and id is not ? limit 1",
        )
        .bind(repo_id)
        .bind(version)
        .bind(except)
        .fetch_optional(&self.db.pool)
        .await?;
        Ok(found.is_some())
    }

    /// The tasks left out of the release's notes.
    pub async fn left_out(&self, id: Uuid) -> Result<Vec<Uuid>> {
        Ok(
            sqlx::query_scalar("select issue_id from release_left_out where release_id = ?")
                .bind(id)
                .fetch_all(&self.db.pool)
                .await?,
        )
    }

    /// Store a new release and its marks.
    pub async fn insert(&self, release: &Release, left_out: &[Uuid]) -> Result<Saved> {
        let mut tx = self.db.pool.begin().await?;
        let inserted = sqlx::query(
            "insert into releases (id, workspace_id, milestone_id, repo_id, version, name, target, target_commit, notes, prerelease, created_by, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(release.id)
        .bind(release.workspace_id)
        .bind(release.milestone_id)
        .bind(release.repo_id)
        .bind(&release.version)
        .bind(&release.name)
        .bind(&release.target)
        .bind(&release.target_commit)
        .bind(&release.notes)
        .bind(release.prerelease)
        .bind(release.created_by)
        .bind(release.created_at)
        .bind(release.updated_at)
        .execute(&mut *tx)
        .await;
        if is_version_clash(&inserted) {
            return Ok(Saved::VersionTaken);
        }
        inserted?;
        replace_left_out(&mut tx, release.id, left_out).await?;
        tx.commit().await?;
        Ok(Saved::Done)
    }

    /// Store a draft's editable fields, and its marks when `left_out` is
    /// given.
    pub async fn update(&self, release: &Release, left_out: Option<&[Uuid]>) -> Result<Saved> {
        let mut tx = self.db.pool.begin().await?;
        let updated = sqlx::query(
            "update releases set version = ?, name = ?, target = ?, target_commit = ?, notes = ?, prerelease = ?, updated_at = ?
             where id = ?",
        )
        .bind(&release.version)
        .bind(&release.name)
        .bind(&release.target)
        .bind(&release.target_commit)
        .bind(&release.notes)
        .bind(release.prerelease)
        .bind(release.updated_at)
        .bind(release.id)
        .execute(&mut *tx)
        .await;
        if is_version_clash(&updated) {
            return Ok(Saved::VersionTaken);
        }
        updated?;
        if let Some(left_out) = left_out {
            replace_left_out(&mut tx, release.id, left_out).await?;
        }
        tx.commit().await?;
        Ok(Saved::Done)
    }

    /// The try ended with nothing made, or nothing asked. `clear_started` is
    /// true only when GitHub refused or the tag is someone else's.
    pub async fn publish_failed(&self, id: Uuid, error: &str, clear_started: bool) -> Result<()> {
        sqlx::query(
            "update releases set publish_error = ?,
             publish_started_at = case when ? then null else publish_started_at end,
             updated_at = ?
             where id = ?",
        )
        .bind(error)
        .bind(clear_started)
        .bind(Utc::now())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Written before GitHub is asked: sets publish_started_at, clears publish_error.
    pub async fn publish_started(&self, id: Uuid, at: DateTime<Utc>) -> Result<()> {
        sqlx::query(
            "update releases set publish_started_at = ?, publish_error = null, updated_at = ?
             where id = ?",
        )
        .bind(at)
        .bind(Utc::now())
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// GitHub made it. One update: published_at, published_by, github_release_id,
    /// github_url, notes; clears publish_started_at and publish_error.
    pub async fn published(&self, id: Uuid, page: &Published) -> Result<()> {
        sqlx::query(
            "update releases set published_at = ?, published_by = ?, github_release_id = ?,
             github_url = ?, notes = ?, publish_started_at = null, publish_error = null,
             updated_at = ?
             where id = ?",
        )
        .bind(page.at)
        .bind(page.by)
        .bind(page.github_id)
        .bind(&page.url)
        .bind(&page.notes)
        .bind(page.at)
        .bind(id)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Remove a release and its marks.
    pub async fn delete(&self, id: Uuid) -> Result<()> {
        sqlx::query("delete from releases where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }
}

fn is_version_clash<T>(result: &Result<T, Error>) -> bool {
    matches!(result, Err(Error::Database(error)) if error.is_unique_violation())
}

async fn replace_left_out(conn: &mut SqliteConnection, id: Uuid, left_out: &[Uuid]) -> Result<()> {
    sqlx::query("delete from release_left_out where release_id = ?")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    for issue in left_out {
        sqlx::query("insert or ignore into release_left_out (release_id, issue_id) values (?, ?)")
            .bind(id)
            .bind(issue)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}
