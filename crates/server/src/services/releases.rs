//! A repository's releases, worked out on read from its base line and tags:
//! which finished tasks each release holds, what is merged and not released,
//! and what a release made at a commit would hold. Nothing about a release is
//! stored.

use crate::db::Db;
use crate::model::Issue;
use crate::services::RepoService;
use anyhow::{bail, Result};
use derive::{Derived, Merged, Tagged};
use hulahoop_entity::prelude::{Issues, RepoCommits, RepoTags};
use hulahoop_entity::{issues, repo_commits, repo_tags};
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::{
    ColumnTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect, RelationDef,
};
use uuid::Uuid;

mod derive;
pub mod history;
mod rows;
pub mod version;

#[cfg(test)]
mod tests;

pub use history::{RecordedTag, ReleaseHistoryService};
pub use version::TagVersion;

/// Everything known about a repository's releases.
#[derive(Debug, Clone)]
pub struct RepoReleases {
    /// False until a fetch has recorded the base line.
    pub known: bool,
    /// Newest first.
    pub releases: Vec<ReleaseTag>,
    /// Oldest merge first; tasks not on the base line last.
    pub unreleased: Vec<ReleaseTask>,
    /// The next patch after the last full release.
    pub suggested_version: Option<String>,
}

/// One tag that is a release, and the finished tasks it brought.
#[derive(Debug, Clone)]
pub struct ReleaseTag {
    pub tag: String,
    pub revision: String,
    pub prerelease: bool,
    pub tagged_at: Option<String>,
    pub previous_tag: Option<String>,
    /// Oldest merge first.
    pub tasks: Vec<ReleaseTask>,
}

/// A finished task as a release lists it.
#[derive(Debug, Clone)]
pub struct ReleaseTask {
    pub issue: Issue,
    pub merge_revision: String,
    /// False when the merge is not on the base line as of the last fetch.
    pub on_base: bool,
}

/// What a release made at a commit would hold.
#[derive(Debug, Clone)]
pub struct ReleasePreview {
    /// The commit resolved, in full.
    pub revision: String,
    pub previous_tag: Option<String>,
    pub suggested_version: Option<String>,
    pub tasks: Vec<ReleaseTask>,
}

/// Every read of a repository's releases.
pub struct ReleaseService<'a> {
    db: &'a Db,
}

impl<'a> ReleaseService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// The repository's releases, unreleased tasks and suggested version.
    pub async fn read(&self, repo_id: Uuid) -> Result<RepoReleases> {
        let known = ReleaseHistoryService::new(self.db)
            .head(repo_id)
            .await?
            .is_some();
        let tags = self.tags(repo_id).await?;
        let merged = self.merged(repo_id).await?;
        let mut releases: Vec<ReleaseTag> = derive::releases(&tags, &merged)
            .into_iter()
            .map(release_tag)
            .collect();
        releases.reverse();
        Ok(RepoReleases {
            known,
            releases,
            unreleased: tasks(derive::unreleased(&tags, &merged)),
            suggested_version: derive::suggested(&tags),
        })
    }

    /// What a release at `commit` (the newest line commit when `None` or the
    /// base branch's name) would
    /// hold, counted from the last full release, or from the last release of
    /// either kind when `prerelease` is true.
    pub async fn preview(
        &self,
        repo_id: Uuid,
        commit: Option<&str>,
        prerelease: bool,
    ) -> Result<ReleasePreview> {
        self.preview_before(repo_id, commit, prerelease, None).await
    }

    /// [`Self::preview`] with the tag named `own_tag` left out: a release's
    /// tasks never count from its own tag, which the fetch records once the
    /// release is published.
    pub async fn preview_before(
        &self,
        repo_id: Uuid,
        commit: Option<&str>,
        prerelease: bool,
        own_tag: Option<&str>,
    ) -> Result<ReleasePreview> {
        let (revision, position) = self.resolve(repo_id, commit).await?;
        let mut tags = self.tags(repo_id).await?;
        tags.retain(|tag| Some(tag.name.as_str()) != own_tag);
        let merged = self.merged(repo_id).await?;
        let preview = derive::preview(&tags, &merged, position, prerelease);
        Ok(ReleasePreview {
            revision,
            previous_tag: preview.previous.map(|tag| tag.name.clone()),
            suggested_version: preview.suggested,
            tasks: tasks(preview.tasks),
        })
    }

    /// The tags that are releases, in release order.
    async fn tags(&self, repo_id: Uuid) -> Result<Vec<Tagged>> {
        let rows: Vec<(String, String, Option<String>, i64)> = RepoTags::find()
            .select_only()
            .column(repo_tags::Column::Name)
            .column(repo_tags::Column::Revision)
            .column(repo_tags::Column::TaggedAt)
            .column(repo_commits::Column::Position)
            .join(JoinType::InnerJoin, tag_commit())
            .filter(repo_tags::Column::RepoId.eq(repo_id))
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let mut tags: Vec<Tagged> = rows
            .into_iter()
            .filter_map(|(name, revision, tagged_at, position)| {
                Some(Tagged {
                    version: TagVersion::parse(&name)?,
                    name,
                    revision,
                    position,
                    tagged_at,
                })
            })
            .collect();
        derive::sort(&mut tags);
        Ok(tags)
    }

    /// The repository's finished tasks with a merge recorded, oldest merge
    /// first and merges off the line last. Milestone and project play no
    /// part.
    async fn merged(&self, repo_id: Uuid) -> Result<Vec<Merged>> {
        let position = Expr::col((RepoCommits, repo_commits::Column::Position));
        let rows = Issues::find()
            .select_also(RepoCommits)
            .join(JoinType::LeftJoin, merge_commit())
            .filter(issues::Column::RepoId.eq(repo_id))
            .filter(issues::Column::Status.eq("done"))
            .filter(issues::Column::MergeRevision.is_not_null())
            .order_by_asc(position.clone().is_null())
            .order_by_asc(position)
            .order_by_asc(issues::Column::Number)
            .all(&self.db.orm)
            .await?;
        rows.into_iter()
            .map(|(issue, line)| {
                let issue = Issue::try_from(issue)?;
                Ok(Merged {
                    revision: issue.merge_revision.clone().unwrap_or_default(),
                    position: line.map(|line| line.position),
                    issue,
                })
            })
            .collect()
    }

    /// The line commit `commit` names, in full, and its position: a full
    /// revision or a prefix of at least 7 hex characters matching exactly
    /// one commit. `None`, or the base branch's name, is the newest: the
    /// base is the one branch whose line Hulahoop records.
    async fn resolve(&self, repo_id: Uuid, commit: Option<&str>) -> Result<(String, i64)> {
        let base = RepoService::new(self.db).get(repo_id).await?.base_bookmark;
        let commit = commit.filter(|commit| *commit != base);
        let found: Vec<(String, i64)> = match commit {
            None => ReleaseHistoryService::new(self.db)
                .head(repo_id)
                .await?
                .into_iter()
                .collect(),
            Some(commit) if is_revision_prefix(commit) => {
                let prefix = Func::cust("substr")
                    .arg(Expr::col(repo_commits::Column::Revision))
                    .arg(1)
                    .arg(commit.len() as i64);
                RepoCommits::find()
                    .select_only()
                    .column(repo_commits::Column::Revision)
                    .column(repo_commits::Column::Position)
                    .filter(repo_commits::Column::RepoId.eq(repo_id))
                    .filter(Expr::expr(prefix).eq(commit.to_ascii_lowercase()))
                    .limit(2)
                    .into_tuple()
                    .all(&self.db.orm)
                    .await?
            }
            Some(_) => Vec::new(),
        };
        if let [one] = found.as_slice() {
            return Ok(one.clone());
        }
        match (commit, found.len()) {
            (None, _) => bail!("nothing is recorded of {base} yet, as of the last fetch"),
            (Some(commit), 0) => {
                bail!("{commit} is not a commit on {base}, as of the last fetch")
            }
            (Some(commit), _) => {
                bail!("{commit} names more than one commit on {base}, as of the last fetch")
            }
        }
    }
}

/// A tag's commit on the line. No foreign key from the tag's revision, so
/// the schema gives no relation.
fn tag_commit() -> RelationDef {
    RepoTags::belongs_to(RepoCommits)
        .from((repo_tags::Column::RepoId, repo_tags::Column::Revision))
        .to((repo_commits::Column::RepoId, repo_commits::Column::Revision))
        .into()
}

/// A task's merge on the line. No foreign key from the merge revision, so
/// the schema gives no relation.
fn merge_commit() -> RelationDef {
    Issues::belongs_to(RepoCommits)
        .from((issues::Column::RepoId, issues::Column::MergeRevision))
        .to((repo_commits::Column::RepoId, repo_commits::Column::Revision))
        .into()
}

/// At least 7 hex characters, so a short prefix does not match by chance.
fn is_revision_prefix(commit: &str) -> bool {
    commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

fn release_tag(derived: Derived<'_>) -> ReleaseTag {
    ReleaseTag {
        tag: derived.tag.name.clone(),
        revision: derived.tag.revision.clone(),
        prerelease: derived.tag.version.is_prerelease(),
        tagged_at: derived.tag.tagged_at.clone(),
        previous_tag: derived.previous.map(|tag| tag.name.clone()),
        tasks: tasks(derived.tasks),
    }
}

fn tasks(merged: Vec<&Merged>) -> Vec<ReleaseTask> {
    merged
        .into_iter()
        .map(|task| ReleaseTask {
            issue: task.issue.clone(),
            merge_revision: task.revision.clone(),
            on_base: task.position.is_some(),
        })
        .collect()
}
