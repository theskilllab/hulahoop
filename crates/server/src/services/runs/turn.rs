//! What a run says while it works: the events its runner streams, and the
//! results its agent records through the tools, which are the only way a turn
//! says how it ended.

use super::queue::created_at_of;
use super::{update, RunService};
use crate::db::now_rfc3339;
use anyhow::{anyhow, Result};
use hulahoop_entity::prelude::{RunEvents, RunTurnResults, Runs};
use hulahoop_entity::{run_events, run_turn_results, runs};
use run_turn_results::{ActiveModel, Column};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Func, OnConflict, Order, Query, SelectStatement};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, JoinType, QueryFilter, QueryOrder, QuerySelect,
    RelationTrait,
};
use serde::Serialize;
use uuid::Uuid;

/// What a run recorded through the turn-result tools, read when the turn
/// ends.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TurnResult {
    pub verdict: Option<String>,
    pub question: Option<String>,
    pub commit_title: Option<String>,
    /// The repository the turn chose through `choose_repository`.
    pub repo_id: Option<Uuid>,
    pub repo_reason: Option<String>,
    /// The split into sub-tasks the turn proposed, through `propose_split` or
    /// `choose_repository`'s `others`, as JSON (see `split_proposals.rs`).
    pub split: Option<String>,
    /// The checklist items the turn ticked through `check_item`, as JSON;
    /// applied when the turn ends with a verdict (see `checklists.rs`).
    pub checks: Option<String>,
    /// The earlier agent the turn returned its task to through
    /// `return_task`; `None` with a reason when that agent was removed.
    pub return_to: Option<Uuid>,
    /// Why the turn returned its task; set exactly when the turn ends with a
    /// return.
    pub return_reason: Option<String>,
}

/// A return an earlier run made to an agent: who made it and why.
#[derive(Debug, Clone)]
pub struct Returned {
    pub by: Uuid,
    pub reason: String,
}

impl RunService<'_> {
    /// Add an event to the end of a run's stream. Once the run's events have
    /// moved to its folder, a late event is dropped without an error: the
    /// runner has nothing to do about it.
    pub async fn append_event(&self, id: Uuid, kind: &str, payload: &str) -> Result<()> {
        let next = RunEvents::find()
            .select_only()
            .expr(
                Expr::from(Func::coalesce([
                    Expr::col((RunEvents, run_events::Column::Seq)).max(),
                    Expr::val(0),
                ]))
                .add(1),
            )
            .filter(run_events::Column::RunId.eq(id))
            .into_tuple::<i64>()
            .one(&self.db.orm)
            .await?
            .ok_or_else(|| anyhow!("a sum over run events gave no row"))?;
        let event = Query::select()
            .expr(Expr::val(Uuid::now_v7()))
            .expr(Expr::val(id))
            .expr(Expr::val(next))
            .expr(Expr::val(kind))
            .expr(Expr::val(payload))
            .expr(Expr::val(now_rfc3339()))
            .and_where(Expr::exists(unarchived(id)))
            .to_owned();
        // As `insert or ignore`: the id is new and no value is null, so
        // `(run_id, seq)` is the one constraint that can fire.
        let append = Query::insert()
            .into_table(RunEvents)
            .columns([
                run_events::Column::Id,
                run_events::Column::RunId,
                run_events::Column::Seq,
                run_events::Column::Kind,
                run_events::Column::Payload,
                run_events::Column::CreatedAt,
            ])
            .select_from(event)?
            .on_conflict(
                OnConflict::columns([run_events::Column::RunId, run_events::Column::Seq])
                    .do_nothing()
                    .to_owned(),
            )
            .to_owned();
        self.db.orm.execute(&append).await?;
        Ok(())
    }

    /// Stamp a run with the person's comment that started it. A run already
    /// stamped keeps its stamp; true when this call stamped it.
    pub async fn set_reply_to(&self, id: Uuid, comment_id: Uuid) -> Result<bool> {
        let stamped = update(id)
            .col_expr(runs::Column::ReplyToCommentId, Expr::val(comment_id))
            .filter(runs::Column::ReplyToCommentId.is_null())
            .exec(&self.db.orm)
            .await?;
        Ok(stamped.rows_affected > 0)
    }

    /// The prompt and output events of a run, in order: `(seq, kind, payload)`.
    pub async fn transcript_events(&self, id: Uuid) -> Result<Vec<(i64, String, String)>> {
        let rows = RunEvents::find()
            .select_only()
            .column(run_events::Column::Seq)
            .column(run_events::Column::Kind)
            .column(run_events::Column::Payload)
            .filter(run_events::Column::RunId.eq(id))
            .filter(run_events::Column::Kind.is_in(["prompt", "stdout"]))
            .order_by_asc(run_events::Column::Seq)
            .into_tuple()
            .all(&self.db.orm)
            .await?;
        let Some(events) = self.archived_events(id).await? else {
            return Ok(rows);
        };
        Ok(events
            .into_iter()
            .filter(|event| matches!(event.kind.as_str(), "prompt" | "stdout"))
            .map(|event| (event.seq, event.kind, event.payload))
            .collect())
    }

    /// What a run recorded, or `None` when it recorded nothing.
    pub async fn turn_result(&self, id: Uuid) -> Result<Option<TurnResult>> {
        Ok(RunTurnResults::find_by_id(id)
            .one(&self.db.orm)
            .await?
            .map(TurnResult::from))
    }

    /// Record a run's verdict. A turn ends one way, so a question or a return
    /// it had recorded is withdrawn.
    pub async fn record_verdict(&self, id: Uuid, verdict: &str) -> Result<()> {
        let row = ActiveModel {
            verdict: Set(Some(verdict.to_owned())),
            ..recorded(id)
        };
        let mut keep = kept([Column::Verdict]);
        withdraw(&mut keep, [Column::Question, Column::ReturnReason]);
        keep.value(Column::ReturnTo, Expr::val(None::<Uuid>));
        self.upsert(row, keep).await
    }

    /// Record a run's question for a person. A verdict or a return it had
    /// recorded is withdrawn.
    pub async fn record_question(&self, id: Uuid, question: &str) -> Result<()> {
        let row = ActiveModel {
            question: Set(Some(question.to_owned())),
            ..recorded(id)
        };
        let mut keep = kept([Column::Question]);
        withdraw(&mut keep, [Column::Verdict, Column::ReturnReason]);
        keep.value(Column::ReturnTo, Expr::val(None::<Uuid>));
        self.upsert(row, keep).await
    }

    /// Record that a run's turn ends by returning its task to the agent `to`,
    /// and why. A verdict or a question it had recorded is withdrawn.
    pub async fn record_return(&self, id: Uuid, to: Uuid, reason: &str) -> Result<()> {
        let row = ActiveModel {
            return_to: Set(Some(to)),
            return_reason: Set(Some(reason.to_owned())),
            ..recorded(id)
        };
        let mut keep = kept([Column::ReturnTo, Column::ReturnReason]);
        withdraw(&mut keep, [Column::Verdict, Column::Question]);
        self.upsert(row, keep).await
    }

    /// The return the newest succeeded run on the task before `run` made to
    /// `agent`, if that run made one. Only that one run counts, so a retried
    /// target still reads the return and a later round does not.
    pub async fn returned_before(
        &self,
        issue_id: Uuid,
        run_id: Uuid,
        agent_id: Uuid,
    ) -> Result<Option<Returned>> {
        let row: Option<(Uuid, String)> = Runs::find()
            .select_only()
            .column(runs::Column::AgentId)
            .column(Column::ReturnReason)
            .join(JoinType::InnerJoin, runs::Relation::RunTurnResults.def())
            .filter(
                Expr::col((Runs, runs::Column::Id))
                    .eq(Expr::from(newest_succeeded_before(issue_id, run_id))),
            )
            .filter(Column::ReturnTo.eq(agent_id))
            .filter(Column::ReturnReason.is_not_null())
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(row.map(|(by, reason)| Returned { by, reason }))
    }

    /// Record the title a run wants on its commit.
    pub async fn record_commit_title(&self, id: Uuid, title: &str) -> Result<()> {
        let row = ActiveModel {
            commit_title: Set(Some(title.to_owned())),
            ..recorded(id)
        };
        self.upsert(row, kept([Column::CommitTitle])).await
    }

    /// Record the repository a run chose for its task, why, and the other
    /// repositories it listed, as JSON.
    pub async fn record_repo_choice(
        &self,
        id: Uuid,
        repo_id: Uuid,
        reason: &str,
        split: Option<String>,
    ) -> Result<()> {
        let row = ActiveModel {
            repo_id: Set(Some(repo_id)),
            repo_reason: Set(Some(reason.to_owned())),
            split: Set(split),
            ..recorded(id)
        };
        let keep = kept([Column::RepoId, Column::RepoReason, Column::Split]);
        self.upsert(row, keep).await
    }

    /// Record the split a run proposed, as JSON, leaving its repository
    /// choice as it is.
    pub async fn record_split(&self, id: Uuid, split: &str) -> Result<()> {
        let row = ActiveModel {
            split: Set(Some(split.to_owned())),
            ..recorded(id)
        };
        self.upsert(row, kept([Column::Split])).await
    }

    /// Replace the checklist items a run has ticked, as JSON.
    pub async fn record_checks(&self, id: Uuid, checks: &str) -> Result<()> {
        let row = ActiveModel {
            checks: Set(Some(checks.to_owned())),
            ..recorded(id)
        };
        self.upsert(row, kept([Column::Checks])).await
    }

    /// How many notes a run has saved.
    pub async fn notes_saved(&self, id: Uuid) -> Result<i64> {
        let saved: Option<i64> = RunTurnResults::find_by_id(id)
            .select_only()
            .column(Column::NotesSaved)
            .into_tuple()
            .one(&self.db.orm)
            .await?;
        Ok(saved.unwrap_or(0))
    }

    /// Count one more note saved by a run.
    pub async fn count_note(&self, id: Uuid) -> Result<()> {
        let row = ActiveModel {
            notes_saved: Set(1),
            ..recorded(id)
        };
        let mut keep = kept([]);
        keep.value(
            Column::NotesSaved,
            Expr::col((RunTurnResults, Column::NotesSaved)).add(1),
        );
        self.upsert(row, keep).await
    }

    /// Records a turn result as a test needs it, with no row there before.
    #[cfg(test)]
    pub(crate) async fn record_result(
        &self,
        run: Uuid,
        verdict: Option<&str>,
        question: Option<&str>,
    ) -> Result<()> {
        let row = ActiveModel {
            verdict: Set(verdict.map(str::to_owned)),
            question: Set(question.map(str::to_owned)),
            ..recorded(run)
        };
        RunTurnResults::insert(row)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }

    /// Insert a run's turn-result row, or on a row already there, apply
    /// `keep`.
    async fn upsert(&self, row: ActiveModel, keep: OnConflict) -> Result<()> {
        RunTurnResults::insert(row)
            .on_conflict(keep)
            .exec_without_returning(&self.db.orm)
            .await?;
        Ok(())
    }
}

/// A turn-result row for `run` stamped now, every other column left to the
/// table's default.
fn recorded(run: Uuid) -> ActiveModel {
    ActiveModel {
        run_id: Set(run),
        updated_at: Set(now_rfc3339()),
        ..Default::default()
    }
}

/// On a row already there, the new `columns` and time replace the old.
fn kept<const N: usize>(columns: [Column; N]) -> OnConflict {
    let mut keep = OnConflict::column(Column::RunId);
    keep.update_columns(columns.into_iter().chain([Column::UpdatedAt]));
    keep
}

/// Set `columns` to NULL on a row already there: what the turn no longer says.
fn withdraw<const N: usize>(keep: &mut OnConflict, columns: [Column; N]) {
    for column in columns {
        keep.value(column, Expr::val(None::<String>));
    }
}

/// Whether the run `id` still keeps its events in the table.
fn unarchived(id: Uuid) -> SelectStatement {
    Query::select()
        .expr(Expr::val(1))
        .from(Runs)
        .and_where(Expr::col((Runs, runs::Column::Id)).eq(id))
        .and_where(Expr::col((Runs, runs::Column::EventsArchivedAt)).is_null())
        .to_owned()
}

/// The newest succeeded run (`p`) on the task created before the run
/// `run_id`, as a scalar sub-select.
fn newest_succeeded_before(issue_id: Uuid, run_id: Uuid) -> SelectStatement {
    let earlier = Alias::new("p");
    Query::select()
        .column((earlier.clone(), runs::Column::Id))
        .from_as(Runs, earlier.clone())
        .and_where(Expr::col((earlier.clone(), runs::Column::IssueId)).eq(issue_id))
        .and_where(Expr::col((earlier.clone(), runs::Column::Status)).eq("succeeded"))
        .and_where(
            Expr::col((earlier.clone(), runs::Column::CreatedAt))
                .lt(Expr::from(created_at_of(run_id))),
        )
        .order_by((earlier, runs::Column::CreatedAt), Order::Desc)
        .limit(1)
        .to_owned()
}
