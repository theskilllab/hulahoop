//! A stored comment row turned into what the service hands out.

use super::Said;
use crate::model::Comment;
use crate::services::stored::stored_time;
use anyhow::Result;
use hulahoop_entity::comments::Model;

impl TryFrom<Model> for Comment {
    type Error = anyhow::Error;

    fn try_from(row: Model) -> Result<Self> {
        Ok(Comment {
            created_at: stored_time(&row.created_at, "a comment's created_at")?,
            id: row.id,
            issue_id: row.issue_id,
            author_type: row.author_type,
            author_id: row.author_id,
            body: row.body,
            pinned: row.pinned != 0,
            run_id: row.run_id,
            answers_comment_id: row.answers_comment_id,
            mentions: row.mentions,
            replies_to_comment_id: row.replies_to_comment_id,
        })
    }
}

impl From<Model> for Said {
    fn from(row: Model) -> Self {
        Said {
            id: row.id,
            author_type: row.author_type,
            author_id: row.author_id,
            body: row.body,
            pinned: row.pinned != 0,
            created_at: row.created_at,
            replies_to_comment_id: row.replies_to_comment_id,
        }
    }
}
