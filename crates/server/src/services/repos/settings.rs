//! Who set a repository's environment and each of its two commands, and the
//! edit through which a person corrects them.

use super::{cache_variables, RepoService};
use crate::db::now_rfc3339;
use anyhow::{bail, Result};
use async_graphql::SimpleObject;
use chrono::{DateTime, Utc};
use hulahoop_core::environment;
use sqlx::{AssertSqlSafe, SqliteConnection};
use uuid::Uuid;

/// The longest command a person may set, in bytes.
pub const COMMAND_LIMIT: usize = 4096;

/// Who set one of a repository's recorded values, and when.
///
/// The rule every write by a run keeps: a field whose recording is
/// [`Recording::by_person`] is never written by a run, however often it runs.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject, sqlx::FromRow)]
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

    fn column(self) -> &'static str {
        match self {
            Field::Environment => "environment",
            Field::Setup => "setup_command",
            Field::Format => "format_command",
            Field::CacheVariables => "cache_variables",
        }
    }
}

impl RepoService<'_> {
    /// Who set each recorded value of a repository, environment first. A field
    /// that has no recording was never recorded.
    pub async fn recordings(&self, repo_id: Uuid) -> Result<Vec<Recording>> {
        Ok(sqlx::query_as::<_, Recording>(
            "select rr.field, rr.set_by, u.name as person, a.name as agent, i.issue_key,
                    rr.run_id, rr.set_at
             from repo_recordings rr
             left join users u on u.id = rr.user_id
             left join runs r on r.id = rr.run_id
             left join agents a on a.id = r.agent_id
             left join issues i on i.id = r.issue_id
             where rr.repo_id = ?
             order by case rr.field when 'environment' then 0 when 'setup' then 1
                                    when 'format' then 2 else 3 end",
        )
        .bind(repo_id)
        .fetch_all(&self.db.pool)
        .await?)
    }

    /// A person sets the fields `edit` names. A field is written, and recorded
    /// as theirs, only when its value changes or nothing recorded it yet, so
    /// saving a value unchanged does not take it from the run that found it.
    pub async fn set_by_person(&self, repo_id: Uuid, user_id: Uuid, edit: Edit) -> Result<()> {
        let changes = checked(edit)?;
        let mut tx = self.db.pool.begin().await?;
        for (field, value) in changes {
            if is_recorded_as(&mut tx, repo_id, field, &value).await? {
                continue;
            }
            write_value(&mut tx, repo_id, field, &value).await?;
            sqlx::query(
                "insert into repo_recordings (repo_id, field, set_by, user_id, run_id, set_at)
                 values (?, ?, 'person', ?, null, ?)
                 on conflict(repo_id, field) do update set set_by = 'person',
                   user_id = excluded.user_id, run_id = null, set_at = excluded.set_at",
            )
            .bind(repo_id)
            .bind(field.name())
            .bind(user_id)
            .bind(now_rfc3339())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Write `field` as `run_id` found it and record it as that run's, unless a
/// person set it. The value a person set, when one did and it was kept.
pub(super) async fn replace_by_run(
    connection: &mut SqliteConnection,
    repo_id: Uuid,
    field: Field,
    value: &str,
    run_id: Uuid,
) -> Result<Option<String>> {
    let claimed = sqlx::query(
        "insert into repo_recordings (repo_id, field, set_by, user_id, run_id, set_at)
         values (?, ?, 'run', null, ?, ?)
         on conflict(repo_id, field) do update set set_by = 'run', user_id = null,
           run_id = excluded.run_id, set_at = excluded.set_at
         where repo_recordings.set_by != 'person'",
    )
    .bind(repo_id)
    .bind(field.name())
    .bind(run_id)
    .bind(now_rfc3339())
    .execute(&mut *connection)
    .await?
    .rows_affected()
        == 1;
    if claimed {
        write_value(connection, repo_id, field, value).await?;
        return Ok(None);
    }
    let kept: Option<String> = sqlx::query_scalar(AssertSqlSafe(format!(
        "select {} from repos where id = ?",
        field.column()
    )))
    .bind(repo_id)
    .fetch_one(&mut *connection)
    .await?;
    Ok(Some(kept.unwrap_or_default()))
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
async fn is_recorded_as(
    connection: &mut SqliteConnection,
    repo_id: Uuid,
    field: Field,
    value: &str,
) -> Result<bool> {
    let recorded: Option<i64> =
        sqlx::query_scalar("select 1 from repo_recordings where repo_id = ? and field = ?")
            .bind(repo_id)
            .bind(field.name())
            .fetch_optional(&mut *connection)
            .await?;
    if recorded.is_none() {
        return Ok(false);
    }
    let stored: Option<String> = sqlx::query_scalar(AssertSqlSafe(format!(
        "select {} from repos where id = ?",
        field.column()
    )))
    .bind(repo_id)
    .fetch_one(&mut *connection)
    .await?;
    Ok(stored.as_deref() == Some(value))
}

async fn write_value(
    connection: &mut SqliteConnection,
    repo_id: Uuid,
    field: Field,
    value: &str,
) -> Result<()> {
    // The column comes from `Field`, never from the caller.
    sqlx::query(AssertSqlSafe(format!(
        "update repos set {} = ? where id = ?",
        field.column()
    )))
    .bind(value)
    .bind(repo_id)
    .execute(connection)
    .await?;
    Ok(())
}
