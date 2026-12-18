//! Who set a repository's environment and each of its two commands, and the
//! edit through which a person corrects them.

use super::rows::RecordingRow;
use super::{cache_variables, RepoService};
use crate::db::now_rfc3339;
use anyhow::{anyhow, bail, Result};
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::environment;
use hulahoop_entity::prelude::{RepoRecordings, Repos};
use hulahoop_entity::repo_recordings::{ActiveModel, Column, Relation};
use hulahoop_entity::{agents, issues, repos, runs, users};
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait, TransactionTrait,
};
use uuid::Uuid;

/// The longest command a person may set, in bytes.
pub const COMMAND_LIMIT: usize = 4096;

/// Who set one of a repository's recorded values, and when.
///
/// The rule every write by a run keeps: a field whose recording is
/// [`Recording::by_person`] is never written by a run, however often it runs.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct Recording {
    /// `environment`, `setup`, `format` or `cache_variables`.
    pub field: String,
    /// `person`, `run`, or `upgrade` for a value recorded before anyone kept
    /// track of who recorded it.
    pub set_by: String,
    /// The person's name, as the members list shows it.
    pub person: Option<String>,
    /// The name of the agent whose run recorded it.
    pub agent: Option<String>,
    /// The key of the task that run worked on.
    pub issue_key: Option<String>,
    pub run_id: Option<Uuid>,
    pub set_at: DateTime<Utc>,
}

impl Recording {
    /// Whether a person set the value, so no run may replace it.
    pub fn by_person(&self) -> bool {
        self.set_by == "person"
    }
}

/// A person's change to a repository's settings. `None` leaves a field alone;
/// an empty command means there is none.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    pub environment: Option<String>,
    pub setup: Option<String>,
    pub format: Option<String>,
    /// Cache variable names, one per line.
    pub cache_variables: Option<String>,
}

/// A field a recording is kept for, and the column of `repos` holding its value.
#[derive(Clone, Copy)]
pub(super) enum Field {
    Environment,
    Setup,
    Format,
    CacheVariables,
}

impl Field {
    pub(super) fn name(self) -> &'static str {
        match self {
            Field::Environment => "environment",
            Field::Setup => "setup",
            Field::Format => "format",
            Field::CacheVariables => "cache_variables",
        }
    }

    fn column(self) -> repos::Column {
        match self {
            Field::Environment => repos::Column::Environment,
            Field::Setup => repos::Column::SetupCommand,
            Field::Format => repos::Column::FormatCommand,
            Field::CacheVariables => repos::Column::CacheVariables,
        }
    }
}

impl RepoService<'_> {
    /// Who set each recorded value of a repository, environment first. A field
    /// that has no recording was never recorded.
    pub async fn recordings(&self, repo_id: Uuid) -> Result<Vec<Recording>> {
        let field_order: Expr = Expr::case(Column::Field.eq("environment"), 0)
            .case(Column::Field.eq("setup"), 1)
            .case(Column::Field.eq("format"), 2)
            .finally(3)
            .into();
        let rows = RepoRecordings::find()
            .select_only()
            .columns([Column::Field, Column::SetBy, Column::RunId, Column::SetAt])
            .column_as(users::Column::Name, "person")
            .column_as(agents::Column::Name, "agent")
            .column_as(issues::Column::IssueKey, "issue_key")
            .join(JoinType::LeftJoin, Relation::Users.def())
            .join(JoinType::LeftJoin, Relation::Runs.def())
            .join(JoinType::LeftJoin, runs::Relation::Agents.def())
            .join(JoinType::LeftJoin, runs::Relation::Issues.def())
            .filter(Column::RepoId.eq(repo_id))
            .order_by_asc(field_order)
            .into_model::<RecordingRow>()
            .all(&self.db.orm)
            .await?;
        rows.into_iter().map(Recording::try_from).collect()
    }

    /// A person sets the fields `edit` names. A field is written, and recorded
    /// as theirs, only when its value changes or nothing recorded it yet, so
    /// saving a value unchanged does not take it from the run that found it.
    pub async fn set_by_person(&self, repo_id: Uuid, user_id: Uuid, edit: Edit) -> Result<()> {
        let changes = checked(edit)?;
        let tx = self.db.orm.begin().await?;
        for (field, value) in changes {
            if is_recorded_as(&tx, repo_id, field, &value).await? {
                continue;
            }
            write_value(&tx, repo_id, field, &value).await?;
            let row = recording(repo_id, field, "person", Some(user_id), None);
            RepoRecordings::insert(row)
                .on_conflict(take_recording())
                .exec_without_returning(&tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Write `field` as `run_id` found it and record it as that run's, unless a
/// person set it. The value a person set, when one did and it was kept.
pub(super) async fn replace_by_run<C: ConnectionTrait>(
    connection: &C,
    repo_id: Uuid,
    field: Field,
    value: &str,
    run_id: Uuid,
) -> Result<Option<String>> {
    // One statement: the claim and the check of a person's recording must
    // not be two, or a person's save between them would be overwritten.
    let unless_person = take_recording()
        .action_and_where(Expr::col((RepoRecordings, Column::SetBy)).ne("person"))
        .to_owned();
    let row = recording(repo_id, field, "run", None, Some(run_id));
    let claimed = RepoRecordings::insert(row)
        .on_conflict(unless_person)
        .exec_without_returning(connection)
        .await?
        == 1;
    if claimed {
        write_value(connection, repo_id, field, value).await?;
        return Ok(None);
    }
    let kept = stored_value(connection, repo_id, field).await?;
    Ok(Some(kept.unwrap_or_default()))
}

/// A recording of `field` by `set_by`, made now.
fn recording(
    repo_id: Uuid,
    field: Field,
    set_by: &str,
    user_id: Option<Uuid>,
    run_id: Option<Uuid>,
) -> ActiveModel {
    ActiveModel {
        repo_id: Set(repo_id),
        field: Set(field.name().to_owned()),
        set_by: Set(set_by.to_owned()),
        user_id: Set(user_id),
        run_id: Set(run_id),
        set_at: Set(now_rfc3339()),
    }
}

/// A new recording of a field replaces the one it has.
fn take_recording() -> OnConflict {
    OnConflict::columns([Column::RepoId, Column::Field])
        .update_columns([Column::SetBy, Column::UserId, Column::RunId, Column::SetAt])
        .to_owned()
}

/// The fields of `edit` a person named, cleaned, or an error naming what is
/// wrong with one of them.
fn checked(edit: Edit) -> Result<Vec<(Field, String)>> {
    let mut changes = Vec::new();
    if let Some(name) = edit.environment {
        if environment::kind(&name).is_none() {
            let known: Vec<&str> = environment::kinds().iter().map(|kind| kind.name).collect();
            bail!(
                "unknown environment `{name}`; it is one of: {}",
                known.join(", ")
            );
        }
        changes.push((Field::Environment, name));
    }
    for (field, command) in [(Field::Setup, edit.setup), (Field::Format, edit.format)] {
        if let Some(command) = command {
            changes.push((field, cleaned_command(field, &command)?));
        }
    }
    if let Some(names) = edit.cache_variables {
        changes.push((Field::CacheVariables, cache_variables::cleaned(&names)?));
    }
    Ok(changes)
}

/// A command as it is stored: Unix line ends, no trailing whitespace.
pub(super) fn cleaned_command(field: Field, command: &str) -> Result<String> {
    let cleaned = command.replace("\r\n", "\n").trim_end().to_string();
    if cleaned.len() > COMMAND_LIMIT {
        bail!(
            "the {} command is longer than {COMMAND_LIMIT} bytes",
            field.name()
        );
    }
    Ok(cleaned)
}

/// Whether `field` already has a recording and holds `value`.
async fn is_recorded_as<C: ConnectionTrait>(
    connection: &C,
    repo_id: Uuid,
    field: Field,
    value: &str,
) -> Result<bool> {
    let recorded: Option<Uuid> = RepoRecordings::find()
        .select_only()
        .column(Column::RepoId)
        .filter(Column::RepoId.eq(repo_id))
        .filter(Column::Field.eq(field.name()))
        .into_tuple()
        .one(connection)
        .await?;
    if recorded.is_none() {
        return Ok(false);
    }
    let stored = stored_value(connection, repo_id, field).await?;
    Ok(stored.as_deref() == Some(value))
}

/// The value `field` holds in the repository. A missing repository is an error.
async fn stored_value<C: ConnectionTrait>(
    connection: &C,
    repo_id: Uuid,
    field: Field,
) -> Result<Option<String>> {
    let stored: Option<Option<String>> = Repos::find_by_id(repo_id)
        .select_only()
        .column(field.column())
        .into_tuple()
        .one(connection)
        .await?;
    stored.ok_or_else(|| anyhow!("repository {repo_id} not found"))
}

async fn write_value<C: ConnectionTrait>(
    connection: &C,
    repo_id: Uuid,
    field: Field,
    value: &str,
) -> Result<()> {
    Repos::update_many()
        .col_expr(field.column(), Expr::val(value))
        .filter(repos::Column::Id.eq(repo_id))
        .exec(connection)
        .await?;
    Ok(())
}
