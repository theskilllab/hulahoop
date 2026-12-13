//! Reading why a run failed: Hulahoop's own certain reading first, the
//! decision model's sure answer second, none otherwise.

use super::evidence::evidence;
use super::{own_reading, FailureReading, Source};
use crate::decision;
use crate::engine::{Ended, Engine};
use crate::model::Run;
use crate::services::RunService;

impl Engine {
    /// Reads why `run` failed. The decision model, when one is connected, is
    /// asked about every failed run, also when Hulahoop's own reading is
    /// certain, so the two can be compared; its answer is acted on only
    /// when there is no own reading and it is sure. The reading replaces the
    /// stored category, except for a run the host or the server cut short,
    /// whose category keeps it out of the run cap.
    pub(crate) async fn read_failed_run(&self, run: &Run, ended: Ended) -> Option<FailureReading> {
        let run = match RunService::new(&self.db).get(run.id).await {
            Ok(run) => run,
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "could not read a failed run");
                return None;
            }
        };
        let own = own_reading(&run, ended);
        let keyword = run.failure_category.clone();
        let marker = own.or(keyword.as_deref());
        let model = self.ask_about_failure(&run, marker).await;
        let reading = match (own, model) {
            (Some(category), _) => Some(FailureReading {
                category: category.to_string(),
                source: Source::Own,
            }),
            (None, Some(reading)) => {
                if let Source::Model { decision, .. } = reading.source {
                    self.use_decision(decision).await;
                }
                Some(reading)
            }
            (None, None) => None,
        }?;
        if keyword.as_deref() != Some("runner") {
            let stored = RunService::new(&self.db)
                .set_failure_category(run.id, &reading.category)
                .await;
            if let Err(error) = stored {
                tracing::warn!(run_id = %run.id, %error, "could not store a failure's category");
            }
        }
        Some(reading)
    }

    /// Asks the decision model why `run` failed and stores the answer with
    /// Hulahoop's own reading as its marker. The answer, when it is sure and
    /// one of the categories; `None` without a model or a sure answer. When
    /// the stored secrets cannot be read the model is not asked, so nothing
    /// unredacted is sent.
    async fn ask_about_failure(&self, run: &Run, marker: Option<&str>) -> Option<FailureReading> {
        let redactor = match self.stored_secrets().await {
            Ok(redactor) => redactor,
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "could not read the stored secrets, so the model is not asked");
                return None;
            }
        };
        let state = evidence(run, &redactor).await;
        let asked = self
            .ask_decision_model(run, "failure", &state, decision::failure_questions())
            .await?;
        let answer = asked.answers.get("failure");
        let id = self
            .store_decision(
                run,
                "failure",
                answer,
                marker,
                &asked.model,
                asked.latency_ms,
                asked.cost_usd,
                answer
                    .is_none()
                    .then_some("the model did not answer this question"),
            )
            .await
            .ok()?;
        let answer = answer?;
        if answer.probability < decision::THRESHOLD
            || !decision::FAILURES.contains(&answer.answer.as_str())
        {
            return None;
        }
        Some(FailureReading {
            category: answer.answer.clone(),
            source: Source::Model {
                decision: id,
                model: asked.model.clone(),
                probability: answer.probability,
            },
        })
    }
}
