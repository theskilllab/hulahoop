//! The conversation with Lumi: what a person asked and what Lumi answered,
//! with its quick replies and what it chose not to do.

use crate::db::{now_rfc3339, Db};
use crate::model::LumiMessage;
use anyhow::{anyhow, Result};
use sqlx::SqliteConnection;
use uuid::Uuid;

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
        sqlx::query_as::<_, LumiMessage>("select * from lumi_messages where id = ?")
            .bind(id)
            .fetch_optional(&self.db.pool)
            .await?
            .ok_or_else(|| anyhow!("Lumi message {id} not found"))
    }

    /// A workspace's whole conversation, oldest first.
    pub async fn list(&self, workspace_id: Uuid) -> Result<Vec<LumiMessage>> {
        Ok(sqlx::query_as::<_, LumiMessage>(
            "select * from lumi_messages where workspace_id = ? order by created_at, id",
        )
        .bind(workspace_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// The last `limit` messages of a workspace's conversation, oldest first:
    /// what Lumi is reminded of when it is asked again.
    pub async fn latest(&self, workspace_id: Uuid, limit: i64) -> Result<Vec<LumiMessage>> {
        Ok(sqlx::query_as::<_, LumiMessage>(
            "select * from (select * from lumi_messages where workspace_id = ?
             order by created_at desc, id desc limit ?) order by created_at, id",
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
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
        sqlx::query(
            "insert into lumi_messages (id, workspace_id, role, body, context, created_at, asked_by, answer_job_id)
             values (?, ?, 'user', ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(text)
        .bind(context)
        .bind(now_rfc3339())
        .bind(asked_by)
        .bind(answer_job_id)
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Store Lumi's answer to the job `job_id`, inside the transaction that
    /// finishes that job. A job answers once: a second reply for the same job
    /// stores nothing, and the result says whether this one was stored.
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
        Ok(sqlx::query_as::<_, LumiMessage>(
            "select * from (select * from lumi_messages where routine_id = ?
             order by created_at desc, id desc limit ?) order by created_at, id",
        )
        .bind(routine)
        .bind(limit)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests;
