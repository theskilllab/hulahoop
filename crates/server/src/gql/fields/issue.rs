//! Computed fields of a task.

use crate::effort::Effort;
use crate::engine::{SendOnOffer, StoppedTurn};
use crate::gql::lumi::LumiAction;
use crate::gql::proposals::ProposalOrigin;
use crate::gql::splits::SplitCard;
use crate::gql::stuck::StuckReason;
use crate::gql::{
    comment_resume, engine, links, lumi, lumi_questions, proposals, pull_upkeep, send_on, splits,
    stuck, turn_readings,
};
use crate::model::*;
use crate::pulls::PullRequest;
use crate::repo_choice::RepoChoice;
use crate::services::artifacts::TaskFile;
use crate::services::{
    AgentService, ArtifactService, CommentService, IssueLinkService, IssueService,
    MilestoneService, ProjectService, RepoService, ReviewService, RunService,
};
use crate::splits::Sibling;
use crate::tasks::{Assignee, IssueStats};
use async_graphql::{ComplexObject, Context};
use hulahoop_core::IssueStatus;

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
