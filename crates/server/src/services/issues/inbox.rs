//! What the push watcher reads of a workspace: the tasks that may wait in its
//! Inbox, with the facts the Inbox rule decides on, and which tasks are open.

use super::IssueService;
use crate::services::issue_links::sub_task_link;
use anyhow::Result;
use hulahoop_entity::prelude::{Comments, IssueLinks, Issues};
use hulahoop_entity::{comments, issues};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ColumnTrait, Condition, EntityTrait, JoinType, QueryFilter, QuerySelect};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const CLOSED: [&str; 2] = ["done", "cancelled"];

/// A task that may wait in the Inbox, as the Inbox rule reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waits {
    pub id: Uuid,
    pub status: String,
    /// It remembers the status it left when it was blocked.
    pub left_a_status: bool,
    pub pinned: bool,
    /// Who wrote the pinned comment: `agent`, `user`, `server` and so on.
    pub pinned_author: Option<String>,
    pub is_parent: bool,
    /// Lumi has an open question for the person on it.
    pub lumi_asks: bool,
}

type WaitsRow = (
    Uuid,
    String,
    Option<String>,
    Option<Uuid>,
    Option<String>,
    bool,
    Option<Uuid>,
);

impl IssueService<'_> {
    /// The workspace's tasks in review, blocked, or open with Lumi's question.
    pub async fn waiting_in(&self, workspace_id: Uuid) -> Result<Vec<Waits>> {
        // The pinned comment has no foreign key, so the schema gives no
        // relation for it; the generated one is Lumi's question.
        let pinned = Issues::belongs_to(Comments)
            .from(issues::Column::PinnedCommentId)
            .to(comments::Column::Id);
        let sub_task = Query::select()
            .expr(Expr::val(1))
            .from(IssueLinks)
            .cond_where(sub_task_link(Expr::col((Issues, issues::Column::Id))))
            .to_owned();
        let asks = Condition::all()
            .add(issues::Column::LumiQuestionId.is_not_null())
            .add(issues::Column::Status.is_not_in(CLOSED));
        let rows: Vec<WaitsRow> = Issues::find()
            .select_only()
            .column(issues::Column::Id)
            .column(issues::Column::Status)
            .column(issues::Column::StatusBeforeBlocked)
            .column(issues::Column::PinnedCommentId)
            .column(comments::Column::AuthorType)
            .expr(Expr::exists(sub_task))
            .column(issues::Column::LumiQuestionId)
            .join(JoinType::LeftJoin, pinned.into())
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(
                Condition::any()
                    .add(issues::Column::Status.is_in(["in_review", "blocked"]))
                    .add(asks),
            )
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().map(waits).collect())
    }

    /// The ids of the workspace's tasks that are neither done nor cancelled.
    pub async fn unfinished_ids(&self, workspace_id: Uuid) -> Result<HashSet<Uuid>> {
        let ids: Vec<Uuid> = Issues::find()
            .select_only()
            .column(issues::Column::Id)
            .filter(issues::Column::WorkspaceId.eq(workspace_id))
            .filter(issues::Column::Status.is_not_in(CLOSED))
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(ids.into_iter().collect())
    }

    /// The status of each task named that still exists.
    pub async fn statuses_of(&self, ids: &[Uuid]) -> Result<HashMap<Uuid, String>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(Uuid, String)> = Issues::find()
            .select_only()
            .column(issues::Column::Id)
            .column(issues::Column::Status)
            .filter(issues::Column::Id.is_in(ids.iter().copied()))
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        Ok(rows.into_iter().collect())
    }
}

fn waits(row: WaitsRow) -> Waits {
    let (id, status, left, pinned, pinned_author, is_parent, lumi) = row;
    Waits {
        id,
        status,
        left_a_status: left.is_some(),
        pinned: pinned.is_some(),
        pinned_author,
        is_parent,
        lumi_asks: lumi.is_some(),
    }
}
