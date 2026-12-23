//! What the engine does with a decision model: find the connected one, ask it
//! about a turn or a failure, and keep every answer.
//!
//! Nothing here can fail a run. No connector, an error, a timeout or an unsure
//! answer all come back as "no reading", and the caller goes on with what it
//! would have done without a model.

use anyhow::Result;
use uuid::Uuid;

use crate::connectors;
use crate::connectors::{KIND_API_KEY, OPENCODE_GO};
use crate::decision::{self, Asked, Model, Reading, Source, TurnFacts};
use crate::engine::Engine;
use crate::model::Run;
pub use crate::services::decisions::Decision;
use crate::services::decisions::NewDecision;
use crate::services::{ConnectorService, DecisionService, SettingService};
use std::time;
use std::time::{Duration, Instant};

#[async_graphql::ComplexObject]
impl Decision {
    /// The model's short name, as a run card says it: "Jev", "Clef".
    async fn reader(&self) -> &'static str {
        decision::short_name(&self.model)
    }
}

/// One model a source offers.
#[derive(Debug, Clone, async_graphql::SimpleObject)]
pub struct DecisionChoice {
    pub id: String,
    pub name: String,
}

/// One place the decision model can be served from.
#[derive(Debug, Clone, async_graphql::SimpleObject)]
pub struct DecisionSource {
    /// `opencode-go` or `openrouter`.
    pub id: String,
    pub name: String,
    /// Whether the key this source needs is stored.
    pub connected: bool,
    /// The model this source would ask; null when none was chosen yet.
    pub model: Option<String>,
    pub models: Vec<DecisionChoice>,
}

/// The Decision model card.
#[derive(Debug, Clone, async_graphql::SimpleObject)]
pub struct DecisionSetup {
    /// The chosen source's id.
    pub source: String,
    /// Whether a decision model is in use: the chosen source is connected.
    pub active: bool,
    pub sources: Vec<DecisionSource>,
}

/// How a decision model read a closing message. Each answer carries the id
/// of the decision it is stored as.
#[derive(Debug, Clone, Default)]
pub struct TurnReading {
    pub model: String,
    pub(crate) ending: Option<(Uuid, Reading)>,
    pub(crate) needs_person: Option<(Uuid, Reading)>,
}

impl TurnReading {
    /// The agent is waiting for a person, and the model is sure of it: the
    /// ending is asking, or the need is one that stops the work, at or above
    /// the threshold. Returns which decision said
    /// so, and how surely.
    pub fn asks(&self) -> Option<(Uuid, f64)> {
        let ending = self
            .ending
            .as_ref()
            .filter(|(_, reading)| reading.is("asking_a_person"));
        let needs = self.needs_person.as_ref().filter(|(_, reading)| {
            decision::need_blocks(&reading.answer) && reading.probability >= decision::THRESHOLD
        });
        ending
            .or(needs)
            .map(|(id, reading)| (*id, reading.probability))
    }

    /// The agent says its part is finished, and the model is sure of it, and
    /// does not also read the message as needing a person. A caveat (a
    /// warning, something unverified, something for later) is still finished.
    pub fn finished(&self) -> Option<(Uuid, f64)> {
        if self.asks().is_some()
            || self
                .needs_person
                .as_ref()
                .is_some_and(|(_, reading)| decision::need_blocks(&reading.answer))
        {
            return None;
        }
        self.ending
            .as_ref()
            .filter(|(_, reading)| reading.is("done") || reading.is("handing_over"))
            .map(|(id, reading)| (*id, reading.probability))
    }
}

impl Engine {
    /// Who serves the decision model: what a person chose, OpenRouter until
    /// they choose.
    pub async fn decision_source(&self) -> Result<Source> {
        let stored = SettingService::new(&self.db).get("decision_source").await?;
        Ok(stored
            .as_deref()
            .and_then(Source::parse)
            .unwrap_or(Source::OpenRouter))
    }

    /// The stored key of one source, opened; `None` when it is not connected.
    async fn decision_key(&self, source: Source) -> Result<Option<String>> {
        let provider = match source {
            Source::OpenRouter => decision::PROVIDER,
            Source::OpenCodeGo => OPENCODE_GO,
        };
        let payload = ConnectorService::new(&self.db)
            .find(provider, KIND_API_KEY)
            .await?
            .map(|row| row.secret_ciphertext);
        let Some(payload) = payload else {
            return Ok(None);
        };
        Ok(Self::open_field(&self.vault()?, &payload, "secret"))
    }

    /// The model chosen for a source, if one was.
    async fn decision_choice(&self, source: Source) -> Result<Option<String>> {
        let chosen: Option<String> = match source {
            Source::OpenRouter => ConnectorService::new(&self.db)
                .find(decision::PROVIDER, KIND_API_KEY)
                .await?
                .and_then(|row| row.plan),
            Source::OpenCodeGo => {
                SettingService::new(&self.db)
                    .get("decision_go_model")
                    .await?
            }
        };
        Ok(chosen.filter(|model| !model.trim().is_empty()))
    }

    /// OpenCode Go's decision models, from its public listing. Read at most
    /// every ten minutes; a read that fails leaves the last answer standing.
    pub async fn go_decision_models(&self) -> Vec<decision::Listed> {
        const FRESH_FOR: time::Duration = Duration::from_secs(10 * 60);
        if self.opencode_models_url.is_empty() {
            return Vec::new();
        }
        let mut listed = self.opencode_decisions.lock().await;
        let stale = listed
            .as_ref()
            .is_none_or(|(at, models)| models.is_empty() || at.elapsed() >= FRESH_FOR);
        if stale {
            match decision::listed_models(&self.opencode_models_url).await {
                Ok(models) => *listed = Some((Instant::now(), models)),
                Err(error) => {
                    tracing::warn!(%error, "could not read OpenCode Go's decision models");
                }
            }
        }
        listed
            .as_ref()
            .map(|(_, models)| models.clone())
            .unwrap_or_default()
    }

    /// The decision model in use, if any, with its key opened: the chosen
    /// source's, when that source is connected. There is no falling back to
    /// the other source; Hulahoop's own reading is the fallback.
    pub async fn decision_model(&self) -> Result<Option<Model>> {
        let source = self.decision_source().await?;
        let Some(key) = self.decision_key(source).await? else {
            return Ok(None);
        };
        let chosen = self.decision_choice(source).await?;
        let (base, model, input_price) = match source {
            Source::OpenRouter => (
                self.decision_api.clone(),
                chosen.unwrap_or_else(|| decision::DEFAULT_MODEL.to_string()),
                None,
            ),
            Source::OpenCodeGo => {
                // Chosen when the source was, so a missing one means it never was.
                let Some(model) = chosen else {
                    return Ok(None);
                };
                let price = self
                    .go_decision_models()
                    .await
                    .into_iter()
                    .find(|listed| listed.id == model)
                    .and_then(|listed| listed.input_price);
                (self.opencode_decision_api.clone(), model, price)
            }
        };
        Ok(Some(Model {
            source,
            base,
            key,
            model,
            timeout: self.decision_timeout,
            input_price,
        }))
    }

    /// The Decision model card: who serves it, which model, and what each
    /// source offers.
    pub async fn decision_setup(&self) -> Result<DecisionSetup> {
        let source = self.decision_source().await?;
        let mut sources = Vec::new();
        for offered in Source::ALL {
            let models = match offered {
                Source::OpenRouter => connectors::plans(decision::ENTRY)
                    .iter()
                    .map(|plan| DecisionChoice {
                        id: plan.id.to_string(),
                        name: plan.name.to_string(),
                    })
                    .collect(),
                Source::OpenCodeGo => self
                    .go_decision_models()
                    .await
                    .into_iter()
                    .map(|listed| DecisionChoice {
                        id: listed.id,
                        name: listed.name,
                    })
                    .collect(),
            };
            let model = match (offered, self.decision_choice(offered).await?) {
                (_, Some(model)) => Some(model),
                (Source::OpenRouter, None) => Some(decision::DEFAULT_MODEL.to_string()),
                (Source::OpenCodeGo, None) => None,
            };
            sources.push(DecisionSource {
                id: offered.id().to_string(),
                name: offered.name().to_string(),
                connected: self.decision_key(offered).await?.is_some(),
                model,
                models,
            });
        }
        let active = self.decision_model().await?.is_some();
        Ok(DecisionSetup {
            source: source.id().to_string(),
            active,
            sources,
        })
    }

    /// Choose who serves the decision model, and which model. OpenCode Go is
    /// asked one small question first, with the Go key already stored: a model
    /// that does not answer is not chosen. The other source's key and choice
    /// are kept, so switching back is one step.
    pub async fn set_decision_source(
        &self,
        source: &str,
        model: Option<&str>,
    ) -> Result<DecisionSetup> {
        let source = Source::parse(source.trim())
            .ok_or_else(|| anyhow::anyhow!("unknown decision model source `{source}`"))?;
        let model = model.map(str::trim).filter(|model| !model.is_empty());
        match source {
            Source::OpenCodeGo => {
                let Some(key) = self.decision_key(source).await? else {
                    anyhow::bail!("connect OpenCode Go before using its decision models");
                };
                let listed = self.go_decision_models().await;
                let model = match (model, self.decision_choice(source).await?) {
                    (Some(model), _) => model.to_string(),
                    (None, Some(chosen)) => chosen,
                    (None, None) => listed
                        .first()
                        .map(|listed| listed.id.clone())
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "OpenCode Go's model list could not be read, so there is no decision model to choose; try again shortly"
                            )
                        })?,
                };
                if !listed.is_empty() && !listed.iter().any(|listed| listed.id == model) {
                    anyhow::bail!("OpenCode Go lists no decision model `{model}`");
                }
                Model {
                    source,
                    base: self.opencode_decision_api.clone(),
                    key,
                    model: model.clone(),
                    timeout: self.decision_timeout,
                    input_price: None,
                }
                .check()
                .await?;
                SettingService::new(&self.db)
                    .set("decision_go_model", &model)
                    .await?;
            }
            Source::OpenRouter => {
                if let Some(model) = model {
                    self.set_connector_plan(decision::ENTRY, Some(model))
                        .await?;
                }
            }
        }
        SettingService::new(&self.db)
            .set("decision_source", source.id())
            .await?;
        self.decision_setup().await
    }

    /// Asks the connected model about a run. `None` when there is no model or
    /// it gave no usable answer; the reason is stored as a decision of `kind`.
    pub(crate) async fn ask_decision_model(
        &self,
        run: &Run,
        kind: &str,
        state: &str,
        questions: serde_json::Value,
    ) -> Option<Asked> {
        let model = match self.decision_model().await {
            Ok(Some(model)) => model,
            Ok(None) => return None,
            Err(error) => {
                tracing::warn!(%error, "could not read the decision model connector");
                return None;
            }
        };
        match model.ask(state, questions).await {
            Ok(asked) => Some(asked),
            Err(error) => {
                tracing::warn!(run_id = %run.id, %error, "the decision model gave no answer");
                let _ = self
                    .store_decision(
                        run,
                        kind,
                        None,
                        None,
                        &model.model,
                        0,
                        None,
                        Some(&error.to_string()),
                    )
                    .await;
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn store_decision(
        &self,
        run: &Run,
        kind: &str,
        reading: Option<&Reading>,
        marker: Option<&str>,
        model: &str,
        latency_ms: i64,
        cost_usd: Option<f64>,
        error: Option<&str>,
    ) -> Result<Uuid> {
        DecisionService::new(&self.db)
            .record(NewDecision {
                run_id: run.id,
                issue_id: run.issue_id,
                kind,
                answer: reading.map(|reading| reading.answer.as_str()),
                probability: reading.map(|reading| reading.probability),
                marker,
                model,
                latency_ms,
                cost_usd,
                error,
            })
            .await
    }

    /// Records that Hulahoop acted on a decision.
    pub(crate) async fn use_decision(&self, id: Uuid) {
        let _ = DecisionService::new(&self.db).mark_used(id).await;
    }

    /// Reads how a turn ended from its closing message. Both answers are
    /// stored with `marker`, what the turn recorded itself: `done`,
    /// `approved`, `changes_requested`, `question` or `none`. What the
    /// reading may change is the caller's to decide.
    pub(crate) async fn read_turn(
        &self,
        run: &Run,
        closing_message: &str,
        facts: &TurnFacts,
        marker: &str,
    ) -> Option<TurnReading> {
        let asked = self
            .ask_decision_model(
                run,
                "turn_ending",
                closing_message,
                decision::turn_questions(facts),
            )
            .await?;
        let mut reading = TurnReading {
            model: asked.model.clone(),
            ..TurnReading::default()
        };
        // The request is paid for once; the cost sits on its first row.
        let mut cost = asked.cost_usd;
        for (key, kind) in [("ending", "turn_ending"), ("needs_person", "needs_person")] {
            let answer = asked.answers.get(key);
            let stored = self
                .store_decision(
                    run,
                    kind,
                    answer,
                    Some(marker),
                    &asked.model,
                    asked.latency_ms,
                    cost.take(),
                    answer
                        .is_none()
                        .then_some("the model did not answer this question"),
                )
                .await;
            if let (Ok(id), Some(answer)) = (stored, answer) {
                match key {
                    "ending" => reading.ending = Some((id, answer.clone())),
                    _ => reading.needs_person = Some((id, answer.clone())),
                }
            }
        }
        Some(reading)
    }
}

#[cfg(test)]
pub(crate) mod tests;
