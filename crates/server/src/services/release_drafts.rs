//! Releases made in Hulahoop, as stored: the row and the tasks a person left
//! out of its notes. What a release holds is derived elsewhere, from the
//! repository's stored base line.

use crate::db::Db;
use anyhow::Result;
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::{ReleaseLeftOut, Releases};
use hulahoop_entity::release_left_out;
use hulahoop_entity::releases::{ActiveModel, Column};
use sea_orm::sea_query::{Expr, OnConflict, SimpleExpr};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, SqlErr,
    TransactionTrait,
};
use uuid::Uuid;

/// One stored release. It is a draft while `published_at` is `None`.
#[derive(Debug, Clone)]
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
        Releases::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Release::try_from)
            .transpose()
    }

    /// A milestone's releases, newest first.
    pub async fn of_milestone(&self, milestone_id: Uuid) -> Result<Vec<Release>> {
        self.listed(Column::MilestoneId.eq(milestone_id)).await
    }

    /// A repository's releases, newest first.
    pub async fn of_repo(&self, repo_id: Uuid) -> Result<Vec<Release>> {
        self.listed(Column::RepoId.eq(repo_id)).await
    }

    async fn listed(&self, filter: SimpleExpr) -> Result<Vec<Release>> {
        let rows = Releases::find()
            .filter(filter)
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Release::try_from).collect()
    }

    /// Whether a row of the repository other than `except` has `version`.
    pub async fn version_taken(
        &self,
        repo_id: Uuid,
        version: &str,
        except: Option<Uuid>,
    ) -> Result<bool> {
        let mut query = Releases::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::RepoId.eq(repo_id))
            .filter(Column::Version.eq(version));
        if let Some(except) = except {
            query = query.filter(Column::Id.ne(except));
        }
        let found = query.into_tuple::<Uuid>().one(&self.db.orm).await?;
        Ok(found.is_some())
    }

    /// The tasks left out of the release's notes.
    pub async fn left_out(&self, id: Uuid) -> Result<Vec<Uuid>> {
        Ok(ReleaseLeftOut::find()
            .select_only()
            .column(release_left_out::Column::IssueId)
            .filter(release_left_out::Column::ReleaseId.eq(id))
            .into_tuple::<Uuid>()
            .all(&self.db.orm)
            .await?)
    }

    /// Store a new release and its marks.
    pub async fn insert(&self, release: &Release, left_out: &[Uuid]) -> Result<Saved> {
        let tx = self.db.orm.begin().await?;
        let inserted = Releases::insert(new_row(release))
            .exec_without_returning(&tx)
            .await;
        if is_version_clash(&inserted) {
            return Ok(Saved::VersionTaken);
        }
        inserted?;
        replace_left_out(&tx, release.id, left_out).await?;
        tx.commit().await?;
        Ok(Saved::Done)
    }

    /// Store a draft's editable fields, and its marks when `left_out` is
    /// given.
    pub async fn update(&self, release: &Release, left_out: Option<&[Uuid]>) -> Result<Saved> {
        let tx = self.db.orm.begin().await?;
        let updated = Releases::update_many()
            .col_expr(Column::Version, Expr::val(release.version.as_str()))
            .col_expr(Column::Name, Expr::val(release.name.clone()))
            .col_expr(Column::Target, Expr::val(release.target.as_str()))
            .col_expr(
                Column::TargetCommit,
                Expr::val(release.target_commit.as_str()),
            )
            .col_expr(Column::Notes, Expr::val(release.notes.clone()))
            .col_expr(Column::Prerelease, Expr::val(i64::from(release.prerelease)))
            .col_expr(
                Column::UpdatedAt,
                Expr::val(release.updated_at.to_rfc3339()),
            )
            .filter(Column::Id.eq(release.id))
            .exec(&tx)
            .await;
        if is_version_clash(&updated) {
            return Ok(Saved::VersionTaken);
        }
        updated?;
        if let Some(left_out) = left_out {
            replace_left_out(&tx, release.id, left_out).await?;
        }
        tx.commit().await?;
        Ok(Saved::Done)
    }

    /// The try ended with nothing made, or nothing asked. `clear_started` is
    /// true only when GitHub refused or the tag is someone else's.
    pub async fn publish_failed(&self, id: Uuid, error: &str, clear_started: bool) -> Result<()> {
        let mut update = Releases::update_many()
            .col_expr(Column::PublishError, Expr::val(error))
            .col_expr(Column::UpdatedAt, Expr::val(Utc::now().to_rfc3339()));
        if clear_started {
            update = update.col_expr(Column::PublishStartedAt, Expr::val(None::<String>));
        }
        update.filter(Column::Id.eq(id)).exec(&self.db.orm).await?;
        Ok(())
    }

    /// Written before GitHub is asked: sets publish_started_at, clears publish_error.
    pub async fn publish_started(&self, id: Uuid, at: DateTime<Utc>) -> Result<()> {
        Releases::update_many()
            .col_expr(Column::PublishStartedAt, Expr::val(at.to_rfc3339()))
            .col_expr(Column::PublishError, Expr::val(None::<String>))
            .col_expr(Column::UpdatedAt, Expr::val(Utc::now().to_rfc3339()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// GitHub made it. One update: published_at, published_by, github_release_id,
    /// github_url, notes; clears publish_started_at and publish_error.
    pub async fn published(&self, id: Uuid, page: &Published) -> Result<()> {
        let at = page.at.to_rfc3339();
        Releases::update_many()
            .col_expr(Column::PublishedAt, Expr::val(at.as_str()))
            .col_expr(Column::PublishedBy, Expr::val(page.by))
            .col_expr(Column::GithubReleaseId, Expr::val(page.github_id))
            .col_expr(Column::GithubUrl, Expr::val(page.url.as_str()))
            .col_expr(Column::Notes, Expr::val(page.notes.as_str()))
            .col_expr(Column::PublishStartedAt, Expr::val(None::<String>))
            .col_expr(Column::PublishError, Expr::val(None::<String>))
            .col_expr(Column::UpdatedAt, Expr::val(at.as_str()))
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Remove a release and its marks.
    pub async fn delete(&self, id: Uuid) -> Result<()> {
        Releases::delete_many()
            .filter(Column::Id.eq(id))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// The columns a new release is stored with; the publish columns start empty.
fn new_row(release: &Release) -> ActiveModel {
    ActiveModel {
        id: Set(release.id),
        workspace_id: Set(release.workspace_id),
        milestone_id: Set(release.milestone_id),
        repo_id: Set(release.repo_id),
        version: Set(release.version.clone()),
        name: Set(release.name.clone()),
        target: Set(release.target.clone()),
        target_commit: Set(release.target_commit.clone()),
        notes: Set(release.notes.clone()),
        prerelease: Set(i64::from(release.prerelease)),
        created_by: Set(release.created_by),
        created_at: Set(release.created_at.to_rfc3339()),
        updated_at: Set(release.updated_at.to_rfc3339()),
        ..Default::default()
    }
}

fn is_version_clash<T>(result: &Result<T, DbErr>) -> bool {
    matches!(result, Err(error) if matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))))
}

async fn replace_left_out<C: ConnectionTrait>(conn: &C, id: Uuid, left_out: &[Uuid]) -> Result<()> {
    ReleaseLeftOut::delete_many()
        .filter(release_left_out::Column::ReleaseId.eq(id))
        .exec(conn)
        .await?;
    if left_out.is_empty() {
        return Ok(());
    }
    let rows = left_out.iter().map(|issue| release_left_out::ActiveModel {
        release_id: Set(id),
        issue_id: Set(*issue),
    });
    // The primary key is the one constraint a repeated task can meet; it is
    // skipped, as `insert or ignore` skipped it.
    let skip_repeats = OnConflict::columns([
        release_left_out::Column::ReleaseId,
        release_left_out::Column::IssueId,
    ])
    .do_nothing()
    .to_owned();
    ReleaseLeftOut::insert_many(rows)
        .on_conflict(skip_repeats)
        .exec_without_returning(conn)
        .await?;
    Ok(())
}
