//! Rows the links service reads, turned into what it hands out.

use super::{Member, Sibling};
use sea_orm::FromQueryResult;
use uuid::Uuid;

/// A member of a split as `members` reads it.
#[derive(FromQueryResult)]
pub(super) struct MemberRow {
    id: Uuid,
    key: String,
    title: String,
    status: String,
    repo_name: Option<String>,
    pr_number: Option<i64>,
    pr_url: Option<String>,
    settled: bool,
    created_at: String,
}

impl From<MemberRow> for Member {
    /// The merge order is left at 0 for the split to fill in.
    fn from(row: MemberRow) -> Self {
        Member {
            sibling: Sibling {
                id: row.id,
                key: row.key,
                title: row.title,
                status: row.status,
                repo_name: row.repo_name,
                merge_order: 0,
                pr_number: row.pr_number,
                pr_url: row.pr_url,
                settled: row.settled,
            },
            created_at: row.created_at,
        }
    }
}
