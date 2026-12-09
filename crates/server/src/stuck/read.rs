//! Asking the decision model why a run failed, and keeping its reading.
//!
//! Nothing here can fail anything: no model, an error, a timeout or an
//! unsure answer all give no reading, and the note is written as without a
//! model.

use super::material::{Material, Sources};
use super::questions::{questions, NO_LINE};
use super::{action_sentence, is_cause};
use crate::decision::{Asked, Reading, THRESHOLD};
use crate::engine::Engine;
use crate::model::Run;
use crate::run_log;
use crate::services::run_readings::{NewRunReading, RunReading};
use crate::services::RunReadingService;
use anyhow::Result;
use std::path::Path;
use tokio::fs;

/// The three questions, as their decisions are stored.
const KINDS: [&str; 3] = ["stuck_cause", "stuck_line", "stuck_action"];

impl Engine {
    /// The decision model's reading of a failed run, made once: a run read
    /// before gives its stored reading and the model is not asked again.
    pub(crate) async fn read_stuck(&self, run: &Run) -> Option<RunReading> {
        let readings = RunReadingService::new(&self.db);
        match readings.of_run(run.id).await {
            Ok(Some(reading)) => return Some(reading),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(run = %run.id, "reading a run's stored reading: {error:#}");
                return None;
            }
        }
        if !matches!(self.decision_model().await, Ok(Some(_))) {
            return None;
        }
        let material = match self.stuck_material(run).await {
            Ok(material) if !material.is_empty() => material,
            Ok(_) => return None,
            Err(error) => {
                tracing::warn!(run = %run.id, "gathering what a failed run left: {error:#}");
                return None;
            }
        };
        let asked = self
            .ask_decision_model(run, KINDS[0], &material.state(), questions(&material))
            .await?;
        self.store_stuck_decisions(run, &asked).await;
        let new = sure_reading(run, &asked, &material)?;
        if let Err(error) = readings.record(new).await {
            tracing::warn!(run = %run.id, "storing a run's reading: {error:#}");
            return None;
        }
        readings.of_run(run.id).await.ok().flatten()
    }

    /// The redacted lines a failed run left in its error and its folder.
    async fn stuck_material(&self, run: &Run) -> Result<Material> {
        let redactor = self.stored_secrets().await?;
        let folder = Path::new(&run.artifact_dir);
        let setup_log = fs::read_to_string(folder.join("setup.log"))
            .await
            .unwrap_or_default();
        let error = run.error.as_deref().unwrap_or_default();
        let has_output = error.lines().skip(1).any(|line| !line.trim().is_empty());
        let run_log = if has_output {
            String::new()
        } else {
            run_log::read(folder).await
        };
        let sources = Sources {
            error,
            setup_log: &setup_log,
            run_log: &run_log,
        };
        Ok(Material::gather(&sources, &redactor))
    }

    /// Keeps each answer as a decision, never marked used: Hulahoop does not
    /// act on a stuck reading. The request is paid once; its cost sits on
    /// the first row.
    async fn store_stuck_decisions(&self, run: &Run, asked: &Asked) {
        let mut cost = asked.cost_usd;
        for kind in KINDS {
            let answer = asked.answers.get(kind);
            let stored = self
                .store_decision(
                    run,
                    kind,
                    answer,
                    None,
                    &asked.model,
                    asked.latency_ms,
                    cost.take(),
                    answer
                        .is_none()
                        .then_some("the model did not answer this question"),
                )
                .await;
            if let Err(error) = stored {
                tracing::warn!(run = %run.id, kind, "storing a decision: {error:#}");
            }
        }
    }
}

/// The reading to keep, when the model is sure of a cause and of a line it
/// was offered. The action is kept only when it is sure of one too.
fn sure_reading<'a>(
    run: &Run,
    asked: &'a Asked,
    material: &'a Material,
) -> Option<NewRunReading<'a>> {
    let sure = |kind: &str| -> Option<&'a Reading> {
        asked
            .answers
            .get(kind)
            .filter(|reading| reading.probability >= THRESHOLD)
    };
    let cause = sure("stuck_cause").filter(|reading| is_cause(&reading.answer))?;
    let chosen = sure("stuck_line")?;
    if chosen.answer == NO_LINE {
        return None;
    }
    let line = material.line(&chosen.answer)?;
    let action = sure("stuck_action")
        .map(|reading| reading.answer.as_str())
        .filter(|action| action_sentence(action).is_some());
    Some(NewRunReading {
        run_id: run.id,
        cause: &cause.answer,
        quote: &line.text,
        quote_from: line.place.as_str(),
        action,
        model: &asked.model,
        probability: cause.probability.min(chosen.probability),
    })
}
