//! Routine firings: every read and write of the `routine_firings` table.

use super::stamp;
use crate::db::Db;
use crate::routines::routine::RoutineFiring;
use crate::services::stored::row_limit;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use hulahoop_entity::prelude::RoutineFirings;
use hulahoop_entity::routine_firings::{ActiveModel, Column};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use uuid::Uuid;

/// Every read and write of a routine's firings. It holds the database; what
/// it returns is plain data.
pub struct RoutineFiringService<'a> {
    db: &'a Db,
}

impl<'a> RoutineFiringService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One firing; a missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<RoutineFiring> {
        RoutineFirings::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(RoutineFiring::try_from)
            .transpose()?
            .ok_or_else(|| anyhow!("routine firing {id} not found"))
    }

    /// A routine's firings, newest first.
    pub async fn of_routine(&self, routine: Uuid, limit: i64) -> Result<Vec<RoutineFiring>> {
        RoutineFirings::find()
            .filter(Column::RoutineId.eq(routine))
            .order_by_desc(Column::StartedAt)
            .order_by_desc(Column::Id)
            .limit(row_limit(limit))
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(RoutineFiring::try_from)
            .collect()
    }

    /// The routine's running firing, if one is.
    pub async fn running_of(&self, routine: Uuid) -> Result<Option<RoutineFiring>> {
        RoutineFirings::find()
            .filter(Column::RoutineId.eq(routine))
            .filter(Column::Status.eq("running"))
            .one(&self.db.orm)
            .await?
            .map(RoutineFiring::try_from)
            .transpose()
    }

    /// Store a `running` firing; false when another of the routine runs. The
    /// unique index on the running row decides, so two ticks cannot both win.
    pub async fn start(&self, firing: &RoutineFiring) -> Result<bool> {
        self.insert(firing, true).await
    }

    /// Store a firing that is already over (`skipped` or `failed`).
    pub async fn record(&self, firing: &RoutineFiring) -> Result<()> {
        self.insert(firing, false).await?;
        Ok(())
    }

    /// End a running firing as `failed` outside any transaction: its job
    /// could not be queued.
    pub async fn fail(&self, id: Uuid, reason: &str, at: DateTime<Utc>) -> Result<()> {
        RoutineFirings::update_many()
            .col_expr(Column::Status, Expr::val("failed"))
            .col_expr(Column::Reason, Expr::val(reason))
            .col_expr(Column::FinishedAt, Expr::val(stamp(at)))
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq("running"))
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// The running firing `id`, read inside `connection`'s transaction.
    pub async fn running_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
    ) -> Result<Option<RoutineFiring>> {
        RoutineFirings::find()
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq("running"))
            .one(connection)
            .await?
            .map(RoutineFiring::try_from)
            .transpose()
    }

    /// End a running firing, inside `connection`'s transaction; false when it
    /// was not running.
    pub async fn finish_in<C: ConnectionTrait>(
        connection: &C,
        id: Uuid,
        status: &str,
        reason: Option<&str>,
        message: Option<Uuid>,
    ) -> Result<bool> {
        let updated = RoutineFirings::update_many()
            .col_expr(Column::Status, Expr::val(status))
            .col_expr(Column::Reason, Expr::val(reason.map(str::to_string)))
            .col_expr(Column::MessageId, Expr::val(message))
            .col_expr(Column::FinishedAt, Expr::val(stamp(Utc::now())))
            .filter(Column::Id.eq(id))
            .filter(Column::Status.eq("running"))
            .exec(connection)
            .await?;
        Ok(updated.rows_affected == 1)
    }

    /// Running firings started before `before`.
    pub async fn stuck(&self, before: DateTime<Utc>) -> Result<Vec<RoutineFiring>> {
        RoutineFirings::find()
            .filter(Column::Status.eq("running"))
            .filter(Column::StartedAt.lt(stamp(before)))
            .order_by_asc(Column::StartedAt)
            .order_by_asc(Column::Id)
            .all(&self.db.orm)
            .await?
            .into_iter()
            .map(RoutineFiring::try_from)
            .collect()
    }

    /// Store a firing; with `once`, a conflict skips it, untargeted, so the
    /// unique index on the running row decides and not only the primary key.
    async fn insert(&self, firing: &RoutineFiring, once: bool) -> Result<bool> {
        let row = ActiveModel {
            id: Set(firing.id),
            routine_id: Set(firing.routine_id),
            workspace_id: Set(firing.workspace_id),
            trigger: Set(firing.trigger.clone()),
            status: Set(firing.status.clone()),
            reason: Set(firing.reason.clone()),
            job_id: Set(firing.job_id),
            message_id: Set(firing.message_id),
            due_at: Set(stamp(firing.due_at)),
            started_at: Set(stamp(firing.started_at)),
            finished_at: Set(firing.finished_at.map(stamp)),
        };
        let mut insert = RoutineFirings::insert(row);
        if once {
            insert = insert.on_conflict(OnConflict::new().do_nothing().to_owned());
        }
        let inserted = insert.exec_without_returning(&self.db.orm).await?;
        Ok(inserted == 1)
    }
}
