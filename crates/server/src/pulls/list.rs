//! The linked repositories and the cached list of their pull requests.

use super::reading::reviewers_to_ask_again;
use super::{CiState, LinkedRepo, PullRequest, PullRequestFilter, ReviewState, SYNCED_AT_KEY};
use crate::engine::Engine;
use crate::github::split_remote;
use crate::services::{PullRequestService, RepoService, SettingService};
use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

impl Engine {
    /// Repositories linked to a project whose remote is on GitHub.
    pub(super) async fn linked_repos(&self) -> Result<Vec<LinkedRepo>> {
        let rows = RepoService::new(&self.db).with_remote().await?;
        Ok(rows
            .into_iter()
            .filter_map(|repo| {
                let (owner, name) = split_remote(repo.remote_url.as_deref()?)?;
                Some(LinkedRepo {
                    id: repo.id,
                    owner,
                    name,
                })
            })
            .collect())
    }

    pub(super) async fn linked_repo(&self, repo_id: Uuid) -> Result<Option<LinkedRepo>> {
        Ok(self
            .linked_repos()
            .await?
            .into_iter()
            .find(|repo| repo.id == repo_id))
    }

    /// After a rework lands on a pull request, asks the people whose request
    /// for changes it answers to review it again, so GitHub's own lists agree
    /// with Hulahoop's. Asked as the App, which authors agents' pull requests,
    /// or else with the person's token.
    pub async fn ask_for_review_again(&self, repo_id: Uuid, number: i64) -> Result<()> {
        let Some(repo) = self.linked_repo(repo_id).await? else {
            return Ok(());
        };
        let github = match self.app_github(&repo.owner, &repo.name).await? {
            Some(github) => github,
            None => match self.personal_github().await? {
                Some((github, _)) => github,
                None => return Ok(()),
            },
        };
        let (o, r) = (repo.owner.as_str(), repo.name.as_str());
        let (pull, reviews) =
            futures::try_join!(github.pull(o, r, number), github.reviews(o, r, number))?;
        let logins = reviewers_to_ask_again(&pull, &reviews);
        if logins.is_empty() {
            return Ok(());
        }
        github.request_reviewers(o, r, number, &logins).await
    }

    /// The cached pull requests a filter selects, most recently updated first.
    ///
    /// Every filter but `MERGED` shows open pull requests. "Needs my review"
    /// is what GitHub asked the person to review, plus agents' pull requests
    /// nobody has reviewed yet, since an app cannot ask for a reviewer.
    pub async fn pull_requests(&self, filter: PullRequestFilter) -> Result<Vec<PullRequest>> {
        let me = self.token_row().await?.map(|row| row.login);
        let bot = self.app_bot_login().await;
        let rows = PullRequestService::new(&self.db).linked().await?;
        let pulls = rows
            .into_iter()
            .map(|row| row.into_pull(me.as_deref(), bot.as_deref()));
        Ok(pulls
            .filter(|pull| {
                let open = pull.state == "open";
                match filter {
                    PullRequestFilter::Open => open,
                    PullRequestFilter::NeedsMyReview => {
                        let mine = me
                            .as_deref()
                            .is_some_and(|me| me.eq_ignore_ascii_case(&pull.author_login));
                        open && !pull.draft
                            && !mine
                            && (pull.review_requested_from_me
                                || (pull.review_state == ReviewState::ReviewRequested
                                    && (pull.by_agent || pull.changes_requested > 0)))
                    }
                    PullRequestFilter::Mine => {
                        open && me
                            .as_deref()
                            .is_some_and(|me| me.eq_ignore_ascii_case(&pull.author_login))
                    }
                    PullRequestFilter::ByAgents => open && pull.by_agent,
                    PullRequestFilter::FailingCi => open && pull.ci_state == CiState::Failing,
                    PullRequestFilter::Merged => pull.merged,
                }
            })
            .collect())
    }

    /// When the last sync finished.
    pub async fn pull_requests_synced_at(&self) -> Result<Option<DateTime<Utc>>> {
        let value = SettingService::new(&self.db).get(SYNCED_AT_KEY).await?;
        Ok(value
            .and_then(|text| DateTime::parse_from_rfc3339(&text).ok())
            .map(|at| at.with_timezone(&Utc)))
    }

    /// What the last sync could not do, one sentence per repository.
    pub async fn pull_request_sync_problems(&self) -> Result<Vec<String>> {
        let linked: Vec<Uuid> = self.linked_repos().await?.iter().map(|r| r.id).collect();
        let rows = PullRequestService::new(&self.db).sync_problems().await?;
        Ok(rows
            .into_iter()
            .filter(|(id, _)| linked.contains(id))
            .map(|(_, problem)| problem)
            .collect())
    }

    pub(super) async fn load_pull(
        &self,
        repo_id: Uuid,
        number: i64,
    ) -> Result<Option<PullRequest>> {
        let me = self.token_row().await?.map(|row| row.login);
        let bot = self.app_bot_login().await;
        let row = PullRequestService::new(&self.db)
            .find(repo_id, number)
            .await?;
        Ok(row.map(|row| row.into_pull(me.as_deref(), bot.as_deref())))
    }
}
