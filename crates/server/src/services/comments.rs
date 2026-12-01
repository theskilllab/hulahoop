//! Reading comments on a task.

use crate::db::Db;
use crate::model::Comment;
use anyhow::Result;
use uuid::Uuid;

/// One comment by id, or `None` when it is gone.
pub async fn find(db: &Db, id: Uuid) -> Result<Option<Comment>> {
    Ok(
        sqlx::query_as::<_, Comment>("select * from comments where id = ?")
            .bind(id)
            .fetch_optional(&db.pool)
            .await?,
    )
}
