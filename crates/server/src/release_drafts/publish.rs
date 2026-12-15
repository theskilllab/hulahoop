//! Publishing a stored draft as the GitHub App, and what each answer of
//! GitHub leaves on the row. Publishing has no MCP tool: it is a person's
//! action in the app.

use super::ReleaseRead;
use crate::engine::Engine;
use crate::github::{http_client, installation_token_at, Github, GithubError, TokenScope};
use crate::model::Repo;
use crate::pulls::upkeep::github_said;
use crate::pulls::LinkedRepo;
use crate::services::release_drafts::{Published, Release, ReleaseDraftService};
use crate::services::{MemberService, RunnerJobService};
use anyhow::{bail, Context, Error, Result};
use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

/// Appended to a refusal that may come from a missing permission.
const PERMISSION_HINT: &str = " The GitHub connection needs Contents write, and Workflows write when the commit changes a workflow file.";

/// What GitHub's answer to creating a release means.
#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    /// The page, carrying its `id` and `html_url`.
    Made(Value),
    /// Nothing was made; the whole reason, for the row.
    Refused(String),
    /// It is not known whether anything was made.
    Unanswered,
}

/// What GitHub holds under the version's tag before the `POST`.
enum Tag {
    /// No such tag.
    Free,
    /// A tag this release did not make: no earlier try is owed an answer, or
    /// it points at another commit.
    Taken,
    /// The page an earlier unanswered try made.
    Ours(Value),
    /// The tag an earlier unanswered try made, without its page.
    OursNoPage,
}

impl Engine {
    /// Make the tag and the release page on GitHub for a draft, as the App.
    /// Answers the release, still a draft with `publish_error` when GitHub
    /// did not make it; "no such release" for an unknown id or a non-member.
    pub async fn publish_release(&self, by: Uuid, id: Uuid) -> Result<ReleaseRead> {
        let _held = self.publishing.lock().await;
        let drafts = ReleaseDraftService::new(&self.db);
        let Some(release) = drafts.find(id).await? else {
            bail!("no such release");
        };
        if !MemberService::new(&self.db)
            .is_member(release.workspace_id, by)
            .await?
        {
            bail!("no such release");
        }
        if !release.is_draft() {
            return self.read_release(release).await;
        }
        let read = self.read_release(release).await?;
        if !read.notes_edited && read.tasks_problem.is_some() {
            self.notes_unknown(&read.release).await?;
        } else {
            self.try_publish(by, &read).await?;
        }
        let release = drafts
            .find(id)
            .await?
            .context("the release was deleted while it was published")?;
        self.read_release(release).await
    }

    /// Unedited notes whose tasks are not known would publish an invented
    /// "nothing new", so nothing is asked until a fetch has the commit.
    async fn notes_unknown(&self, release: &Release) -> Result<()> {
        let error = format!(
            "The tasks of {} are not known yet, so its notes cannot be worked out. Publish again after the next fetch, or write the notes.",
            release.version
        );
        ReleaseDraftService::new(&self.db)
            .publish_failed(release.id, &error, false)
            .await?;
        RunnerJobService::new(&self.db)
            .queue(release.repo_id, None, "fetch", json!({}))
            .await?;
        Ok(())
    }

    /// Steps 1 to 6: every outcome is written on the row; only a database
    /// error is returned.
    async fn try_publish(&self, by: Uuid, read: &ReleaseRead) -> Result<()> {
        let release = &read.release;
        let drafts = ReleaseDraftService::new(&self.db);
        let (github, repo) = match self.publisher(&read.repo).await {
            Ok(Ok(found)) => found,
            Ok(Err(missing)) => return drafts.publish_failed(release.id, &missing, false).await,
            Err(error) => return self.not_asked(release, &error).await,
        };
        match self.existing_page(&github, &repo, release).await {
            Ok(Tag::Free | Tag::OursNoPage) => self.ask(&github, &repo, by, read).await,
            Ok(Tag::Ours(page)) => self.settle(release, by, &page, &read.notes).await,
            Ok(Tag::Taken) => {
                let error = format!(
                    "`{}` is already a tag on {}.",
                    release.version,
                    repo.full_name()
                );
                drafts.publish_failed(release.id, &error, true).await
            }
            Err(error) => self.not_asked(release, &error).await,
        }
    }

    /// A client for the repository with a token minted for this publish
    /// only, or the sentence saying what the connection lacks. The outer
    /// error is a read that failed.
    async fn publisher(&self, repo: &Repo) -> Result<Result<(Github, LinkedRepo), String>> {
        let grant = match self.publish_grant(repo).await? {
            Ok(grant) => grant,
            Err(label) => {
                return Ok(Err(format!(
                    "The GitHub connection is missing {label}, so it cannot create the tag."
                )))
            }
        };
        // Not cached: the engine's cache holds full-grant read tokens under
        // the same key.
        let token = installation_token_at(
            &http_client(),
            &self.github_api,
            &grant.jwt,
            &grant.repo.owner,
            &grant.repo.name,
            &TokenScope::release(grant.workflows),
        )
        .await?;
        Ok(Ok((Github::new(&self.github_api, &token), grant.repo)))
    }

    async fn existing_page(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        release: &Release,
    ) -> Result<Tag> {
        let (owner, name, version) = (&repo.owner, &repo.name, &release.version);
        let Some(commit) = github.tag_commit(owner, name, version).await? else {
            return Ok(Tag::Free);
        };
        if release.publish_started_at.is_none() || commit != release.target_commit {
            return Ok(Tag::Taken);
        }
        Ok(match github.release_by_tag(owner, name, version).await? {
            Some(page) => Tag::Ours(page),
            None => Tag::OursNoPage,
        })
    }

    /// Steps 4 and 5: marks the answer as owed, then asks GitHub to make the
    /// tag and the page. GitHub puts the page on a tag that already exists.
    async fn ask(
        &self,
        github: &Github,
        repo: &LinkedRepo,
        by: Uuid,
        read: &ReleaseRead,
    ) -> Result<()> {
        let release = &read.release;
        let drafts = ReleaseDraftService::new(&self.db);
        drafts.publish_started(release.id, Utc::now()).await?;
        let body = json!({
            "tag_name": release.version,
            "target_commitish": release.target_commit,
            "name": release.name.as_deref().unwrap_or(&release.version),
            "body": read.notes,
            "prerelease": release.prerelease,
            "draft": false,
        });
        let result = github.create_release(&repo.owner, &repo.name, &body).await;
        match answer_of(&release.version, result) {
            Answer::Made(page) => self.settle(release, by, &page, &read.notes).await,
            Answer::Refused(reason) => drafts.publish_failed(release.id, &reason, true).await,
            Answer::Unanswered => self.unanswered(release).await,
        }
    }

    /// A page made now or adopted from an earlier try: published when it
    /// carries what the row needs, else no answer.
    async fn settle(&self, release: &Release, by: Uuid, page: &Value, notes: &str) -> Result<()> {
        let Some((github_id, url)) = page_of(page) else {
            return self.unanswered(release).await;
        };
        let published = Published {
            at: Utc::now(),
            by,
            github_id,
            url,
            notes: notes.to_string(),
        };
        // On failure the row keeps publish_started_at, so the next press
        // adopts the page through the tag read.
        if let Err(error) = ReleaseDraftService::new(&self.db)
            .published(release.id, &published)
            .await
        {
            tracing::error!(release = %release.id, "GitHub made the release but it could not be stored: {error:#}");
            return Err(error);
        }
        RunnerJobService::new(&self.db)
            .queue(release.repo_id, None, "fetch", json!({}))
            .await?;
        Ok(())
    }

    async fn unanswered(&self, release: &Release) -> Result<()> {
        let error = format!(
            "GitHub did not answer, so it is not known whether {} was made. Publish again to check.",
            release.version
        );
        ReleaseDraftService::new(&self.db)
            .publish_failed(release.id, &error, false)
            .await
    }

    /// A read before the `POST` failed: nothing was asked to change, so
    /// whatever an earlier try is owed stays owed.
    async fn not_asked(&self, release: &Release, error: &Error) -> Result<()> {
        let error = format!(
            "GitHub could not be asked before publishing {}: {}",
            release.version,
            github_said(error)
        );
        ReleaseDraftService::new(&self.db)
            .publish_failed(release.id, &error, false)
            .await
    }
}

/// What a `create_release` result means; `Refused` holds the whole reason.
pub(super) fn answer_of(version: &str, result: Result<Value>) -> Answer {
    let error = match result {
        Ok(page) if page_of(&page).is_some() => return Answer::Made(page),
        Ok(_) => return Answer::Unanswered,
        Err(error) => error,
    };
    if !matches!(
        GithubError::of(&error).and_then(|e| e.status),
        Some(400..=499)
    ) {
        return Answer::Unanswered;
    }
    let mut reason = format!(
        "GitHub refused to publish {version}: {}",
        github_said(&error)
    );
    if needs_hint(&error) {
        reason.push_str(PERMISSION_HINT);
    }
    Answer::Refused(reason)
}

/// The page's id and url; `None` when either is missing, which counts as no
/// answer.
fn page_of(page: &Value) -> Option<(i64, String)> {
    Some((page["id"].as_i64()?, page["html_url"].as_str()?.to_string()))
}

/// A refusal that may come from a missing permission; a rate limit is not one.
fn needs_hint(error: &Error) -> bool {
    let Some(github) = GithubError::of(error) else {
        return false;
    };
    let lacks = match github.status {
        Some(403) => true,
        Some(404) => github.message.contains("Resource not accessible"),
        _ => false,
    };
    lacks && GithubError::rate_limit(error).is_none()
}
