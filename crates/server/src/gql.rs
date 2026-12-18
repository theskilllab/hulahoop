//! GraphQL surface. Resolvers stay thin: every rule lives in [`crate::engine`],
//! so a mutation and a runner callback cannot disagree about the gate.

use async_graphql::{
    ComplexObject, Context, MaybeUndefined, Object, Schema, SchemaBuilder, Subscription, ID,
};
use chrono::{DateTime, Utc};
use hulahoop_core::IssueStatus;
use sea_orm::TransactionTrait;
use uuid::Uuid;

use crate::auth::{self, AuthError, CurrentUser};
use crate::capacity::RunnerCapacity;
use crate::changes::heartbeat;
use crate::changes::WorkspaceChange;
use crate::decisions::{Decision, DecisionSetup};
use crate::effort::Effort;
use crate::engine::Engine;
use crate::engine::{priority as checked_priority, CLEANUP_MOVED};
use crate::engine::{SendOnOffer, StoppedTurn};
use crate::github::{GithubInstallation, GithubRepo};
use crate::mentions::Mention;
use crate::model::SkillUsage;
use crate::model::*;
use crate::models;
use crate::models::ModelOption;
use crate::pulls::{
    DiffSide, GithubAccount, MergeMethod, PullRequest, PullRequestComment, PullRequestDetail,
    PullRequestFilter, ReviewEvent, RunDiff,
};
use crate::release_drafts::{ReleaseAccess, ReleaseRead};
use crate::repo_choice::RepoChoice;
use crate::routines::routine::{Routine, RoutineEdit, RoutineFiring};
use crate::run_log;
use crate::services::agents::{AgentChanges, NewAgent};
use crate::services::artifacts::TaskFile;
use crate::services::issues::TextField;
use crate::services::projects::{check_color, NewProject};
use crate::services::releases::ReleaseHistoryService;
use crate::services::repos::settings::Edit;
use crate::services::repos::NewRepo;
use crate::services::runs::RunEvent;
use crate::services::users::UserName;
use crate::services::{
    ActivityPage, AgentService, ApiTokenService, ArtifactService, CommentService, DecisionService,
    IssueLinkService, IssueService, LumiMessageService, McpCallService, MemberService,
    MemoryService, MilestoneService, ProjectService, PullRequestService, RepoService,
    ReviewService, RunService, RunnerJobService, SkillService, UserService, WorkspaceService,
};
use crate::signin;
use crate::signin::SignIn;
use crate::splits::Sibling;
use crate::tasks::{Assignee, IssueStats, NewIssue};
use crate::transcript::Transcript;
use crate::workflows::WorkflowDoc;
use crate::{changes, cost, db};
use async_graphql::dataloader::DataLoader;
use async_graphql::http::{WebSocket, WebSocketProtocols, WsMessage, ALL_WEBSOCKET_PROTOCOLS};
use axum::extract::WebSocketUpgrade;
use axum::http::header::SEC_WEBSOCKET_PROTOCOL;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use base64::engine::general_purpose::STANDARD;
use futures::{future, stream};
use link_loader::LinkLoader;
use links::SubTaskLinked;
use lumi::LumiAction;
use proposals::{ProposalOrigin, ProposalOutcome, TaskProposal};
use release_drafts::{NewReleaseInput, ReleaseChangeInput};
use release_notes::{ReleaseNotesWriting, WriteArgs};
use repository::EnvironmentChoice;
use splits::SplitCard;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use stuck::StuckReason;
use tokio::fs;
use tokio::time;
use tokio::time::Instant;

pub type HulahoopSchema = Schema<Query, Mutation, SubscriptionRoot>;

/// The schema the server serves. A request carries its caller; the schema
/// carries none.
pub fn build_schema(engine: Arc<Engine>) -> HulahoopSchema {
    schema_builder(engine).finish()
}

/// The schema's data, loader and limits, before it is finished.
fn schema_builder(engine: Arc<Engine>) -> SchemaBuilder<Query, Mutation, SubscriptionRoot> {
    let links = DataLoader::new(LinkLoader::new(engine.clone()), tokio::spawn);
    Schema::build(Query, Mutation, SubscriptionRoot)
        .data(engine)
        .data(links)
        .limit_depth(12)
        .limit_complexity(2000)
}

/// What a WebSocket whose `connection_init` carried the wrong token is told.
pub const BAD_TOKEN: &str = "bad token";
/// `graphql-transport-ws`'s "Forbidden": the token did not match, and trying
/// again with the same one will not change that.
pub const CLOSE_FORBIDDEN: u16 = 4403;
/// `graphql-transport-ws`'s "Connection initialisation timeout".
pub const CLOSE_INIT_TIMEOUT: u16 = 4408;
/// How long a socket may stay open without a successful `connection_init`.
pub const WS_INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The GraphQL WebSocket, which carries subscriptions. Speaks both
/// `graphql-transport-ws` and the older `graphql-ws`. The client proves it holds
/// a server, session or API token in `connection_init` (`{ "token": "…" }`); without it the
/// connection closes before any subscription starts: 4403 for a wrong token,
/// 4408 when no `connection_init` was accepted within [`WS_INIT_TIMEOUT`], and
/// 1011 for a subscription sent before it.
pub async fn serve_websocket(
    schema: HulahoopSchema,
    auth: Arc<auth::Authenticator>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    use axum::response::IntoResponse;
    use futures::{SinkExt, StreamExt};
    let protocol = headers
        .get(SEC_WEBSOCKET_PROTOCOL)
        .and_then(|value| value.to_str().ok())
        .and_then(|protocols| {
            protocols
                .split(',')
                .find_map(|p| p.trim().parse::<WebSocketProtocols>().ok())
        });
    let Some(protocol) = protocol else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    upgrade
        .protocols(ALL_WEBSOCKET_PROTOCOLS)
        .on_upgrade(move |socket| async move {
            use axum::extract::ws::{CloseFrame, Message};
            let (mut sink, stream) = socket.split();
            let input = stream
                .take_while(|message| future::ready(message.is_ok()))
                .filter_map(|message| {
                    future::ready(match message {
                        Ok(message @ (Message::Text(_) | Message::Binary(_))) => {
                            Some(message.into_data())
                        }
                        _ => None,
                    })
                });
            let output = socket_messages(schema, auth, input, protocol, WS_INIT_TIMEOUT);
            futures::pin_mut!(output);
            while let Some(message) = output.next().await {
                let message = match message {
                    WsMessage::Text(text) => Message::Text(text.into()),
                    WsMessage::Close(code, reason) => Message::Close(Some(CloseFrame {
                        code,
                        reason: reason.into(),
                    })),
                };
                if sink.send(message).await.is_err() {
                    break;
                }
            }
        })
}

/// The protocol side of [`serve_websocket`], over any stream of client frames,
/// so it can be driven without a socket. `init_timeout` is how long the client
/// has to get a `connection_init` accepted.
pub fn socket_messages<S>(
    schema: HulahoopSchema,
    auth: Arc<auth::Authenticator>,
    input: S,
    protocol: WebSocketProtocols,
    init_timeout: Duration,
) -> impl futures::Stream<Item = WsMessage> + Send + 'static
where
    S: futures::Stream + Send + Unpin + 'static,
    S::Item: AsRef<[u8]>,
{
    use async_graphql::http::WsMessage;
    use futures::StreamExt;
    let inner = WebSocket::new(schema, input, protocol)
        .on_connection_init(move |payload: serde_json::Value| async move {
            let provided = payload["token"].as_str().unwrap_or_default().to_string();
            match auth.resolve(&provided).await {
                Ok(Some(user)) => {
                    let mut data = async_graphql::Data::default();
                    data.insert(user);
                    Ok(data)
                }
                _ => Err(async_graphql::Error::new(BAD_TOKEN)),
            }
        })
        .boxed();
    let deadline = Some(Instant::now() + init_timeout);
    stream::unfold(
        (inner, deadline, false),
        |(mut inner, mut deadline, done)| async move {
            if done {
                return None;
            }
            let message = match deadline {
                Some(at) => tokio::select! {
                    message = inner.next() => message?,
                    _ = time::sleep_until(at) => {
                        let close = WsMessage::Close(
                            CLOSE_INIT_TIMEOUT,
                            "Connection initialisation timeout".to_string(),
                        );
                        return Some((close, (inner, None, true)));
                    }
                },
                None => inner.next().await?,
            };
            let message = match message {
                WsMessage::Text(text) => {
                    let acked = serde_json::from_str::<serde_json::Value>(&text)
                        .is_ok_and(|value| value["type"] == "connection_ack");
                    if acked {
                        deadline = None;
                    }
                    WsMessage::Text(text)
                }
                // async-graphql closes a refused init with 1002; the client is
                // told the protocol's own "forbidden" instead.
                WsMessage::Close(1002, reason) if reason == BAD_TOKEN => {
                    WsMessage::Close(CLOSE_FORBIDDEN, reason)
                }
                other => other,
            };
            let closing = matches!(message, WsMessage::Close(..));
            Some((message, (inner, deadline, closing)))
        },
    )
}

pub fn engine<'a>(ctx: &'a Context<'a>) -> &'a Engine {
    ctx.data_unchecked::<Arc<Engine>>()
}

/// The person this request acts as, when the transport authenticated one.
fn actor(ctx: &Context<'_>) -> Option<Uuid> {
    ctx.data_opt::<CurrentUser>().map(|user| user.id)
}

/// The caller, or an error: the request carried no identity.
fn signed_in(ctx: &Context<'_>) -> async_graphql::Result<Uuid> {
    actor(ctx).ok_or_else(|| async_graphql::Error::new("sign in first"))
}

/// Fails unless the caller owns the workspace. Members work on the board;
/// credentials, agents, repositories, the workflow and workspaces are the
/// owner's, because they change what the server authenticates as and what
/// agents are told to do.
async fn owner_only(ctx: &Context<'_>) -> async_graphql::Result<()> {
    let db = &engine(ctx).db;
    let workspace = auth::primary_workspace(db).await?;
    auth::require_owner(db, signed_in(ctx)?, workspace)
        .await
        .map_err(auth_error)
}

fn auth_error(error: AuthError) -> async_graphql::Error {
    match error {
        AuthError::Invalid(message) | AuthError::Forbidden(message) => {
            async_graphql::Error::new(message)
        }
        AuthError::Unauthorized => async_graphql::Error::new("unauthorized"),
        AuthError::Internal(error) => async_graphql::Error::new(error.to_string()),
    }
}

pub struct Query;

#[Object]
impl Query {
    /// What the GitHub app can reach. Empty until an app is stored and installed.
    async fn github_repos(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<GithubRepo>> {
        engine(ctx)
            .github_repositories()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Whether the GitHub repository `owner/name` has no commits yet, so the
    /// link dialog can say its base branch will be created.
    async fn github_repo_empty(
        &self,
        ctx: &Context<'_>,
        full_name: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(repository::github_repo_empty(engine(ctx), &full_name).await?)
    }

    /// Where the GitHub app is installed, and which needed permissions each
    /// installation grants. Empty until an app is stored.
    async fn github_installations(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<GithubInstallation>> {
        engine(ctx)
            .github_installations()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// A workspace's open proposed tasks, newest first. A person who is not
    /// a member of it gets an error and none.
    async fn task_proposals(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<TaskProposal>> {
        proposals::open(ctx, workspace_id).await
    }

    /// The signed-in user and their role in the server's workspace.
    async fn me(&self, ctx: &Context<'_>) -> async_graphql::Result<Me> {
        let id = signed_in(ctx)?;
        let db = &engine(ctx).db;
        let UserName { name, email } = UserService::new(db)
            .find(id)
            .await?
            .ok_or_else(|| async_graphql::Error::new("the signed-in user no longer exists"))?;
        let workspace = auth::primary_workspace(db).await?;
        let role = MemberService::new(db)
            .role(workspace, id)
            .await?
            .unwrap_or_else(|| "member".into());
        Ok(Me {
            id,
            name,
            email,
            role,
        })
    }

    /// Who may sign up: `closed`, `invite` or `open`.
    async fn registration(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        Ok(auth::registration(&engine(ctx).db).await?)
    }

    /// The caller's own personal API tokens, newest first.
    async fn api_tokens(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ApiToken>> {
        let user = signed_in(ctx)?;
        Ok(ApiTokenService::new(&engine(ctx).db).list(user).await?)
    }

    async fn workspace_members(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<WorkspaceMember>> {
        access::member(ctx, workspace_id).await?;
        MemberService::new(&engine(ctx).db)
            .list(workspace_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn workspaces(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Workspace>> {
        let user = signed_in(ctx)?;
        Ok(WorkspaceService::new(&engine(ctx).db)
            .of_member(user)
            .await?)
    }

    /// The Lumi conversation of one workspace, oldest first.
    async fn lumi_messages(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<LumiMessage>> {
        access::member(ctx, workspace_id).await?;
        Ok(LumiMessageService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    /// Every provider the loop can act as, with whether the stored credential
    /// still works. This is the connections screen's one read.
    async fn connections(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Connection>> {
        Ok(engine(ctx).connections().await?)
    }

    /// Who serves the decision model, which model, and what each source offers.
    async fn decision_setup(&self, ctx: &Context<'_>) -> async_graphql::Result<DecisionSetup> {
        Ok(engine(ctx).decision_setup().await?)
    }

    /// One OAuth sign-in as it stands; the Connectors screen polls this while
    /// the person signs in. `null` once it is forgotten.
    async fn sign_in(
        &self,
        ctx: &Context<'_>,
        sign_in_id: ID,
    ) -> async_graphql::Result<Option<SignIn>> {
        Ok(signin::status(engine(ctx), &sign_in_id)?)
    }

    async fn projects(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Project>> {
        access::member(ctx, workspace_id).await?;
        Ok(ProjectService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    async fn repos(&self, ctx: &Context<'_>, project_id: Uuid) -> async_graphql::Result<Vec<Repo>> {
        access::project(ctx, project_id).await?;
        Ok(RepoService::new(&engine(ctx).db)
            .of_project(project_id)
            .await?)
    }

    /// One repository; null for an unknown id or one of another workspace.
    async fn repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Repo>> {
        reads::repo(ctx, id).await
    }

    async fn agents(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Agent>> {
        access::member(ctx, workspace_id).await?;
        Ok(AgentService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    /// The environments a repository can use, to choose one from.
    async fn environments(&self) -> Vec<EnvironmentChoice> {
        repository::environments()
    }

    /// What a harness can run, read from the harness's own catalogue: pi reports the
    /// providers this machine is signed in to, Claude Code is asked for its list.
    /// Pi also lists the models of every connected connector.
    async fn models(
        &self,
        ctx: &Context<'_>,
        harness: String,
    ) -> async_graphql::Result<Vec<ModelOption>> {
        let engine = engine(ctx);
        if harness == "claude_code" {
            // The login a run would get, when it is one the environment carries.
            let credential = engine
                .agent_credential(hulahoop_core::Adapter::ClaudeCode, None, None)
                .await?;
            return Ok(models::claude_catalogue(&engine.claude_bin, &credential.env).await);
        }
        if harness != "pi" {
            return Ok(models::catalogue(&harness));
        }
        let connected = engine.connected_pi_providers().await?;
        Ok(models::pi_catalogue(&engine.pi_bin, &connected).await)
    }

    /// Whether any task of the workspace has been marked Ready, in any status.
    async fn ready_marker_used(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<bool> {
        ready::marker_used(ctx, workspace_id).await
    }

    /// The workspace's routines, oldest first; members only.
    async fn routines(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Routine>> {
        routines::list(ctx, workspace_id).await
    }

    /// The releases made from a milestone, newest first; members only.
    async fn releases(
        &self,
        ctx: &Context<'_>,
        milestone_id: ID,
    ) -> async_graphql::Result<Vec<ReleaseRead>> {
        release_drafts::list(ctx, milestone_id).await
    }

    /// One release; null for an unknown id.
    async fn release(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<Option<ReleaseRead>> {
        release_drafts::one(ctx, id).await
    }

    /// Whether the GitHub App may publish a release to the repository.
    async fn release_access(
        &self,
        ctx: &Context<'_>,
        repo_id: ID,
    ) -> async_graphql::Result<ReleaseAccess> {
        release_drafts::access(ctx, repo_id).await
    }

    async fn issues(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        status: Option<String>,
        // Finished tasks (done or cancelled) are hidden unless asked for; a
        // status filter that names one of them shows it either way.
        #[graphql(default = false)] include_done: bool,
        // Leaves out every sub-task, so a list of parents reads them nested.
        #[graphql(default = false)] top_level: bool,
    ) -> async_graphql::Result<Vec<Issue>> {
        access::member(ctx, workspace_id).await?;
        let include_done = include_done || status.is_some();
        Ok(IssueService::new(&engine(ctx).db)
            .list(
                workspace_id,
                project_id,
                status.as_deref(),
                include_done,
                top_level,
                None,
            )
            .await?)
    }

    /// How many finished tasks the Active view hides, for its "+N" toggle.
    async fn done_issue_count(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        #[graphql(default)] project_ids: Vec<Uuid>,
        #[graphql(default = false)] no_project: bool,
    ) -> async_graphql::Result<i64> {
        access::member(ctx, workspace_id).await?;
        Ok(IssueService::new(&engine(ctx).db)
            .finished_count(workspace_id, &project_ids, no_project)
            .await?)
    }

    async fn issue(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Issue>> {
        reads::issue(ctx, id).await
    }

    async fn runs(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Vec<Run>> {
        access::task(ctx, issue_id).await?;
        Ok(RunService::new(&engine(ctx).db).of_issue(issue_id).await?)
    }

    async fn run(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Option<Run>> {
        reads::run(ctx, id).await
    }

    async fn reviews(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Vec<Review>> {
        access::task(ctx, issue_id).await?;
        Ok(ReviewService::new(&engine(ctx).db)
            .of_issue(issue_id)
            .await?)
    }

    async fn comments(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Vec<Comment>> {
        access::task(ctx, issue_id).await?;
        Ok(CommentService::new(&engine(ctx).db)
            .thread(issue_id, false)
            .await?)
    }

    async fn milestones(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Milestone>> {
        access::member(ctx, workspace_id).await?;
        Ok(MilestoneService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    async fn milestone(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<Option<Milestone>> {
        reads::milestone(ctx, id).await
    }

    /// The workspace's reusable knowledge.
    /// Where each of the workspace's skills is loaded.
    async fn skill_usage(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<SkillUsage>> {
        access::member(ctx, workspace_id).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .usage(workspace_id)
            .await?)
    }

    async fn skills(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<Vec<Skill>> {
        access::member(ctx, workspace_id).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .list(workspace_id)
            .await?)
    }

    /// What agents and people did through MCP tools on a task or a run,
    /// newest first. At least one of the two ids is required.
    async fn mcp_calls(
        &self,
        ctx: &Context<'_>,
        issue_id: Option<Uuid>,
        run_id: Option<Uuid>,
        #[graphql(default = 100)] limit: i64,
    ) -> async_graphql::Result<Vec<McpCall>> {
        if issue_id.is_none() && run_id.is_none() {
            return Err(async_graphql::Error::new("pass issueId or runId"));
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        if let Some(run_id) = run_id {
            access::run(ctx, run_id).await?;
        }
        Ok(McpCallService::new(&engine(ctx).db)
            .list(issue_id, run_id, limit.clamp(1, 1000))
            .await?)
    }

    /// What the workspace's agents remember, newest change first. `scope` and
    /// `query` narrow the list; archived notes show only on request.
    async fn memories(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        scope: Option<String>,
        query: Option<String>,
        include_archived: Option<bool>,
    ) -> async_graphql::Result<Vec<Memory>> {
        let user = access::member(ctx, workspace_id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .list_for(
                workspace_id,
                user,
                scope.as_deref(),
                query.as_deref(),
                include_archived.unwrap_or(false),
            )
            .await?)
    }

    /// The document that drives the board.
    async fn workflow(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<WorkflowDoc> {
        access::member(ctx, workspace_id).await?;
        Ok(engine(ctx).workflow(workspace_id).await?)
    }

    async fn artifacts(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Vec<Artifact>> {
        access::member(ctx, workspace_id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .list(workspace_id, milestone_id)
            .await?)
    }

    async fn artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<Option<Artifact>> {
        reads::artifact(ctx, id).await
    }

    async fn preflight(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
    ) -> async_graphql::Result<Vec<AgentPreflight>> {
        access::project(ctx, project_id).await?;
        Ok(AgentService::new(&engine(ctx).db)
            .preflights_in_project(project_id)
            .await?)
    }

    /// The newest runs across a workspace, so Activity and Cost control read one
    /// query instead of walking every issue.
    async fn recent_runs(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        limit: Option<i32>,
    ) -> async_graphql::Result<Vec<Run>> {
        access::member(ctx, workspace_id).await?;
        let limit = limit.unwrap_or(60).clamp(1, 500);
        Ok(RunService::new(&engine(ctx).db)
            .recent_in_workspace(workspace_id, limit)
            .await?)
    }

    /// One page of an agent's activity log, newest first: a time and a
    /// sentence per step of its turns. Another workspace's agent gives nothing.
    async fn agent_activity(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        agent_id: Uuid,
        limit: Option<i32>,
        before: Option<chrono::DateTime<chrono::Utc>>,
    ) -> async_graphql::Result<ActivityPage> {
        agent_activity::page(ctx, workspace_id, agent_id, limit, before).await
    }

    /// How many runs share the host and the room the runner last reported;
    /// null when no runner has reported in the last thirty seconds.
    async fn runner_capacity(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<RunnerCapacity>> {
        Ok(engine(ctx).runner_capacity().await?)
    }

    /// Full workspace period aggregates and completed-task cohorts; never capped
    /// to the Activity feed's most recent 500 runs.
    async fn cost_report(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        period: String,
        agent_id: Option<Uuid>,
        model: Option<String>,
    ) -> async_graphql::Result<async_graphql::Json<serde_json::Value>> {
        access::member(ctx, workspace_id).await?;
        cost::report(
            &engine(ctx).db,
            workspace_id,
            &period,
            agent_id,
            model.as_deref(),
        )
        .await
    }

    /// Live tail of the newest run on an issue, so the desktop can poll without
    /// re-reading the log file.
    async fn run_events(
        &self,
        ctx: &Context<'_>,
        run_id: Uuid,
        after_seq: Option<i64>,
    ) -> async_graphql::Result<Vec<RunEvent>> {
        access::run(ctx, run_id).await?;
        Ok(RunService::new(&engine(ctx).db)
            .events_after(run_id, after_seq.unwrap_or(0))
            .await?)
    }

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

/// Named `Subscription` in the schema, like the contract; the Rust name only
/// avoids clashing with the derive.
pub struct SubscriptionRoot;

#[Subscription(name = "Subscription")]
impl SubscriptionRoot {
    /// A run's working diff: the current one at once, then every change, and
    /// the final one with `live: false` before the stream ends.
    async fn run_diff(
        &self,
        ctx: &Context<'_>,
        run_id: Uuid,
    ) -> async_graphql::Result<impl futures::Stream<Item = RunDiff>> {
        access::run(ctx, run_id).await?;
        let engine = ctx.data_unchecked::<Arc<Engine>>();
        Ok(engine.watch_diff(run_id).await?)
    }

    /// What changed in a workspace, as it changes: the tables, and the tasks
    /// and runs the changed rows belong to. It carries ids only, so a client
    /// reloads what it shows through its usual queries. Only a member may
    /// listen, and the stream ends when they stop being one.
    /// A quiet connection carries an empty change every 30 seconds, so a
    /// client that hears nothing for longer knows the connection is dead.
    async fn workspace_changes(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
    ) -> async_graphql::Result<impl futures::Stream<Item = WorkspaceChange>> {
        let user = signed_in(ctx)?;
        let db = &engine(ctx).db;
        if MemberService::new(db)
            .role(workspace_id, user)
            .await?
            .is_none()
        {
            return Err(async_graphql::Error::new(
                "you are not a member of this workspace",
            ));
        }
        let watched = changes::watch_workspace(&db.changes, db.pool.clone(), workspace_id, user);
        Ok(heartbeat::add(watched, heartbeat::QUIET))
    }
}

pub struct Mutation;

// The largest resolvers box their future: the generated dispatch over every
// mutation keeps a stack slot per arm in an unoptimised build, so unboxed
// futures add up past a 2 MiB thread stack on macOS.
#[Object]
impl Mutation {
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

    async fn save_cost_settings(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        api_budget_usd: Option<f64>,
        success_target_percent: Option<f64>,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        cost::save_settings(
            &engine(ctx).db,
            workspace_id,
            api_budget_usd,
            success_target_percent,
        )
        .await
    }

    async fn save_cost_plan(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        connector_id: String,
        label: String,
        monthly_fee_usd: f64,
        allowance_tokens: Option<i64>,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        cost::save_plan(
            &engine(ctx).db,
            workspace_id,
            &connector_id,
            &label,
            monthly_fee_usd,
            allowance_tokens,
        )
        .await
    }

    async fn create_workspace(
        &self,
        ctx: &Context<'_>,
        name: String,
        prefix: Option<String>,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .create_workspace(&name, prefix.as_deref(), actor(ctx))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Renaming a workspace or changing its prefix also rewrites the keys of the
    /// issues filed with no project, because the prefix is part of the key.
    async fn update_workspace(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        default_prefix: Option<String>,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .update_workspace(id, name, default_prefix)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// The harness and model Lumi answers with, a workspace setting.
    async fn set_workspace_lumi(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        harness: String,
        model: String,
    ) -> async_graphql::Result<Workspace> {
        owner_only(ctx).await?;
        engine(ctx)
            .set_workspace_lumi(workspace_id, &harness, &model)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Ask Lumi. The question is stored at once; the answer arrives as its own
    /// message when the runner finishes, so the panel polls `lumiMessages`.
    async fn ask_lumi(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        text: String,
        context: Option<String>,
    ) -> async_graphql::Result<LumiMessage> {
        Box::pin(lumi::ask(ctx, workspace_id, &text, context.as_deref())).await
    }

    /// Put back one of Lumi's changes, as the signed-in person.
    async fn undo_lumi_action(
        &self,
        ctx: &Context<'_>,
        call_id: Uuid,
    ) -> async_graphql::Result<LumiAction> {
        lumi::undo(ctx, call_id).await
    }

    async fn rename_project(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: String,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        ProjectService::new(&engine(ctx).db)
            .rename(id, &name)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn create_project(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        prefix: Option<String>,
        color: Option<String>,
        repos: Option<Vec<NewRepoInput>>,
    ) -> async_graphql::Result<Project> {
        // A repository is a clone target on the host, so only an owner may attach one.
        if repos.as_ref().is_some_and(|repos| !repos.is_empty()) {
            owner_only(ctx).await?;
        }
        let engine = engine(ctx);
        let id = Uuid::now_v7();
        // The prefix is what an issue is called by, so it is a decision made when
        // the project is made — with the project's own name as the first guess.
        let prefix = match prefix {
            Some(raw) => Engine::normalise_prefix(&raw)
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
            None => Engine::derive_prefix(&name),
        };
        let color = match color {
            Some(color) => {
                check_color(&color)?;
                color
            }
            None => ProjectService::new(&engine.db)
                .next_color(workspace_id)
                .await?
                .to_string(),
        };
        let repos = repos
            .unwrap_or_default()
            .into_iter()
            .map(|repo| {
                Ok((
                    repo.name,
                    remote_url_to_clone(&repo.remote_url)?,
                    repo.base_bookmark,
                ))
            })
            .collect::<async_graphql::Result<Vec<_>>>()?;
        let taken = ProjectService::new(&engine.db)
            .find_by_prefix(workspace_id, &prefix)
            .await?;
        if taken.is_some() {
            return Err(async_graphql::Error::new(format!(
                "the prefix {prefix} is already used by another project in this workspace"
            )));
        }
        // The project and its repositories save together or not at all.
        let tx = engine.db.orm.begin().await?;
        ProjectService::create_in(
            &tx,
            NewProject {
                id,
                workspace_id,
                name: &name,
                prefix: &prefix,
                color: &color,
            },
        )
        .await?;
        let mut repo_ids = Vec::new();
        for (repo_name, remote_url, base_bookmark) in &repos {
            let repo_id = RepoService::create_in(
                &tx,
                NewRepo {
                    project_id: id,
                    name: repo_name,
                    remote_url,
                    vcs: "jj",
                    base_bookmark: base_bookmark.as_deref().unwrap_or("main"),
                },
            )
            .await?;
            repo_ids.push(repo_id);
        }
        tx.commit().await?;
        for repo_id in repo_ids {
            RunnerJobService::new(&engine.db)
                .queue(repo_id, None, "fetch", serde_json::json!({}))
                .await?;
        }
        Ok(ProjectService::new(&engine.db).get(id).await?)
    }

    async fn update_project(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        color: Option<String>,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        ProjectService::new(&engine(ctx).db)
            .update(id, name.as_deref(), color.as_deref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Take a repository off its project. Refused while open tasks use it.
    async fn unlink_repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        engine(ctx)
            .unlink_repo(id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn set_project_prefix(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
        prefix: String,
    ) -> async_graphql::Result<Project> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_project_prefix(project_id, &prefix).await?)
    }

    async fn create_milestone(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        title: String,
        body: Option<String>,
        target_date: Option<String>,
    ) -> async_graphql::Result<Milestone> {
        access::member(ctx, workspace_id).await?;
        if let Some(project_id) = project_id {
            access::project(ctx, project_id).await?;
        }
        Ok(MilestoneService::new(&engine(ctx).db)
            .create(
                workspace_id,
                project_id,
                title,
                body.unwrap_or_default(),
                target_date,
            )
            .await?)
    }

    async fn update_milestone(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        status: Option<String>,
        target_date: Option<String>,
    ) -> async_graphql::Result<Milestone> {
        access::milestone(ctx, id).await?;
        Ok(MilestoneService::new(&engine(ctx).db)
            .update(id, title, body, status, target_date)
            .await?)
    }

    async fn create_skill(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        description: Option<String>,
        source: String,
    ) -> async_graphql::Result<Skill> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .create(
                workspace_id,
                &name,
                description.as_deref().unwrap_or(""),
                &source,
            )
            .await?)
    }

    async fn update_skill(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        description: Option<String>,
        source: Option<String>,
    ) -> async_graphql::Result<Skill> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .update(
                id,
                name.as_deref(),
                description.as_deref(),
                source.as_deref(),
            )
            .await?)
    }

    async fn delete_skill(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db).delete(id).await?)
    }

    /// Write a memory by hand. `scope_ref` is the project id for `project`, the
    /// repository id for `repository`, a name for `agent` and `person`, and
    /// empty for `workspace`.
    #[allow(clippy::too_many_arguments)]
    async fn create_memory(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        scope: String,
        scope_ref: Option<String>,
        kind: String,
        title: String,
        body: String,
    ) -> async_graphql::Result<Memory> {
        access::member(ctx, workspace_id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .create(
                workspace_id,
                &scope,
                scope_ref.as_deref().unwrap_or(""),
                &kind,
                &title,
                &body,
            )
            .await?)
    }

    async fn update_memory(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        kind: Option<String>,
        title: Option<String>,
        body: Option<String>,
    ) -> async_graphql::Result<Memory> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .edit(id, kind.as_deref(), title.as_deref(), body.as_deref())
            .await?)
    }

    /// Archive a memory (`archived: true`) or bring it back.
    async fn archive_memory(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        archived: bool,
    ) -> async_graphql::Result<Memory> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db)
            .archive(id, archived)
            .await?)
    }

    async fn forget_memory(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        access::memory(ctx, id).await?;
        Ok(MemoryService::new(&engine(ctx).db).forget(id).await?)
    }

    /// Replace the skills an agent carries.
    async fn set_agent_skills(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        skill_ids: Vec<Uuid>,
    ) -> async_graphql::Result<Vec<Skill>> {
        owner_only(ctx).await?;
        Ok(SkillService::new(&engine(ctx).db)
            .set_for_agent(agent_id, &skill_ids)
            .await?)
    }

    /// The agent's own instructions, appended to the built-in contract.
    async fn set_agent_instructions(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        agents_md: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        AgentService::new(&engine(ctx).db)
            .set_instructions(agent_id, &agents_md)
            .await?;
        Ok(true)
    }

    /// Save the workflow document. The board follows it immediately.
    async fn set_workflow(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        source: String,
    ) -> async_graphql::Result<WorkflowDoc> {
        owner_only(ctx).await?;
        Ok(engine(ctx).set_workflow(workspace_id, &source).await?)
    }

    async fn set_issue_milestone(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        Ok(engine(ctx)
            .set_issue_milestone(issue_id, milestone_id)
            .await?)
    }

    /// Files arrive base64-encoded so the mutation stays one JSON body; the server
    /// writes the bytes and keeps the row as the index.
    #[allow(clippy::too_many_arguments)]
    async fn create_artifact(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        project_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        // Set to attach the file to a task; the task's runs then read it.
        issue_id: Option<Uuid>,
        title: Option<String>,
        filename: String,
        mime: Option<String>,
        content_base64: String,
    ) -> async_graphql::Result<Artifact> {
        access::member(ctx, workspace_id).await?;
        if let Some(project_id) = project_id {
            access::project(ctx, project_id).await?;
        }
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        use base64::Engine as _;
        let bytes = STANDARD
            .decode(content_base64.trim())
            .map_err(|e| async_graphql::Error::new(format!("the file is not valid base64: {e}")))?;
        if bytes.len() as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
            return Err(async_graphql::Error::new(
                "that file is larger than the artifact limit (500 MB)",
            ));
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .store(
                workspace_id,
                project_id,
                milestone_id,
                issue_id,
                title.unwrap_or_default(),
                filename,
                mime,
                &bytes,
            )
            .await?)
    }

    /// A document artifact: type, Markdown content, author, owned by a task or a
    /// milestone. Add its files with `addArtifactFile`.
    #[allow(clippy::too_many_arguments)]
    async fn create_artifact_document(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        title: String,
        #[graphql(name = "type")] artifact_type: String,
        content: Option<String>,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
        author: Option<String>,
        author_is_agent: Option<bool>,
    ) -> async_graphql::Result<Artifact> {
        access::member(ctx, workspace_id).await?;
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .create_document(
                workspace_id,
                title,
                artifact_type,
                content.unwrap_or_default(),
                issue_id,
                milestone_id,
                author.unwrap_or_else(|| "You".into()),
                author_is_agent.unwrap_or(false),
            )
            .await?)
    }

    async fn update_artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        #[graphql(name = "type")] artifact_type: Option<String>,
        content: Option<String>,
    ) -> async_graphql::Result<Artifact> {
        access::artifact(ctx, id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .update(id, title, artifact_type, content)
            .await?)
    }

    /// Change what the artifact belongs to: exactly one of a task or a milestone.
    async fn move_artifact(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        issue_id: Option<Uuid>,
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Artifact> {
        access::artifact(ctx, id).await?;
        if let Some(issue_id) = issue_id {
            access::task(ctx, issue_id).await?;
        }
        if let Some(milestone_id) = milestone_id {
            access::milestone(ctx, milestone_id).await?;
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .move_to(id, issue_id, milestone_id)
            .await?)
    }

    async fn add_artifact_file(
        &self,
        ctx: &Context<'_>,
        artifact_id: Uuid,
        filename: String,
        mime: Option<String>,
        content_base64: String,
    ) -> async_graphql::Result<ArtifactFile> {
        access::artifact(ctx, artifact_id).await?;
        use base64::Engine as _;
        let bytes = STANDARD
            .decode(content_base64.trim())
            .map_err(|e| async_graphql::Error::new(format!("the file is not valid base64: {e}")))?;
        if bytes.len() as u64 > hulahoop_core::ARTIFACT_LIMIT_BYTES {
            return Err(async_graphql::Error::new(
                "that file is larger than the artifact limit (500 MB)",
            ));
        }
        Ok(ArtifactService::new(&engine(ctx).db)
            .add_file(artifact_id, filename, mime, &bytes)
            .await?)
    }

    async fn remove_artifact_file(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<bool> {
        access::artifact_file(ctx, id).await?;
        Ok(ArtifactService::new(&engine(ctx).db)
            .remove_file(id)
            .await?)
    }

    async fn delete_artifact(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(ArtifactService::new(&engine(ctx).db).delete(id).await?)
    }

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

    /// Attach a repository by its url. Hulahoop clones it into a mirror under
    /// its data directory and every task works in a checkout of that mirror, so
    /// a checkout on this machine is never borrowed. Any url `jj git clone`
    /// accepts works, a local path included; pull requests need a GitHub one.
    /// `baseBookmark` (default `main`) is set before the first fetch is
    /// queued, because that fetch creates it in an empty repository.
    async fn add_repo(
        &self,
        ctx: &Context<'_>,
        project_id: Uuid,
        name: String,
        remote_url: String,
        vcs: Option<String>,
        base_bookmark: Option<String>,
    ) -> async_graphql::Result<Repo> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let remote_url = remote_url_to_clone(&remote_url)?;
        let base_bookmark = base_bookmark
            .map(|base| base.trim().to_string())
            .filter(|base| !base.is_empty())
            .unwrap_or_else(|| "main".to_string());

        // A mirror is always cloned with jj (`jj git clone --colocate`), so a
        // repository is jj before it exists on disk.
        let vcs = vcs.unwrap_or_else(|| "jj".to_string());
        let repos = RepoService::new(&engine.db);
        let id = repos
            .create(NewRepo {
                project_id,
                name: &name,
                remote_url: &remote_url,
                vcs: &vcs,
                base_bookmark: &base_bookmark,
            })
            .await?;

        RunnerJobService::new(&engine.db)
            .queue(id, None, "fetch", serde_json::json!({}))
            .await?;

        Ok(repos.get(id).await?)
    }

    /// Rename a repository, change its base bookmark, or point it at another
    /// url. A new url forgets the mirror of the old one, so the next job clones
    /// the new url, and forgets the base learned from the old one.
    async fn update_repo(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        base_bookmark: Option<String>,
        remote_url: Option<String>,
        description: Option<String>,
    ) -> async_graphql::Result<Repo> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let repos = RepoService::new(&engine.db);
        if let Some(remote_url) = remote_url {
            let remote_url = remote_url_to_clone(&remote_url)?;
            let current = repos.get(id).await?.remote_url;
            if current.as_deref() != Some(remote_url.as_str()) {
                repos.set_remote(id, &remote_url).await?;
                ReleaseHistoryService::new(&engine.db).clear(id).await?;
                RunnerJobService::new(&engine.db)
                    .queue(id, None, "forget_mirror", serde_json::json!({}))
                    .await?;
                RunnerJobService::new(&engine.db)
                    .queue(id, None, "fetch", serde_json::json!({}))
                    .await?;
            }
        }
        if let Some(name) = name {
            repos.rename(id, &name).await?;
        }
        if let Some(bookmark) = base_bookmark {
            repos.set_base_bookmark(id, &bookmark).await?;
        }
        if let Some(description) = description {
            repos.set_description(id, &description).await?;
        }
        Ok(repos.get(id).await?)
    }

    /// An owner corrects a repository's environment or commands. An omitted
    /// argument leaves its field alone; an empty command means there is none.
    async fn set_repo_settings(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        environment: Option<String>,
        setup_command: Option<String>,
        format_command: Option<String>,
        cache_variables: Option<String>,
    ) -> async_graphql::Result<Repo> {
        let edit = Edit {
            environment,
            setup: setup_command,
            format: format_command,
            cache_variables,
        };
        repository::set_settings(ctx, id, edit).await
    }

    async fn add_tool_folder(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        path: String,
        on_path: Vec<String>,
        why: Option<String>,
    ) -> async_graphql::Result<Repo> {
        tool_folders::add(ctx, repo_id, path, on_path, why).await
    }

    async fn decide_tool_folder(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        approve: bool,
    ) -> async_graphql::Result<Repo> {
        Box::pin(tool_folders::decide(ctx, id, approve)).await
    }

    async fn remove_tool_folder(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
        tool_folders::remove(ctx, id).await
    }

    async fn fetch_repo(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Repo> {
        access::repo(ctx, id).await?;
        let engine = engine(ctx);
        RunnerJobService::new(&engine.db)
            .queue(id, None, "fetch", serde_json::json!({}))
            .await?;
        Ok(RepoService::new(&engine.db).get(id).await?)
    }

    async fn create_agent(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        name: String,
        adapter: String,
        model: String,
        // Which connector the agent signs in with; none means automatic.
        connector: Option<String>,
    ) -> async_graphql::Result<Agent> {
        owner_only(ctx).await?;
        let connector = connector.filter(|id| !id.is_empty());
        let agents = AgentService::new(&engine(ctx).db);
        let id = agents
            .create(NewAgent {
                workspace_id,
                name: &name,
                adapter: &adapter,
                model: &model,
                connector: connector.as_deref(),
            })
            .await?
            .id;
        // A new agent starts with the workspace's house rules, while it has any.
        let _ = SkillService::new(&engine(ctx).db)
            .seed_house_rules(workspace_id, Some(id))
            .await;
        // Probe straight away: an agent that has never been used should not make
        // the first task that names it wait for a probe.
        let _ = engine(ctx).probe_everywhere(id).await;
        Ok(agents.get(id).await?)
    }

    /// Remove an agent. Its runs keep their history; a workflow that names it
    /// refuses to dispatch until another agent is chosen.
    async fn delete_agent(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        Ok(AgentService::new(&engine(ctx).db).delete(id).await?)
    }

    async fn update_agent(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        adapter: Option<String>,
        model: Option<String>,
        // Which connector the agent signs in with, where its harness offers two.
        connector: Option<String>,
    ) -> async_graphql::Result<Agent> {
        owner_only(ctx).await?;
        let engine = engine(ctx);
        let agents = AgentService::new(&engine.db);
        agents
            .update(
                id,
                AgentChanges {
                    name,
                    adapter,
                    model,
                    connector,
                },
            )
            .await?;
        // A changed adapter or model makes the old probe meaningless: it answered a
        // question about a command line that no longer exists. Ask it again now,
        // so an agent nobody has used yet is ready before work arrives.
        engine.probe_everywhere(id).await?;
        Ok(agents.get(id).await?)
    }

    async fn run_preflight(
        &self,
        ctx: &Context<'_>,
        agent_id: Uuid,
        repo_id: Uuid,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        let agent = AgentService::new(&engine(ctx).db).get(agent_id).await?;
        RunnerJobService::new(&engine(ctx).db)
            .queue(
                repo_id,
                None,
                "preflight",
                serde_json::json!({
                    "agent_id": agent_id,
                    "adapter": agent.adapter,
                    "model": agent.model,
                }),
            )
            .await?;
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_issue(
        &self,
        ctx: &Context<'_>,
        // Optional: a project or a repository already names the workspace, and the
        // older callers predate the field.
        workspace_id: Option<Uuid>,
        project_id: Option<Uuid>,
        repo_id: Option<Uuid>,
        title: String,
        body: String,
        priority: Option<String>,
        due_date: Option<String>,
        assignee_type: Option<String>,
        assignee_id: Option<String>,
        // Optional; it has to be a milestone of the same workspace.
        milestone_id: Option<Uuid>,
    ) -> async_graphql::Result<Issue> {
        signed_in(ctx)?;
        if let Some(id) = workspace_id {
            access::member(ctx, id).await?;
        }
        if let Some(id) = project_id {
            access::project(ctx, id).await?;
        }
        if let Some(id) = repo_id {
            access::repo(ctx, id).await?;
        }
        engine(ctx)
            .create_issue(NewIssue {
                workspace_id,
                project_id,
                repo_id,
                title,
                body,
                priority,
                due_date,
                assignee_type,
                assignee_id,
                milestone_id,
            })
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Files a sub-task of a task from a title alone; it takes the parent's
    /// project, priority and milestone and goes last in the order.
    async fn create_sub_task(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        title: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::create(ctx, parent_id, &title)).await
    }

    /// Makes a task the last sub-task of another, moving it from the parent
    /// it had.
    async fn link_sub_task(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        issue_id: Uuid,
    ) -> async_graphql::Result<SubTaskLinked> {
        Box::pin(links::link(ctx, parent_id, issue_id)).await
    }

    /// Takes a sub-task out of its parent; returns the task.
    async fn detach_sub_task(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::detach(ctx, issue_id)).await
    }

    /// Puts a parent's sub-tasks in the order given, which names each once.
    async fn reorder_sub_tasks(
        &self,
        ctx: &Context<'_>,
        parent_id: Uuid,
        issue_ids: Vec<Uuid>,
    ) -> async_graphql::Result<Issue> {
        Box::pin(links::reorder(ctx, parent_id, &issue_ids)).await
    }

    /// The first task comes after the second; a circle is refused.
    async fn add_after_link(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        after_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        access::task(ctx, after_id).await?;
        Ok(engine(ctx).add_after(issue_id, after_id).await?)
    }

    /// The first task no longer comes after the second.
    async fn remove_after_link(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        after_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        access::task(ctx, after_id).await?;
        Ok(Box::pin(engine(ctx).remove_after(issue_id, after_id)).await?)
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_issue(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        title: Option<String>,
        body: Option<String>,
        priority: Option<String>,
        // `null` clears the date; leaving the argument out keeps it.
        due_date: MaybeUndefined<String>,
        // `assigneeType: null` clears the assignee; leaving it out keeps it.
        assignee_type: MaybeUndefined<String>,
        assignee_id: Option<String>,
        // A project brings its first repository; `null` takes the task out of
        // any project and leaves it repo-less. Leaving it out keeps both. Only
        // while no run is live, because a run is working in the old place.
        project_id: MaybeUndefined<Uuid>,
    ) -> async_graphql::Result<Issue> {
        let engine = engine(ctx);
        let issue = access::task(ctx, id).await?;
        if let MaybeUndefined::Value(project) = project_id {
            access::project(ctx, project).await?;
        }
        let project = match project_id {
            MaybeUndefined::Undefined => None,
            MaybeUndefined::Null => Some(None),
            MaybeUndefined::Value(project) => Some(Some(project)),
        };
        if let Some(project) = project {
            if project != issue.project_id {
                set_issue_project(engine, &issue, project).await?;
            }
        }
        let priority = match priority {
            Some(value) => Some(
                checked_priority(Some(&value))
                    .map_err(|e| async_graphql::Error::new(e.to_string()))?
                    .to_string(),
            ),
            None => None,
        };
        match due_date {
            MaybeUndefined::Undefined => {}
            MaybeUndefined::Null => engine.set_due_date(id, "").await?,
            MaybeUndefined::Value(value) => engine
                .set_due_date(id, &value)
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
        }
        match assignee_type {
            MaybeUndefined::Undefined => {}
            MaybeUndefined::Null => engine.assign_issue(id, None, None).await?,
            MaybeUndefined::Value(kind) => engine
                .assign_issue(id, Some(&kind), assignee_id.as_deref())
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?,
        }
        for (field, value) in [
            (TextField::Title, title),
            (TextField::Body, body),
            (TextField::Priority, priority),
        ] {
            if let Some(value) = value {
                IssueService::new(&engine.db)
                    .set_text(id, field, &value)
                    .await?;
            }
        }
        Ok(IssueService::new(&engine.db).get(id).await?)
    }

    /// The pull request merged, which is what closes a task.
    /// A task with no repository just closes.
    /// Reads the merge from GitHub and records it: the revision a merge produced
    /// is GitHub's fact, so pressing the button asks GitHub rather than a person.
    async fn merge_issue(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).merge_issue_as(issue_id, actor(ctx))).await?)
    }

    /// Owners only: who may sign up (`closed`, `invite` or `open`).
    async fn set_registration(
        &self,
        ctx: &Context<'_>,
        mode: String,
    ) -> async_graphql::Result<bool> {
        owner_only(ctx).await?;
        auth::set_registration(&engine(ctx).db, &mode).await?;
        Ok(true)
    }

    /// Owners only: promote or demote a member. The last owner cannot be demoted.
    async fn set_member_role(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        user_id: Uuid,
        role: String,
    ) -> async_graphql::Result<bool> {
        auth::set_member_role(
            &engine(ctx).db,
            signed_in(ctx)?,
            workspace_id,
            user_id,
            &role,
        )
        .await
        .map_err(auth_error)?;
        Ok(true)
    }

    /// Owners only: take someone off the workspace. The last owner cannot go.
    async fn remove_member(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> async_graphql::Result<bool> {
        auth::remove_member(&engine(ctx).db, signed_in(ctx)?, workspace_id, user_id)
            .await
            .map_err(auth_error)?;
        Ok(true)
    }

    /// A personal API token for the caller. Its value is returned once.
    async fn create_api_token(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<CreatedApiToken> {
        let (id, token) = auth::create_api_token(&engine(ctx).db, signed_in(ctx)?, &name)
            .await
            .map_err(auth_error)?;
        Ok(CreatedApiToken { id, token })
    }

    /// Revokes one of the caller's own tokens.
    async fn revoke_api_token(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        auth::revoke_api_token(&engine(ctx).db, signed_in(ctx)?, id)
            .await
            .map_err(auth_error)
    }

    /// Back to To do, for work that is queued again after a merge or an abandon.
    async fn reopen_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).reopen_as(issue_id, actor(ctx))).await?)
    }

    /// The move a person makes by hand, as the document declares it: a blocked
    /// task has the exits its workflow lists, and no others.
    async fn move_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        status: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        let target = hulahoop_core::IssueStatus::parse(&status)
            .ok_or_else(|| async_graphql::Error::new(format!("`{status}` names no status")))?;
        Ok(Box::pin(engine(ctx).move_declared_as(issue_id, target, actor(ctx))).await?)
    }

    /// Backlog and To do are the same task on either side of the human's line.
    async fn plan_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        planned: bool,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).plan_as(issue_id, planned, actor(ctx))).await?)
    }

    async fn add_comment(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<Comment> {
        access::task(ctx, issue_id).await?;
        let engine = engine(ctx);
        // Mentions are acted on after the comment is stored, and each one adds
        // a note of its own, so the comment is fetched by id, not as the newest.
        let id = Box::pin(engine.human_comment(issue_id, actor(ctx), &body)).await?;
        Ok(CommentService::new(&engine.db).get(id).await?)
    }

    /// Start a turn on a task. `agentId` names who works it; without one the
    /// workflow's queue decides, and only a workflow naming `Any agent` falls back
    /// to the project's bindings.
    async fn start_run(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        agent_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
    ) -> async_graphql::Result<Run> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).start_run(issue_id, agent_id, parent_run_id)).await?)
    }

    async fn cancel_run(&self, ctx: &Context<'_>, run_id: Uuid) -> async_graphql::Result<Run> {
        access::run(ctx, run_id).await?;
        Ok(Box::pin(engine(ctx).cancel_run(run_id)).await?)
    }

    async fn abandon_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        reason: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).abandon_issue_as(issue_id, &reason, actor(ctx))).await?)
    }

    async fn resume_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).resume_issue_as(issue_id, &answer, actor(ctx))).await?)
    }

    /// Answer an agent's question without a turn: the answer stays on the
    /// task for the next agent, and the task goes where the asker's finished
    /// turn would have sent it.
    async fn send_on_issue(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(send_on::send(ctx, issue_id, answer)).await
    }

    /// Comment on a Blocked task and resume it as Resume would, so the
    /// agent that starts reads the comment. Refused, writing nothing, where
    /// the plain Resume is not offered.
    async fn comment_and_resume(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<comment_resume::CommentSent> {
        Box::pin(comment_resume::send(ctx, issue_id, body)).await
    }

    /// Answer the question Lumi left on a task: the answer becomes the
    /// person's comment on it and the question leaves the Inbox.
    async fn answer_lumi_question(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        answer: String,
    ) -> async_graphql::Result<Issue> {
        Box::pin(lumi_questions::answer(ctx, issue_id, &answer)).await
    }

    /// Accept the split the task waits on: its sub-tasks are filed in order.
    async fn accept_split(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        Box::pin(splits::accept(ctx, issue_id)).await
    }

    /// Mark a task in Backlog Ready, or with `false`, Unplanned.
    async fn set_issue_ready(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        ready: bool,
    ) -> async_graphql::Result<Issue> {
        ready::set(ctx, issue_id, ready).await
    }

    /// Change a routine; an argument left out stays as it is.
    #[allow(clippy::too_many_arguments)]
    async fn update_routine(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
        name: Option<String>,
        prompt: Option<String>,
        every: Option<String>,
        at: Option<String>,
        weekday: Option<String>,
    ) -> async_graphql::Result<Routine> {
        let edit = RoutineEdit {
            name,
            prompt,
            every,
            at,
            weekday,
        };
        routines::update(ctx, id, edit).await
    }

    /// Stop a routine running until it is started again.
    async fn stop_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Routine> {
        routines::stop(ctx, id).await
    }

    /// Start a stopped routine again.
    async fn start_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<Routine> {
        routines::start(ctx, id).await
    }

    /// Run a routine now, whether it is active or stopped. A firing that
    /// could not start comes back `failed` with its reason.
    async fn run_routine_now(
        &self,
        ctx: &Context<'_>,
        id: Uuid,
    ) -> async_graphql::Result<RoutineFiring> {
        routines::run_now(ctx, id).await
    }

    /// Delete a routine; it never runs again.
    async fn delete_routine(&self, ctx: &Context<'_>, id: Uuid) -> async_graphql::Result<bool> {
        routines::delete(ctx, id).await
    }

    /// Save a release draft; its target is resolved to a commit on GitHub.
    async fn create_release(
        &self,
        ctx: &Context<'_>,
        input: NewReleaseInput,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::create(ctx, input).await
    }

    /// Change a draft; a field left out keeps its value.
    async fn update_release(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: ReleaseChangeInput,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::update(ctx, id, input).await
    }

    /// Delete a draft.
    async fn delete_release(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<bool> {
        release_drafts::delete(ctx, id).await
    }

    /// Publish a release draft: the tag and the release page on GitHub, made
    /// as the GitHub App. Answers the release, still a draft with
    /// `publishError` when GitHub did not make it.
    async fn publish_release(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<ReleaseRead> {
        release_drafts::publish(ctx, id).await
    }

    /// Ask for a release's notes to be written from its ticked tasks, with
    /// `Repo.releasePreview`'s arguments. Notes written for the same tasks
    /// are returned as they stand unless `again`.
    async fn write_release_notes(
        &self,
        ctx: &Context<'_>,
        repo_id: Uuid,
        commit: Option<String>,
        #[graphql(default = false)] prerelease: bool,
        #[graphql(default)] left_out: Vec<ID>,
        #[graphql(default = false)] again: bool,
    ) -> async_graphql::Result<ReleaseNotesWriting> {
        let args = WriteArgs {
            repo_id,
            commit,
            prerelease,
            left_out,
            again,
        };
        release_notes::write(ctx, args).await
    }

    /// Set the IANA time zone the workspace's routines keep time in; owner only.
    async fn set_workspace_time_zone(
        &self,
        ctx: &Context<'_>,
        workspace_id: Uuid,
        time_zone: String,
    ) -> async_graphql::Result<Workspace> {
        routines::set_time_zone(ctx, workspace_id, &time_zone).await
    }

    /// Accept proposed tasks: each is filed in Backlog in the project it came
    /// from, at `priority` (medium when left out). One outcome per id, in order.
    async fn accept_proposals(
        &self,
        ctx: &Context<'_>,
        ids: Vec<Uuid>,
        priority: Option<String>,
    ) -> async_graphql::Result<Vec<ProposalOutcome>> {
        Box::pin(proposals::accept(ctx, ids, priority)).await
    }

    /// Dismiss proposed tasks; they are kept, so the same idea is not proposed
    /// again. One outcome per id, in order.
    async fn dismiss_proposals(
        &self,
        ctx: &Context<'_>,
        ids: Vec<Uuid>,
    ) -> async_graphql::Result<Vec<ProposalOutcome>> {
        proposals::dismiss(ctx, ids).await
    }

    /// Pass a turn the decision model stopped: the task goes on to the next
    /// agent as if the reading had not stopped it.
    async fn pass_turn(&self, ctx: &Context<'_>, issue_id: Uuid) -> async_graphql::Result<Issue> {
        Box::pin(turn_readings::pass(ctx, issue_id)).await
    }

    /// Reject the split the task waits on; the next planning turn reads why.
    async fn reject_split(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        reason: Option<String>,
    ) -> async_graphql::Result<Issue> {
        Box::pin(splits::reject(ctx, issue_id, reason)).await
    }

    async fn request_changes(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
        body: String,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(Box::pin(engine(ctx).request_changes_as(issue_id, &body, actor(ctx))).await?)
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

    async fn clear_run_cap(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(engine(ctx).clear_run_cap(issue_id).await?)
    }
}

/// A repository to link in the same save as `createProject`.
#[derive(async_graphql::InputObject)]
struct NewRepoInput {
    name: String,
    remote_url: String,
    base_bookmark: Option<String>,
}

/// Nested reads stay on one screen's worth of data: the board asks for issues,
/// the detail screen asks for the rest.
#[ComplexObject]
impl Artifact {
    async fn files(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ArtifactFile>> {
        Ok(ArtifactService::new(&engine(ctx).db).files(self.id).await?)
    }
}

#[ComplexObject]
impl Project {
    /// `BAL` in `BAL-15`: the prefix this project's task keys carry, derived
    /// from its name when none is stored.
    async fn prefix(&self) -> String {
        self.key_prefix()
    }

    /// The repositories of this project. A project holds one in v0, but the
    /// screen asks for the list and the spec models a list.
    async fn repos(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Repo>> {
        Ok(RepoService::new(&engine(ctx).db)
            .of_project(self.id)
            .await?)
    }
}

#[ComplexObject]
impl Agent {
    /// The skills this agent carries, most relevant knowledge first by name.
    async fn skills(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Skill>> {
        Ok(SkillService::new(&engine(ctx).db).of_agent(self.id).await?)
    }
}

#[ComplexObject]
impl Issue {
    /// The name of the repository the task works in; none while it has none.
    async fn repo_name(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        let Some(repo_id) = self.repo_id else {
            return Ok(None);
        };
        Ok(RepoService::new(&engine(ctx).db)
            .find(repo_id)
            .await?
            .map(|repo| repo.name))
    }

    /// The task's pull request as last synced; none when it has none.
    async fn pull_request(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<PullRequest>> {
        pull_upkeep::of_task(ctx, self).await
    }

    /// Who chose the repository and why, when an agent chose it.
    async fn repo_choice(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<RepoChoice>> {
        Ok(engine(ctx).repository_choice(self.id).await?)
    }

    /// The task's place in the merge order of its split, from 1; none
    /// outside a split.
    async fn merge_order(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<i64>> {
        Ok(engine(ctx).split_of(self.id).await?.0)
    }

    /// The other tasks of its split, in merge order.
    async fn siblings(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Sibling>> {
        Ok(engine(ctx).split_of(self.id).await?.1)
    }

    /// The proposal the task was filed from; none for a task no proposal
    /// became.
    async fn proposed_from(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<ProposalOrigin>> {
        proposals::origin(ctx, self.id).await
    }

    /// The split the task waits on, while it is blocked on its question.
    async fn split_proposal(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<SplitCard>> {
        splits::proposal(ctx, self).await
    }

    /// Why the task is stuck, as the decision model read its failed run;
    /// none unless it is blocked on that run's note.
    async fn stuck_reason(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<StuckReason>> {
        stuck::reason(ctx, self).await
    }

    /// The changes Lumi made on the task, oldest first, leaving out its comments.
    async fn lumi_actions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<LumiAction>> {
        lumi::on_task(ctx, self.id).await
    }

    /// The question Lumi left open on the task for a person; none when no
    /// question waits or the task is finished.
    async fn lumi_question(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Comment>> {
        lumi_questions::open(ctx, self).await
    }

    /// The turn a decision model's reading stopped, while the task waits on it.
    async fn stopped_turn(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<StoppedTurn>> {
        turn_readings::stopped(ctx, self).await
    }

    /// What the answer box offers besides resuming: answering without a turn
    /// for the agent that asked. None when the task cannot be sent on.
    async fn send_on(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<SendOnOffer>> {
        send_on::offer(ctx, self).await
    }

    /// Whether the comment box offers "Comment and resume": where the plain
    /// Resume is offered.
    async fn resume_offered(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        comment_resume::offered(ctx, self).await
    }

    /// Blocked only because every unfinished sub-task is; nothing on this
    /// task can be answered or resumed.
    async fn waits_on_sub_tasks(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(engine(ctx).blocked_by_sub_tasks(self).await?)
    }

    /// The task this one is a sub-task of.
    async fn parent(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Issue>> {
        links::parent(ctx, self.id).await
    }

    /// Its sub-tasks, in their order.
    async fn sub_tasks(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Issue>> {
        links::sub_tasks(ctx, self.id).await
    }

    /// The tasks this one has an `after` link to, oldest link first.
    async fn comes_after(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Issue>> {
        links::direct(ctx, self.id, true).await
    }

    /// The tasks with an `after` link to this one, oldest link first.
    async fn followed_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Issue>> {
        links::direct(ctx, self.id, false).await
    }

    /// Keys of the unsettled tasks that merge before this one.
    async fn merge_after(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<String>> {
        Ok(IssueLinkService::new(&engine(ctx).db)
            .unsettled_keys(self.id, true)
            .await?)
    }

    /// Keys of the unsettled tasks that merge after this one.
    async fn merge_before(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<String>> {
        Ok(IssueLinkService::new(&engine(ctx).db)
            .unsettled_keys(self.id, false)
            .await?)
    }

    /// Whether the task's next turn chooses its repository: it has none and
    /// its project has several.
    async fn repo_open(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(!engine(ctx).open_repository_choice(self).await?.is_empty())
    }

    /// Status moves, oldest first, with the name of whoever made each.
    async fn events(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<IssueEventEntry>> {
        Ok(IssueService::new(&engine(ctx).db).history(self.id).await?)
    }

    /// The places this task may go, as the workflow document declares them for the
    /// status it sits in, and Done when its pull request merged. A blocked task
    /// shows exactly these exits, so a person moves it where the server allows.
    /// A parent that has not finished goes where moving its sub-tasks can take
    /// it, which may be the status it shows.
    async fn moves(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<String>> {
        let engine = engine(ctx);
        let moves = if engine.moves_as_parent(self).await? {
            engine.parent_moves(self).await?
        } else {
            engine.moves_for(self).await?
        };
        Ok(moves
            .into_iter()
            .map(|status| status.as_str().to_string())
            .collect())
    }

    /// Who still owes a turn in this status. Empty means the status is done with
    /// its team, and the next move (or a person) takes over.
    async fn turn_remaining(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<String>> {
        let queue: Vec<String> = serde_json::from_str(&self.turn_queue).unwrap_or_default();
        let served: Vec<String> = serde_json::from_str(&self.turn_served).unwrap_or_default();
        // A blocked task keeps the turns of the status it left, but while a
        // person holds it nobody is owed one.
        if queue.is_empty() || self.status_enum() == IssueStatus::Blocked {
            return Ok(Vec::new());
        }
        let mut left = Vec::new();
        for name in queue {
            let found = AgentService::new(&engine(ctx).db)
                .find_by_name(self.workspace_id, name.trim_start_matches('@'))
                .await?;
            match found {
                Some(id) if served.iter().any(|done| *done == id.to_string()) => {}
                Some(_) => left.push(name),
                None => {}
            }
        }
        Ok(left)
    }

    /// The turn the task's status is on: the live run's turn, or the next
    /// one's. Null when no turn line applies (a person holds the task, or
    /// nobody is owed a turn and no run is going).
    async fn turn_number(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<i64>> {
        Ok(engine(ctx).turn_number(self).await?)
    }

    /// How many turns the task's status may take (`Turns:` in the workflow).
    async fn turn_limit(&self, ctx: &Context<'_>) -> async_graphql::Result<i64> {
        Ok(engine(ctx)
            .turn_cap(self.workspace_id, self.status_enum())
            .await?)
    }

    /// The agent a start without `agentId` would run now: the next in the
    /// status's turn queue, or the least recently run agent when the workflow
    /// says `any`. Null when the workflow names nobody who can take a turn.
    async fn next_agent(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Agent>> {
        Ok(engine(ctx).next_agent(self).await?)
    }

    /// The milestone this issue was filed under, if any.
    async fn milestone(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Milestone>> {
        let Some(id) = self.milestone_id else {
            return Ok(None);
        };
        Ok(MilestoneService::new(&engine(ctx).db).find(id).await?)
    }

    /// What the task waits for, read from the agent's question. Shown where a
    /// person can act on it, so the drawer never just says "blocked".
    async fn blocked_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        if self.status != "blocked" {
            return Ok(None);
        }
        let Some(comment_id) = self.pinned_comment_id else {
            return Ok(None);
        };
        Ok(CommentService::new(&engine(ctx).db)
            .find(comment_id)
            .await?
            .map(|comment| comment.body))
    }

    /// The comment pinned to the task: an agent's question, or the server's
    /// reason for stopping it. Kept after the task moves on, so the caller
    /// decides from the status whether the pin still matters.
    async fn pinned_comment(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Comment>> {
        let Some(id) = self.pinned_comment_id else {
            return Ok(None);
        };
        Ok(CommentService::new(&engine(ctx).db).find(id).await?)
    }

    /// The project's name, so a drawer can show where the task lives in one query.
    async fn project_name(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        let Some(id) = self.project_id else {
            return Ok(None);
        };
        Ok(ProjectService::new(&engine(ctx).db)
            .find(id)
            .await?
            .map(|project| project.name))
    }

    /// The project's prefix, so a screen can show `BAL` without a second query.
    async fn project_prefix(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<String>> {
        let Some(id) = self.project_id else {
            return Ok(None);
        };
        Ok(ProjectService::new(&engine(ctx).db)
            .find(id)
            .await?
            .map(|project| project.key_prefix()))
    }

    /// Who is on the task, for people to read. The workflow decides who
    /// works it; an agent becomes the assignee when it starts a turn.
    async fn assignee(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Assignee>> {
        Ok(engine(ctx).assignee(self).await?)
    }

    /// Runs used since a person last allowed more; at `runLimit` no agent starts
    /// until somebody calls `clearRunCap`.
    async fn runs_since_cap(&self, ctx: &Context<'_>) -> async_graphql::Result<i64> {
        Ok(engine(ctx).runs_since_cap(self).await?)
    }

    /// Runs the cap leaves out: cancelled by a person, or lost to the runner or
    /// the server.
    async fn runs_excluded_from_cap(&self, ctx: &Context<'_>) -> async_graphql::Result<i64> {
        let (cancelled, runner) = engine(ctx).runs_excluded_from_cap(self).await?;
        Ok(cancelled + runner)
    }

    async fn run_limit(&self) -> i64 {
        hulahoop_core::RUNS_PER_ISSUE
    }

    /// The effort the task has cost so far, in one aggregate over its runs.
    async fn stats(&self, ctx: &Context<'_>) -> async_graphql::Result<IssueStats> {
        Ok(engine(ctx).issue_stats(self.id).await?)
    }

    /// The effort of the task and its sub-tasks: its own row first, then one
    /// per sub-task in order, and their total.
    async fn effort(&self, ctx: &Context<'_>) -> async_graphql::Result<Effort> {
        Ok(engine(ctx).effort_of(self).await?)
    }

    /// Every run of the task's sub-tasks, newest first; `runs` stays its own.
    async fn sub_task_runs(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Run>> {
        Ok(RunService::new(&engine(ctx).db)
            .of_sub_tasks(self.id)
            .await?)
    }

    /// The files attached to the task; its runs read them.
    async fn files(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<TaskFile>> {
        Ok(ArtifactService::new(&engine(ctx).db)
            .files_of_issue(self.id)
            .await?)
    }

    async fn file_count(&self, ctx: &Context<'_>) -> async_graphql::Result<i64> {
        Ok(ArtifactService::new(&engine(ctx).db)
            .count_files_of_issue(self.id)
            .await?)
    }

    async fn runs(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Run>> {
        Ok(RunService::new(&engine(ctx).db).of_issue(self.id).await?)
    }

    /// The run the task is on. A task carries the newest attempt even when no run
    /// is live, so a screen never has to guess which attempt it is reading.
    /// A live run comes first: it is what a person can watch or cancel.
    async fn current_run(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Run>> {
        let runs = RunService::new(&engine(ctx).db);
        let live = runs.live_on(self.id).await?;
        if live.is_some() {
            return Ok(live);
        }
        if let Some(id) = self.current_run_id {
            let run = runs.find(id).await?;
            if run.is_some() {
                return Ok(run);
            }
        }
        Ok(runs.newest_of_issue(self.id).await?)
    }

    async fn reviews(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Review>> {
        Ok(ReviewService::new(&engine(ctx).db)
            .of_issue(self.id)
            .await?)
    }

    /// The thread, newest first unless asked otherwise. Comments written in
    /// the same instant keep the order they were stored in.
    async fn comments(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = true)] newest_first: bool,
    ) -> async_graphql::Result<Vec<Comment>> {
        Ok(CommentService::new(&engine(ctx).db)
            .thread(self.id, newest_first)
            .await?)
    }

    async fn approval(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Approval>> {
        Ok(IssueService::new(&engine(ctx).db).approval(self.id).await?)
    }
}

#[ComplexObject]
impl Run {
    /// What a decision model read about this run, oldest first: how the turn
    /// ended, whether it needs a person, why it failed. Empty when no decision
    /// model was connected.
    async fn decisions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Decision>> {
        Ok(DecisionService::new(&engine(ctx).db)
            .of_run(self.id)
            .await?)
    }

    /// When a run held in the queue tries again, for the app to word in the
    /// person's own time; null once the run is no longer queued.
    async fn wait_until(&self) -> Option<DateTime<Utc>> {
        if self.status != "queued" {
            return None;
        }
        let at = DateTime::parse_from_rfc3339(self.not_before.as_deref()?).ok()?;
        Some(at.with_timezone(&Utc))
    }

    /// Whether the run is running and waits for the build room it asked for.
    async fn waiting_for_room(&self) -> bool {
        self.waits_for_room()
    }

    async fn flags(&self) -> Vec<String> {
        self.flags_enum()
            .iter()
            .map(|f| f.as_str().to_string())
            .collect()
    }

    /// The diff the review screen renders, read from the artifact the server
    /// wrote. Bounded: a diff is capped at the line limit, so this stays small.
    async fn diff(&self) -> async_graphql::Result<String> {
        let path = Path::new(&self.artifact_dir).join("diff.patch");
        match fs::read_to_string(&path).await {
            Ok(text) => Ok(text),
            Err(_) => Ok(String::new()),
        }
    }

    async fn log(&self, lines: Option<i64>) -> async_graphql::Result<String> {
        let text = run_log::read(Path::new(&self.artifact_dir)).await;
        let limit = lines.unwrap_or(400).clamp(1, 2000) as usize;
        let all: Vec<&str> = text.lines().collect();
        let start = all.len().saturating_sub(limit);
        Ok(all[start..].join("\n"))
    }

    /// The run's transcript after `afterSeq`, normalized across harnesses.
    /// Poll with the returned `lastSeq` while `live` is true.
    async fn transcript(
        &self,
        ctx: &Context<'_>,
        #[graphql(default = 0)] after_seq: i64,
    ) -> async_graphql::Result<Transcript> {
        Ok(engine(ctx).run_transcript(self, after_seq).await?)
    }

    async fn reviews(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Review>> {
        Ok(ReviewService::new(&engine(ctx).db).of_run(self.id).await?)
    }

    /// Which adapter ran the turn, so a run list can say `pi` or `claude_code`
    /// without a second round trip to the agent.
    async fn adapter(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        if let Some(adapter) = &self.adapter_snapshot {
            return Ok(adapter.clone());
        }
        let adapter = AgentService::new(&engine(ctx).db)
            .find(self.agent_id)
            .await?
            .map(|agent| agent.adapter);
        Ok(adapter.unwrap_or_else(|| "unknown".to_string()))
    }
}
#[ComplexObject]
impl Comment {
    /// Who wrote it: the agent's name, `Lumi`, or `you` for a person.
    async fn author(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        Ok(engine(ctx)
            .author_name(&self.author_type, self.author_id.as_deref())
            .await?)
    }

    /// The run that wrote it, for an agent's summary, question or verdict.
    async fn run(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Run>> {
        let Some(run_id) = self.run_id else {
            return Ok(None);
        };
        Ok(RunService::new(&engine(ctx).db).find(run_id).await?)
    }

    /// The agents and Lumi the comment named.
    async fn mentions(&self) -> Vec<Mention> {
        serde_json::from_str(&self.mentions).unwrap_or_default()
    }
}

#[ComplexObject]
impl Approval {
    /// The gate flags the human acknowledged when approving this diff.
    async fn flags(&self) -> Vec<String> {
        db::json_list(&self.acknowledged_flags)
    }
}

/// The url a repository is cloned from, checked before it reaches
/// `jj git clone`: a web, ssh, git or file url, an absolute path, or the
/// scp-like `user@host:path` form. Anything starting with `-` would be read as
/// an option, so it is refused even where the clone separates it with `--`.
fn remote_url_to_clone(raw: &str) -> async_graphql::Result<String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(async_graphql::Error::new(
            "attach a repository by its url; Hulahoop clones it from there",
        ));
    }
    let schemes = ["http://", "https://", "ssh://", "git://", "file://"];
    let with_scheme = schemes
        .iter()
        .any(|scheme| url.len() > scheme.len() && url.to_ascii_lowercase().starts_with(scheme));
    let scp_like = url.split_once(':').is_some_and(|(login, path)| {
        login
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('/'))
            && !path.is_empty()
    });
    let plain = !url.starts_with('-') && !url.chars().any(char::is_control);
    if plain && (with_scheme || Path::new(url).is_absolute() || scp_like) {
        Ok(url.to_string())
    } else {
        Err(async_graphql::Error::new(format!(
            "`{url}` is not a repository url Hulahoop can clone: use https://, ssh://, git:// or file://, an absolute path, or user@host:path"
        )))
    }
}

/// Moves a task into a project (taking its repository when it has exactly one)
/// or out of every
/// project (leaving it repo-less). Refused while a run is live: that run is
/// working in the old place and would finish against the new one. The
/// checkout the task had in the old place is deleted by a runner job, and one
/// still queued for the place it moves back to is dropped.
async fn set_issue_project(
    engine: &Engine,
    issue: &Issue,
    project_id: Option<Uuid>,
) -> async_graphql::Result<()> {
    let live = RunService::new(&engine.db).live_on(issue.id).await?;
    if live.is_some() {
        return Err(async_graphql::Error::new(
            "a run is live on this task; cancel it or let it finish before changing the project",
        ));
    }
    let repo_id = match project_id {
        Some(project) => {
            let workspace = ProjectService::new(&engine.db)
                .find(project)
                .await?
                .map(|found| found.workspace_id);
            if workspace != Some(issue.workspace_id) {
                return Err(async_graphql::Error::new(
                    "that project is not in this task's workspace",
                ));
            }
            RepoService::new(&engine.db).sole_of(project).await?
        }
        None => None,
    };
    IssueService::new(&engine.db)
        .move_to(issue.id, project_id, repo_id)
        .await?;
    // A choice made in the old project means nothing in the new one.
    IssueService::new(&engine.db)
        .forget_repo_choice(issue.id)
        .await?;
    // Nor does a split: the task leaves it, and the order closes around it.
    IssueLinkService::new(&engine.db).unlink(issue.id).await?;
    if let Err(error) = engine.queue_cleanup(issue, CLEANUP_MOVED).await {
        tracing::warn!(issue = %issue.id, %error, "could not queue the cleanup of the old checkout");
    }
    let moved = IssueService::new(&engine.db).get(issue.id).await?;
    if let Err(error) = engine.keep_current_checkout(&moved).await {
        tracing::warn!(issue = %issue.id, %error, "could not keep the checkout of the new place");
    }
    Ok(())
}

mod access;
mod agent_activity;
mod comment_resume;
mod link_loader;
mod links;
mod lumi;
mod lumi_questions;
mod proposals;
mod pull_upkeep;
mod reads;
mod ready;
mod release_drafts;
mod release_notes;
mod releases;
mod repository;
mod routines;
mod send_on;
mod splits;
mod stuck;
#[cfg(test)]
pub(crate) mod testing;
mod tool_folders;
mod turn_readings;

#[cfg(test)]
mod tests;
