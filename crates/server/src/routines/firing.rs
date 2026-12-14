//! A routine firing: a `lumi` runner job asked as the routine's person, and
//! its answer posted as the routine's report.

use crate::engine::Engine;
use crate::lumi::answer::answer_body;
use crate::lumi::{LUMI_PROMPT, NO_HARNESS, NO_REPOSITORY};
use crate::routines::briefing::{firing_message, report_title, Briefing};
use crate::routines::routine::{Routine, RoutineFiring};
use crate::services::lumi_messages::Report;
use crate::services::{
    LumiMessageService, RepoService, RoutineFiringService, RunnerJobService, UserService,
    WorkspaceService,
};
use anyhow::{bail, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

/// How many earlier reports ride in a firing's message.
const EARLIER_REPORTS: i64 = 3;

const STILL_RUNNING: &str = "the previous firing was still running";
const PERSON_GONE: &str = "the person this routine acts for is gone";
const EMPTY_REPLY: &str = "Lumi answered with nothing";

/// What made a routine fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Its time came.
    Schedule,
    /// A person asked for it now.
    RunNow,
}

impl Trigger {
    /// The trigger as `routine_firings.trigger` holds it.
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Schedule => "schedule",
            Trigger::RunNow => "run_now",
        }
    }
}

/// A firing's job, ready to queue: the repository whose dev shell runs it
/// and its payload.
struct FiringJob {
    repo: Uuid,
    payload: Value,
}

impl Engine {
    /// Fire routine `id` now, at `by`'s request, active or stopped. Refused
    /// while a firing of it is running. It acts for the routine's person, not
    /// for `by`, and leaves the next scheduled run where it is.
    pub async fn run_routine_now(&self, id: Uuid, by: Uuid) -> Result<RoutineFiring> {
        let routine = self.routine_of(id, by).await?;
        let now = Utc::now();
        self.fire(&routine, Trigger::RunNow, now, now).await
    }

    /// Fire `routine` for the time `due_at`, at `now`. A firing that cannot
    /// start is kept as `failed` with its reason; only Run now while one is
    /// running is an error.
    pub(crate) async fn fire(
        &self,
        routine: &Routine,
        trigger: Trigger,
        due_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<RoutineFiring> {
        let service = RoutineFiringService::new(&self.db);
        let mut firing = RoutineFiring {
            id: Uuid::now_v7(),
            routine_id: routine.id,
            workspace_id: routine.workspace_id,
            trigger: trigger.as_str().into(),
            status: "running".into(),
            reason: None,
            job_id: None,
            message_id: None,
            due_at,
            started_at: now,
            finished_at: None,
        };
        if service.running_of(routine.id).await?.is_some() {
            return self.busy(routine, firing, now).await;
        }
        let job = match self.firing_job(routine, firing.id, now).await? {
            Ok(job) => job,
            Err(reason) => return self.ended(firing, "failed", &reason, now).await,
        };
        // The job's id is on the row before the job exists, so a firing whose
        // job was never queued can still be found and ended.
        let job_id = Uuid::now_v7();
        firing.job_id = Some(job_id);
        if !service.start(&firing).await? {
            firing.job_id = None;
            return self.busy(routine, firing, now).await;
        }
        let queued = RunnerJobService::new(&self.db)
            .queue_as(job_id, job.repo, None, "lumi", job.payload)
            .await;
        if let Err(error) = queued {
            service.fail(firing.id, &error.to_string(), now).await?;
            return service.get(firing.id).await;
        }
        Ok(firing)
    }

    /// The runner finished a firing's job: post its reply as the routine's
    /// report, or keep the firing as failed. Runs inside `complete_job`'s
    /// transaction, so every write goes through `tx`.
    pub(crate) async fn routine_complete(
        &self,
        job_id: Uuid,
        job_payload: &Value,
        result: &Value,
        error: Option<&str>,
        tx: &mut Transaction<'_, Sqlite>,
    ) -> Result<()> {
        let routine = &job_payload["routine"];
        let Some(firing_id) = routine["firing_id"]
            .as_str()
            .and_then(|raw| Uuid::parse_str(raw).ok())
        else {
            return Ok(());
        };
        let Some(firing) = RoutineFiringService::running_in(tx, firing_id).await? else {
            return Ok(());
        };
        let finish = RoutineFiringService::finish_in;
        if let Some(error) = error {
            finish(tx, firing.id, "failed", Some(error), None).await?;
            return Ok(());
        }
        let reply = result["reply"].as_str().unwrap_or_default();
        if reply.trim().is_empty() {
            finish(tx, firing.id, "failed", Some(EMPTY_REPLY), None).await?;
            return Ok(());
        }
        let answer = answer_body(result)?;
        let report = Report {
            workspace: firing.workspace_id,
            body: &answer.body,
            skipped: answer.skipped.as_deref(),
            job: job_id,
            routine: firing.routine_id,
            title: routine["title"].as_str().unwrap_or_default(),
        };
        if let Some(message) = LumiMessageService::report_in(tx, report).await? {
            finish(tx, firing.id, "sent", None, Some(message)).await?;
        }
        Ok(())
    }

    /// Another firing of the routine runs: a scheduled one is kept as
    /// skipped, Run now is refused.
    async fn busy(
        &self,
        routine: &Routine,
        firing: RoutineFiring,
        now: DateTime<Utc>,
    ) -> Result<RoutineFiring> {
        if firing.trigger == Trigger::RunNow.as_str() {
            bail!("{} is still running; wait for it to finish", routine.name);
        }
        self.ended(firing, "skipped", STILL_RUNNING, now).await
    }

    /// Store `firing` as already over, with why.
    async fn ended(
        &self,
        mut firing: RoutineFiring,
        status: &str,
        reason: &str,
        now: DateTime<Utc>,
    ) -> Result<RoutineFiring> {
        firing.status = status.into();
        firing.reason = Some(reason.into());
        firing.finished_at = Some(now);
        RoutineFiringService::new(&self.db).record(&firing).await?;
        Ok(firing)
    }

    /// The job that asks Lumi the routine's prompt as its person, or why the
    /// firing cannot start.
    async fn firing_job(
        &self,
        routine: &Routine,
        firing: Uuid,
        now: DateTime<Utc>,
    ) -> Result<Result<FiringJob, String>> {
        let workspace_id = routine.workspace_id;
        let person = match routine.created_by {
            Some(id) => UserService::new(&self.db).find(id).await?.map(|u| (id, u)),
            None => None,
        };
        let Some((person, user)) = person else {
            return Ok(Err(PERSON_GONE.into()));
        };
        if !self.is_member(workspace_id, person).await? {
            return Ok(Err(format!(
                "{} is no longer a member of this workspace, and the routine acts for them",
                user.name
            )));
        }
        let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
        let (Some(harness), Some(model)) = (workspace.lumi_harness, workspace.lumi_model) else {
            return Ok(Err(NO_HARNESS.into()));
        };
        let repo = RepoService::new(&self.db)
            .oldest_in_workspace(workspace_id)
            .await?;
        let Some(repo) = repo else {
            return Ok(Err(NO_REPOSITORY.into()));
        };
        let zone = self.time_zone_of(workspace_id).await?;
        let title = report_title(&routine.name, now, zone);
        let earlier: Vec<(String, String)> = LumiMessageService::new(&self.db)
            .reports_of(routine.id, EARLIER_REPORTS)
            .await?
            .into_iter()
            .map(|report| (report.title.unwrap_or_default(), report.body))
            .collect();
        let message = firing_message(&Briefing {
            name: &routine.name,
            schedule: &routine.schedule()?.told(),
            person: &user.name,
            now,
            zone,
            prompt: &routine.prompt,
            earlier: &earlier,
        });
        let snapshot = self.lumi_snapshot(workspace_id, person).await?;
        let mut system_prompt = format!(
            "{LUMI_PROMPT}\n\n## Workspace snapshot\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&snapshot)?
        );
        let (section, notes) = self
            .lumi_notes_or_none(workspace_id, person, &routine.prompt, None)
            .await;
        system_prompt.push_str(&section);
        let payload = json!({
            "workspace_id": workspace_id,
            "adapter": harness,
            "model": model,
            "system_prompt": system_prompt,
            "message": message,
            "history": [],
            "issue_id": null,
            "asked_by": person,
            "routine": {"id": routine.id, "firing_id": firing, "title": title},
            "notes": notes,
        });
        Ok(Ok(FiringJob { repo, payload }))
    }
}
