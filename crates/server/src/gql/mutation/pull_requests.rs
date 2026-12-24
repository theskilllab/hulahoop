//! Pull requests: the GitHub token and what a person does to a pull request.

use async_graphql::{Context, Object};
use uuid::Uuid;

use crate::gql::{access, engine, owner_only, pull_upkeep};
use crate::model::*;
use crate::pulls::{
    DiffSide, GithubAccount, MergeMethod, PullRequest, PullRequestComment, PullRequestDetail,
    ReviewEvent,
};
use crate::services::{IssueService, RunService, RunnerJobService};

/// The person's GitHub token, and writes to pull requests on GitHub.
#[derive(Default)]
pub(in crate::gql) struct PullRequestMutations;

#[Object]
impl PullRequestMutations {
    /// Checks a GitHub token and keeps it sealed. Fails when GitHub does not
    /// say whose it is.
    async fn set_github_token(
        &self,
        ctx: &Context<'_>,
        token: String,
    ) -> async_graphql::Result<GithubAccount> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_github_token(&token).await?)
    }

    async fn clear_github_token(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(engine(ctx).clear_github_token().await?)
    }

    /// Syncs every linked repository now and answers when it finished.
    async fn sync_pull_requests(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<chrono::DateTime<chrono::Utc>> {
        Ok(engine(ctx).sync_pull_requests(None).await?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn add_pull_request_comment(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
        path: String,
        line: i64,
        side: DiffSide,
        body: String,
    ) -> async_graphql::Result<PullRequestComment> {
        access::repo(ctx, repo_id).await?;
        Ok(engine(ctx)
            .add_pull_request_comment(repo_id, number, &path, line, side, &body)
            .await?)
    }

    async fn delete_pull_request_comment(
        &self,
        ctx: &Context<'_>,
        id: async_graphql::ID,
    ) -> async_graphql::Result<bool> {
        Ok(engine(ctx).delete_pull_request_comment(&id).await?)
    }

    async fn review_pull_request(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
        event: ReviewEvent,
        body: Option<String>,
    ) -> async_graphql::Result<PullRequestDetail> {
        access::repo(ctx, repo_id).await?;
        Ok(
            Box::pin(engine(ctx).review_pull_request(repo_id, number, event, body.as_deref()))
                .await?,
        )
    }

    /// Merges on GitHub, pinned to `head_sha`: the head the person reviewed.
    /// Left out, the cached head is used.
    async fn merge_pull_request(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
        method: MergeMethod,
        head_sha: Option<String>,
    ) -> async_graphql::Result<PullRequest> {
        access::repo(ctx, repo_id).await?;
        Ok(
            Box::pin(engine(ctx).merge_pull_request(repo_id, number, method, head_sha.as_deref()))
                .await?,
        )
    }

    /// Re-runs the failed checks of a pull request's newest commit on GitHub
    /// Actions, with the person's token.
    async fn rerun_failed_checks(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
    ) -> async_graphql::Result<PullRequest> {
        Box::pin(pull_upkeep::rerun(ctx, repo_id, number)).await
    }

    /// Merges the base branch into a pull request's branch on GitHub, with
    /// the person's token.
    async fn update_pull_request_branch(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
    ) -> async_graphql::Result<PullRequest> {
        Box::pin(pull_upkeep::update(ctx, repo_id, number)).await
    }

    /// Deletes the branch a merged pull request left behind, on GitHub, with
    /// the person's token.
    async fn delete_pull_request_branch(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        number: i64,
    ) -> async_graphql::Result<PullRequestDetail> {
        access::repo(ctx, repo_id).await?;
        Ok(Box::pin(engine(ctx).delete_pull_request_branch(repo_id, number)).await?)
    }

    /// Asks the runner to read the pull request's checks again at the current
    /// head. Costs one GitHub call and no model call.
    async fn recheck_pull_request(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        let issue = access::task(ctx, issue_id).await?;
        let engine = engine(ctx);
        let number = issue
            .pr_number
            .ok_or_else(|| async_graphql::Error::new("this issue has no pull request yet"))?;
        let repo_id = issue.repo_id.ok_or_else(|| {
            async_graphql::Error::new("this issue has no repository, so it has no pull request")
        })?;
        // The revision GitHub has to look at is the head the pull request points
        // at, which is the current run's head.
        let sha: Option<String> = match issue.current_run_id {
            Some(run_id) => RunService::new(&engine.db)
                .find(run_id)
                .await?
                .and_then(|run| run.head_revision),
            None => None,
        };
        RunnerJobService::new(&engine.db)
            .queue(
                repo_id,
                Some(issue_id),
                "watch_checks",
                serde_json::json!({ "number": number, "sha": sha }),
            )
            .await?;
        Ok(IssueService::new(&engine.db).get(issue_id).await?)
    }
}
