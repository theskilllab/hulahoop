//! Connections: the GitHub App, agent credentials, sign-in, the decision
//! source and a connector's plan.

use async_graphql::{Context, Object, ID};
use std::sync::Arc;

use crate::decisions::DecisionSetup;
use crate::engine::Engine;
use crate::gql::{engine, owner_only};
use crate::model::*;
use crate::signin;
use crate::signin::SignIn;

/// Storing and forgetting the credentials the server and its agents work with.
#[derive(Default)]
pub(in crate::gql) struct ConnectionMutations;

#[Object]
impl ConnectionMutations {
    /// Store a GitHub app so the loop can commit as it. Replaceable: pasting a
    /// new key is the fix for an app whose key can no longer sign.
    async fn create_github_app(
        &self,
        ctx: &Context<'_>,
        app_id: String,
        private_key: String,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_github_app(&app_id, &private_key).await?)
    }

    /// Forget the GitHub app specifically. Kept beside `disconnectConnection`
    /// because it predates the general form and a stored app is the one case where
    /// "disconnect" also changes how commits are authored.
    async fn disconnect_github_app(&self, ctx: &Context<'_>) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).clear_connection("github").await?)
    }

    /// Store an API key for an agent CLI. The id names the entry, because Claude
    /// Code has two: a plan login and a billed key are separate purchases.
    async fn set_agent_key(
        &self,
        ctx: &Context<'_>,
        id: String,
        key: String,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_agent_key(&id, &key).await?)
    }

    /// Store the credentials file a CLI wrote when it logged in.
    async fn set_agent_subscription(
        &self,
        ctx: &Context<'_>,
        id: String,
        contents: String,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_agent_subscription(&id, &contents).await?)
    }

    /// Store a token a login minted (`claude setup-token`), which travels to a run
    /// as `CLAUDE_CODE_OAUTH_TOKEN` instead of a session file that expires hourly.
    async fn set_agent_token(
        &self,
        ctx: &Context<'_>,
        id: String,
        token: String,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_agent_token(&id, &token).await?)
    }

    /// Start an OAuth sign-in for a subscription entry (`claude-sub`,
    /// `codex-sub`). Answers once there is a link or a code to show.
    async fn start_sign_in(&self, ctx: &Context<'_>, id: String) -> async_graphql::Result<SignIn> {
        owner_only(ctx).await?;
        let engine = ctx.data_unchecked::<Arc<Engine>>();
        Ok(signin::start(engine, &id).await?)
    }

    /// Pass the code the provider showed after the person signed in.
    async fn submit_sign_in_code(
        &self,
        ctx: &Context<'_>,
        sign_in_id: ID,
        code: String,
    ) -> async_graphql::Result<SignIn> {
        owner_only(ctx).await?;
        Ok(signin::submit_code(engine(ctx), &sign_in_id, &code).await?)
    }

    /// Stop a sign-in; `false` when it had already ended.
    async fn cancel_sign_in(
        &self,
        ctx: &Context<'_>,
        sign_in_id: ID,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(signin::cancel(engine(ctx), &sign_in_id)?)
    }

    /// Choose who serves the decision model (`opencode-go` or `openrouter`)
    /// and, optionally, which model. OpenCode Go is asked one small question
    /// before the choice is kept.
    async fn set_decision_source(
        &self,
        ctx: &Context<'_>,
        source: String,
        model: Option<String>,
    ) -> async_graphql::Result<DecisionSetup> {
        owner_only(ctx).await?;
        Ok(engine(ctx)
            .set_decision_source(&source, model.as_deref())
            .await?)
    }

    /// Say which plan a connected subscription is on; `null` clears it. A plan
    /// with a published fee fills in Cost control's plan for every workspace.
    async fn set_connector_plan(
        &self,
        ctx: &Context<'_>,
        id: String,
        plan: Option<String>,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_connector_plan(&id, plan.as_deref()).await?)
    }

    /// Forget a credential. Commits go back to the human's identity and a run falls
    /// back to whatever the machine has, which is the only honest thing to do when
    /// a secret is compromised.
    async fn disconnect_connection(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Connection> {
        owner_only(ctx).await?;
        Ok(engine(ctx).clear_connection(&id).await?)
    }
}
