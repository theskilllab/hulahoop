//! A repository's onboarding: what its onboarding run records, the proof the
//! run did, and the mark that lets the repository's other tasks start.

use super::settings::{self, Field};
use super::RepoService;
use crate::db::now_rfc3339;
use anyhow::Result;
use hulahoop_entity::prelude::{Issues, RepoRecordings, Repos};
use hulahoop_entity::repo_recordings::Column as Recorded;
use hulahoop_entity::repos::Column;
use hulahoop_entity::{issues, repo_recordings, runs};
use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, Query};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, TransactionTrait,
};
use serde::Serialize;
use uuid::Uuid;

/// What a run found out about how its repository is set up. An empty command
/// means there is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The runner environment's name (`flake`, `host`).
    pub environment: String,
    /// Shell text run before an agent starts.
    pub setup: String,
    /// Shell text run on the tree after an agent ends.
    pub format: String,
    /// Repository-relative files the commands depend on.
    pub files: Vec<String>,
}

/// A value the run found that was not recorded, because a person set the
/// field: the field's name and the value it keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub field: &'static str,
    pub value: String,
}

impl RepoService<'_> {
    /// Mark the repository onboarded, once: its other tasks may start runs.
    pub async fn mark_onboarded(&self, id: Uuid) -> Result<()> {
        Repos::update_many()
            .col_expr(Column::OnboardedAt, Expr::val(now_rfc3339()))
            .filter(Column::Id.eq(id))
            .filter(Column::OnboardedAt.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Fetched repositories with files that have no onboarding task yet.
    pub async fn awaiting_onboarding_task(&self) -> Result<Vec<Uuid>> {
        let has_task = Expr::exists(
            Query::select()
                .expr(Expr::val(1))
                .from(Issues)
                .and_where(
                    Expr::col((Issues, issues::Column::OnboardsRepoId)).equals((Repos, Column::Id)),
                )
                .to_owned(),
        );
        Ok(Repos::find()
            .select_only()
            .column(Column::Id)
            .filter(Column::FetchedAt.is_not_null())
            .filter(Column::BaseEmpty.eq(0))
            .filter(has_task.not())
            .order_by_asc(Column::CreatedAt)
            .into_tuple()
            .all(&self.db.orm)
            .await?)
    }

    /// Record what run `run_id` found, replacing what an earlier run or the
    /// upgrade recorded. A field a person set is kept, and returned. The
    /// commands' files are written unless both commands were kept.
    pub async fn record_found(&self, id: Uuid, found: &Found, run_id: Uuid) -> Result<Vec<Kept>> {
        let values = [
            (Field::Environment, found.environment.clone()),
            (
                Field::Setup,
                settings::cleaned_command(Field::Setup, &found.setup)?,
            ),
            (
                Field::Format,
                settings::cleaned_command(Field::Format, &found.format)?,
            ),
        ];
        let tx = self.db.orm.begin().await?;
        let mut kept = Vec::new();
        for (field, value) in values {
            if let Some(value) = settings::replace_by_run(&tx, id, field, &value, run_id).await? {
                kept.push(Kept {
                    field: field.name(),
                    value,
                });
            }
        }
        let commands_kept = kept
            .iter()
            .filter(|kept| kept.field != "environment")
            .count();
        if commands_kept < 2 {
            Repos::update_many()
                .col_expr(Column::CommandFiles, Expr::val(found.files.join("\n")))
                .col_expr(Column::CommandsRecordedAt, Expr::val(now_rfc3339()))
                .filter(Column::Id.eq(id))
                .exec(&tx)
                .await?;
        }
        tx.commit().await?;
        Ok(kept)
    }

    /// Whether the environment and both commands each carry a recording that
    /// is a person's or a run's of task `issue_id`: the proof that the task's
    /// onboarding run recorded them.
    pub async fn recorded_for_task(&self, repo_id: Uuid, issue_id: Uuid) -> Result<bool> {
        let by_whom = Condition::any().add(Recorded::SetBy.eq("person")).add(
            Condition::all()
                .add(Recorded::SetBy.eq("run"))
                .add(runs::Column::IssueId.eq(issue_id)),
        );
        let proven: Option<i64> = RepoRecordings::find()
            .select_only()
            .expr(Expr::col(Asterisk).count())
            .join(JoinType::LeftJoin, repo_recordings::Relation::Runs.def())
            .filter(Recorded::RepoId.eq(repo_id))
            .filter(Recorded::Field.is_in(["environment", "setup", "format"]))
            .filter(by_whom)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(proven == Some(3))
    }
}
