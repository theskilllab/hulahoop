//! Tasks. The code and the table call a task an issue.
//!
//! The service is seven files: this one reads a task, `workflow.rs` holds what
//! the workflow writes on a task, `fields.rs` holds what a person does to one,
//! the keys tasks are named by, and the lists, `merges.rs` holds its merge
//! record, `repo_choice.rs` holds the repository an agent chose for it,
//! `lumi_questions.rs` holds Lumi's open question on it, `reads.rs` holds
//! its history and what changed in a workspace, and `inbox.rs` what may wait
//! in a workspace's Inbox.

use crate::db::Db;
use crate::model::Issue;
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::Issues;
use sea_orm::EntityTrait;
use uuid::Uuid;

/// Reads and writes of a task. It holds the database; what it returns is
/// plain data.
pub struct IssueService<'a> {
    db: &'a Db,
}

impl<'a> IssueService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// One task by id, or `None` when there is none.
    pub async fn find(&self, id: Uuid) -> Result<Option<Issue>> {
        Issues::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(Issue::try_from)
            .transpose()
    }

    /// One task by id. A missing one is an error.
    pub async fn get(&self, id: Uuid) -> Result<Issue> {
        self.find(id)
            .await?
            .ok_or_else(|| anyhow!("issue {id} not found"))
    }
}

mod fields;
mod inbox;
mod lumi_questions;
mod merges;
mod onboarding;
mod reads;
mod repo_choice;
mod rows;
mod workflow;

pub use fields::{IssueRecord, TextField};
pub use inbox::Waits;
pub use merges::MissedMerge;
pub use reads::{Moved, Ready, Waiting, OPEN_STATUSES};
pub use repo_choice::NewRepoChoice;

#[cfg(test)]
mod tests;
