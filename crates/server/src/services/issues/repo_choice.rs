//! The repository an agent chose for a task, while that choice stands. A
//! task has at most one.

use super::IssueService;
use anyhow::Result;
use hulahoop_entity::agents;
use hulahoop_entity::issue_repo_choices::{ActiveModel, Column};
use hulahoop_entity::prelude::{Agents, IssueRepoChoices};
use sea_orm::sea_query::OnConflict;
use sea_orm::ActiveValue::Set;
use sea_orm::{ColumnTrait, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QuerySelect};
use uuid::Uuid;

/// A choice of repository to record.
pub struct NewRepoChoice<'a> {
    pub issue_id: Uuid,
    pub repo_id: Uuid,
    pub run_id: Uuid,
    pub agent_id: Uuid,
    pub reason: &'a str,
    /// The task's status when the choice was made.
    pub status: &'a str,
    pub at: &'a str,
}

impl IssueService<'_> {
    /// Record the choice of a repository, replacing an earlier one, inside
    /// the transaction that puts the task in that repository. A task has at
    /// most one choice: `issue_id` is the table's only key.
    pub async fn set_repo_choice_in<C: ConnectionTrait>(
        connection: &C,
        choice: NewRepoChoice<'_>,
    ) -> Result<()> {
        let row = ActiveModel {
            issue_id: Set(choice.issue_id),
            repo_id: Set(choice.repo_id),
            run_id: Set(Some(choice.run_id)),
            agent_id: Set(choice.agent_id),
            reason: Set(choice.reason.to_owned()),
            status: Set(choice.status.to_owned()),
            created_at: Set(choice.at.to_owned()),
        };
        IssueRepoChoices::insert(row)
            .on_conflict(
                OnConflict::column(Column::IssueId)
                    .update_columns([
                        Column::RepoId,
                        Column::RunId,
                        Column::AgentId,
                        Column::Reason,
                        Column::Status,
                        Column::CreatedAt,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(connection)
            .await?;
        Ok(())
    }

    /// The repository chosen for a task while it was in `status`, and the
    /// agent that chose it.
    pub async fn repo_choice_made_in(
        &self,
        id: Uuid,
        status: &str,
    ) -> Result<Option<(Uuid, Uuid)>> {
        Ok(IssueRepoChoices::find()
            .select_only()
            .column(Column::RepoId)
            .column(Column::AgentId)
            .filter(Column::IssueId.eq(id))
            .filter(Column::Status.eq(status))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Who chose a task's repository, why and when: `(agent's name, reason,
    /// time as stored)`. The name is `None` when the agent is gone.
    pub async fn repo_choice(&self, id: Uuid) -> Result<Option<(Option<String>, String, String)>> {
        // No foreign key from agent_id, so the schema gives no relation.
        let agent = IssueRepoChoices::belongs_to(Agents)
            .from(Column::AgentId)
            .to(agents::Column::Id);
        Ok(IssueRepoChoices::find()
            .select_only()
            .column(agents::Column::Name)
            .column(Column::Reason)
            .column(Column::CreatedAt)
            .join(JoinType::LeftJoin, agent.into())
            .filter(Column::IssueId.eq(id))
            .into_tuple()
            .one(&self.db.orm)
            .await?)
    }

    /// Forget the choice of a task's repository.
    pub async fn forget_repo_choice(&self, id: Uuid) -> Result<()> {
        Self::forget_repo_choice_in(&self.db.orm, id).await
    }

    /// Forget the choice inside the transaction that takes the task out of
    /// its repository.
    pub async fn forget_repo_choice_in<C: ConnectionTrait>(connection: &C, id: Uuid) -> Result<()> {
        IssueRepoChoices::delete_many()
            .filter(Column::IssueId.eq(id))
            .exec(connection)
            .await?;
        Ok(())
    }
}
