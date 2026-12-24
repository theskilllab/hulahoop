//! GraphQL surface. Resolvers stay thin: every rule lives in [`crate::engine`],
//! so a mutation and a runner callback cannot disagree about the gate.

use async_graphql::{
    Context, MaybeUndefined, MergedObject, Object, Schema, SchemaBuilder, Subscription, ID,
};
use uuid::Uuid;

use crate::auth::{self, AuthError, CurrentUser};
use crate::changes;
use crate::changes::heartbeat;
use crate::changes::WorkspaceChange;
use crate::engine::Engine;
use crate::engine::{priority as checked_priority, CLEANUP_MOVED};
use crate::model::*;
use crate::pulls::RunDiff;
use crate::release_drafts::ReleaseRead;
use crate::routines::routine::{Routine, RoutineEdit, RoutineFiring};
use crate::services::issues::TextField;
use crate::services::{
    CommentService, IssueLinkService, IssueService, MemberService, ProjectService, RepoService,
    RunService,
};
use crate::tasks::NewIssue;
use async_graphql::dataloader::DataLoader;
use link_loader::LinkLoader;
use links::SubTaskLinked;
use mutation::{
    AgentMutations, ArtifactMutations, ConnectionMutations, CostMutations, ProjectMutations,
    PullRequestMutations, RepositoryMutations, SkillMutations, WorkspaceMutations,
};
use proposals::ProposalOutcome;
use query::{
    PeopleQueries, PullRequestQueries, ReleaseQueries, RunQueries, SetupQueries, TaskQueries,
};
use release_drafts::{NewReleaseInput, ReleaseChangeInput};
use release_notes::{ReleaseNotesWriting, WriteArgs};
use std::sync::Arc;

pub type HulahoopSchema = Schema<Query, Mutation, SubscriptionRoot>;

/// The schema the server serves. A request carries its caller; the schema
/// carries none.
pub fn build_schema(engine: Arc<Engine>) -> HulahoopSchema {
    schema_builder(engine).finish()
}

/// The schema's data, loader and limits, before it is finished.
fn schema_builder(engine: Arc<Engine>) -> SchemaBuilder<Query, Mutation, SubscriptionRoot> {
    let links = DataLoader::new(LinkLoader::new(engine.clone()), tokio::spawn);
    Schema::build(Query::default(), Mutation::default(), SubscriptionRoot)
        .data(engine)
        .data(links)
        .limit_depth(12)
        .limit_complexity(2000)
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

// No doc comment here: the derive would make it the description of `Query`
// in the schema, which has none.
#[derive(MergedObject, Default)]
pub struct Query(
    PeopleQueries,
    SetupQueries,
    TaskQueries,
    RunQueries,
    PullRequestQueries,
    ReleaseQueries,
);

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

// No doc comment here: the derive would make it the description of
// `Mutation` in the schema, which has none.
#[derive(MergedObject, Default)]
pub struct Mutation(
    PullRequestMutations,
    CostMutations,
    ProjectMutations,
    RepositoryMutations,
    WorkspaceMutations,
    SkillMutations,
    AgentMutations,
    ArtifactMutations,
    ConnectionMutations,
    LaterMutations,
);

/// The mutations that have not moved to `gql/mutation/` yet.
#[derive(Default)]
struct LaterMutations;

// The largest resolvers box their future: the generated dispatch over every
// mutation keeps a stack slot per arm in an unoptimised build, so unboxed
// futures add up past a 2 MiB thread stack on macOS.
#[Object]
impl LaterMutations {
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

    async fn clear_run_cap(
        &self,
        ctx: &Context<'_>,
        issue_id: Uuid,
    ) -> async_graphql::Result<Issue> {
        access::task(ctx, issue_id).await?;
        Ok(engine(ctx).clear_run_cap(issue_id).await?)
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
mod fields;
mod link_loader;
mod links;
mod lumi;
mod lumi_questions;
mod mutation;
mod proposals;
mod pull_upkeep;
mod query;
mod reads;
mod ready;
mod release_drafts;
mod release_notes;
mod releases;
mod repository;
mod routines;
mod send_on;
mod socket;
mod splits;
mod stuck;
#[cfg(test)]
pub(crate) mod testing;
mod tool_folders;
mod turn_readings;

pub use socket::{
    serve_websocket, socket_messages, BAD_TOKEN, CLOSE_FORBIDDEN, CLOSE_INIT_TIMEOUT,
    WS_INIT_TIMEOUT,
};

#[cfg(test)]
mod tests;
