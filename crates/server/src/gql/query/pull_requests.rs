//! Pull requests: reads of GitHub.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::{access, engine};
use crate::pulls::{GithubAccount, PullRequest, PullRequestDetail, PullRequestFilter};
use crate::services::PullRequestService;

/// Pull requests read from GitHub, and the account that reads them.
#[derive(Default)]
pub(in crate::gql) struct PullRequestQueries;

#[Object]
impl PullRequestQueries {
    /// The person's GitHub account, when they gave a token.
    async fn github_account(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<GithubAccount>> {
        Ok(engine(ctx).github_account().await?)
    }

    /// Pull requests in the linked repositories, from the server's cache.
    async fn pull_requests(
        &self,
        ctx: &Context<'_>,
        #[graphql(default_with = "PullRequestFilter::Open")] filter: PullRequestFilter,
    ) -> async_graphql::Result<Vec<PullRequest>> {
        Ok(engine(ctx).pull_requests(filter).await?)
    }

    async fn open_pull_request_count(&self, ctx: &Context<'_>) -> async_graphql::Result<i64> {
        Ok(PullRequestService::new(&engine(ctx).db)
            .open_count()
            .await?)
    }

    async fn pull_requests_synced_at(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<chrono::DateTime<chrono::Utc>>> {
        Ok(engine(ctx).pull_requests_synced_at().await?)
    }

    async fn pull_request_sync_problems(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<String>> {
        Ok(engine(ctx).pull_request_sync_problems().await?)
    }

    /// One pull request, read live from GitHub.
    async fn pull_request(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
    ) -> async_graphql::Result<Option<PullRequestDetail>> {
        access::repo(ctx, repo_id).await?;
        Ok(engine(ctx).pull_request_detail(repo_id, number).await?)
    }
}
