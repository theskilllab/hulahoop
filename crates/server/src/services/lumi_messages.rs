//! The conversation with Lumi: what a person asked and what Lumi answered,
//! with its quick replies and what it chose not to do.

use crate::db::{now_rfc3339, Db};
use crate::model::LumiMessage;
use crate::services::stored::row_limit;
use anyhow::{anyhow, Result};
use hulahoop_entity::lumi_messages::{ActiveModel, Column, Model};
use hulahoop_entity::prelude::LumiMessages;
use sea_orm::sea_query::SimpleExpr;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use sqlx::SqliteConnection;
use uuid::Uuid;

mod rows;

/// The lists stored beside a reply, each as JSON text, `None` when empty.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReplyLists<'a> {
    /// Quick replies the person can pick.
    pub chips: Option<&'a str>,
    /// What Lumi chose not to do, with its reasons.
    pub skipped: Option<&'a str>,
}

/// A routine's report, as its job's answer.
pub struct Report<'a> {
    pub workspace: Uuid,
    pub body: &'a str,
    /// What Lumi chose not to do, as JSON text.
    pub skipped: Option<&'a str>,
    /// The firing's job.
    pub job: Uuid,
    pub routine: Uuid,
    pub title: &'a str,
}

/// Every read and write of the Lumi conversation. It holds the database;
/// what it returns is plain data.
pub struct LumiMessageService<'a> {
    db: &'a Db,
}

impl<'a> LumiMessageService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One message by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<LumiMessage> {
        LumiMessages::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .ok_or_else(|| anyhow!("Lumi message {id} not found"))?
            .try_into()
    }

    /// A workspace's whole conversation, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<LumiMessage>> {
        let rows = LumiMessages::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .order_by_asc(Column::CreatedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?;
        messages(rows)
    }

    /// The last `limit` messages of a workspace's conversation, oldest first:
    /// what Lumi is reminded of when it is asked again.
    pub async fn latest(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<LumiMessage>> {
        self.last(Column::WorkspaceId.eq(workspace_id), limit).await
    }

    /// Store what `asked_by` asked, with what they were looking at, and the
    /// job that answers it.
    pub async fn ask(
        &self,
        workspace_id: Uuid,
        text: &str,
        context: Option<&str>,
        asked_by: Uuid,
        answer_job_id: Uuid,
    ) -> Result<Uuid> {
        let id = Uuid::now_v7();
        let row = ActiveModel {
            id: Set(id),
            workspace_id: Set(workspace_id),
            role: Set("user".to_string()),
            body: Set(text.to_string()),
            context: Set(context.map(str::to_string)),
            created_at: Set(now_rfc3339()),
            asked_by: Set(Some(asked_by)),
            answer_job_id: Set(Some(answer_job_id)),
            ..Default::default()
        };
        LumiMessages::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(id)
    }

    /// Store Lumi's answer to the job `job_id`, inside the transaction that
    /// finishes that job. A job answers once: a second reply for the same job
    /// stores nothing, and the result says whether this one was stored.
    // sqlx: joins the transaction that finishes the runner job (engine/runner_api.rs); moves with runs, part 2 (HUL-44 sub-task 15).
    pub async fn reply_in(
        connection: &mut SqliteConnection,
        workspace_id: Uuid,
        body: &str,
        lists: ReplyLists<'_>,
        job_id: Uuid,
    ) -> Result<bool> {
        let inserted = sqlx::query(
            "insert into lumi_messages (id, workspace_id, role, body, context, created_at, job_id, chips, skipped)
             values (?, ?, 'lumi', ?, null, ?, ?, ?, ?)
             on conflict do nothing",
        )
        .bind(Uuid::now_v7())
        .bind(workspace_id)
        .bind(body)
        .bind(now_rfc3339())
        .bind(job_id)
        .bind(lists.chips)
        .bind(lists.skipped)
        .execute(connection)
        .await?;
        Ok(inserted.rows_affected() == 1)
    }

    /// Store a routine's report inside the transaction that finishes its
    /// job; `None` when the job already has one.
    // sqlx: joins the transaction that finishes the runner job (engine/runner_api.rs); moves with runs, part 2 (HUL-44 sub-task 15).
    pub async fn report_in(
        connection: &mut SqliteConnection,
        report: Report<'_>,
    ) -> Result<Option<Uuid>> {
        let id = Uuid::now_v7();
        let inserted = sqlx::query(
            "insert into lumi_messages (id, workspace_id, role, body, context, created_at, job_id, skipped, routine_id, title)
             values (?, ?, 'lumi', ?, null, ?, ?, ?, ?, ?)
             on conflict do nothing",
        )
        .bind(id)
        .bind(report.workspace)
        .bind(report.body)
        .bind(now_rfc3339())
        .bind(report.job)
        .bind(report.skipped)
        .bind(report.routine)
        .bind(report.title)
        .execute(connection)
        .await?;
        Ok((inserted.rows_affected() == 1).then_some(id))
    }

    /// A routine's last `limit` reports, oldest first.
    pub async fn reports_of(&self, routine: Uuid, limit: i64) -> Result<Vec<LumiMessage>> {
        self.last(Column::RoutineId.eq(routine), limit).await
    }

    /// The last `limit` messages that match `which`, oldest first.
    async fn last(&self, which: SimpleExpr, limit: i64) -> Result<Vec<LumiMessage>> {
        let mut rows = LumiMessages::find()
            .filter(which)
            .order_by_desc(Column::CreatedAt)
            .order_by_desc(Column::Id)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?;
        // Newest first to take the last `limit`; ids are unique, so the
        // reverse is exactly oldest first.
        rows.reverse();
        messages(rows)
    }
}

fn messages(rows: Vec<Model>) -> Result<Vec<LumiMessage>> {
    rows.into_iter().map(LumiMessage::try_from).collect()
}

#[cfg(test)]
mod tests;
