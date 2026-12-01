//! Milestones: a named body of work in a workspace, with an optional date.

use crate::db::Db;
use crate::model::Milestone;
use anyhow::{anyhow, bail, Result};
use uuid::Uuid;

/// One milestone by id, or `None` when there is none.
pub async fn find(db: &Db, id: Uuid) -> Result<Option<Milestone>> {
    Ok(
        sqlx::query_as::<_, Milestone>("select * from milestones where id = ?")
            .bind(id)
            .fetch_optional(&db.pool)
            .await?,
    )
}

/// One milestone by id. A missing one is an error, for callers that were
/// handed the id and cannot go on without it.
pub async fn get(db: &Db, id: Uuid) -> Result<Milestone> {
    find(db, id)
        .await?
        .ok_or_else(|| anyhow!("milestone {id} not found"))
}

/// A workspace's milestones, oldest first.
pub async fn list(db: &Db, workspace_id: Uuid) -> Result<Vec<Milestone>> {
    Ok(sqlx::query_as::<_, Milestone>(
        "select * from milestones where workspace_id = ? order by created_at",
    )
    .bind(workspace_id)
    .fetch_all(&db.pool)
    .await?)
}

/// A new, open milestone. The title is what people refer to it by, so a
/// title too short to tell milestones apart is refused.
pub async fn create(
    db: &Db,
    workspace_id: Uuid,
    project_id: Option<Uuid>,
    title: String,
    body: String,
    target_date: Option<String>,
) -> Result<Milestone> {
    let title = title.trim().to_string();
    if title.len() < 3 {
        bail!("a milestone needs a title, so it can be referred to later");
    }
    let id = Uuid::now_v7();
    let now = crate::db::now_rfc3339();
    sqlx::query(
        "insert into milestones (id, workspace_id, project_id, title, body, status, target_date, created_at, updated_at)
         values (?, ?, ?, ?, ?, 'open', ?, ?, ?)",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(project_id)
    .bind(&title)
    .bind(&body)
    .bind(&target_date)
    .bind(&now)
    .bind(&now)
    .execute(&db.pool)
    .await?;
    get(db, id).await
}

/// Change a milestone. A field left as `None` keeps its value, so a date
/// cannot be cleared this way.
pub async fn update(
    db: &Db,
    id: Uuid,
    title: Option<String>,
    body: Option<String>,
    status: Option<String>,
    target_date: Option<String>,
) -> Result<Milestone> {
    let milestone = get(db, id).await?;
    let status = status.unwrap_or(milestone.status);
    if !matches!(status.as_str(), "open" | "closed") {
        bail!("a milestone is open or closed");
    }
    sqlx::query(
        "update milestones set title = ?, body = ?, status = ?, target_date = ?, updated_at = ? where id = ?",
    )
    .bind(title.unwrap_or(milestone.title))
    .bind(body.unwrap_or(milestone.body))
    .bind(&status)
    .bind(target_date.or(milestone.target_date))
    .bind(crate::db::now_rfc3339())
    .bind(id)
    .execute(&db.pool)
    .await?;
    get(db, id).await
}

#[cfg(test)]
mod tests;
