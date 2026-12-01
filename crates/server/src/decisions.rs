//! What the engine does with a decision model: find the connected one, ask it
//! about a turn or a failure, and keep every answer.
//!
//! Nothing here can fail a run. No connector, an error, a timeout or an unsure
//! answer all come back as "no reading", and the caller goes on with what it
//! would have done without a model.

use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::decision::{self, Asked, Model, Reading, Source};
use crate::engine::Engine;
use crate::model::Run;

/// One question a decision model was asked about a run, and what came of it.
#[derive(Debug, Clone, serde::Serialize, async_graphql::SimpleObject, sqlx::FromRow)]
#[graphql(complex)]
pub struct Decision {
    pub id: Uuid,
    pub run_id: Uuid,
    /// `turn_ending`, `needs_person` or `failure`.
    pub kind: String,
    /// The model's answer; null when it gave none.
    pub answer: Option<String>,
    pub probability: Option<f64>,
    /// What Hulahoop's own reading said, when it had one.
    pub marker: Option<String>,
    /// True when Hulahoop acted on the model's answer.
    pub used: bool,
    pub model: String,
    pub latency_ms: i64,
    pub cost_usd: Option<f64>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
}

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

/// How a decision model read a closing message.
#[derive(Debug, Clone, Default)]
pub struct TurnReading {
    pub model: String,
    ending: Option<(Uuid, Reading)>,
    needs_person: Option<(Uuid, Reading)>,
}

impl TurnReading {
    /// The agent is waiting for a person, and the model is sure of it: either
    /// question says so at or above the threshold. Returns which decision said
    /// so, and how surely.
    pub fn asks(&self) -> Option<(Uuid, f64)> {
        let ending = self
            .ending
            .as_ref()
            .filter(|(_, reading)| reading.is("asking_a_person"));
        let needs = self
            .needs_person
            .as_ref()
            .filter(|(_, reading)| reading.is("yes"));
        ending
            .or(needs)
            .map(|(id, reading)| (*id, reading.probability))
    }

    /// The agent says its part is finished, and the model is sure of it, and
    /// does not also read the message as needing a person.
    pub fn finished(&self) -> Option<(Uuid, f64)> {
        if self.asks().is_some()
            || self
                .needs_person
                .as_ref()
                .is_some_and(|(_, reading)| reading.answer == "yes")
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
        let stored: Option<String> =
            sqlx::query_scalar("select value from meta where key = 'decision_source'")
                .fetch_optional(&self.db.pool)
                .await?;
        Ok(stored
            .as_deref()
            .and_then(Source::parse)
            .unwrap_or(Source::OpenRouter))
    }

    async fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        sqlx::query("insert into meta (key, value) values (?, ?) on conflict(key) do update set value = excluded.value")
            .bind(key)
            .bind(value)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The stored key of one source, opened; `None` when it is not connected.
    async fn decision_key(&self, source: Source) -> Result<Option<String>> {
        let provider = match source {
            Source::OpenRouter => decision::PROVIDER,
            Source::OpenCodeGo => crate::connectors::OPENCODE_GO,
        };
        let payload: Option<String> = sqlx::query_scalar(
            "select secret_ciphertext from connectors where provider = ? and kind = ?",
        )
        .bind(provider)
        .bind(crate::connectors::KIND_API_KEY)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some(payload) = payload else {
            return Ok(None);
        };
        Ok(Self::open_field(&self.vault()?, &payload, "secret"))
    }

    /// The model chosen for a source, if one was.
    async fn decision_choice(&self, source: Source) -> Result<Option<String>> {
        let chosen: Option<String> = match source {
            Source::OpenRouter => {
                sqlx::query_scalar("select plan from connectors where provider = ? and kind = ?")
                    .bind(decision::PROVIDER)
                    .bind(crate::connectors::KIND_API_KEY)
                    .fetch_optional(&self.db.pool)
                    .await?
                    .flatten()
            }
            Source::OpenCodeGo => {
                sqlx::query_scalar("select value from meta where key = 'decision_go_model'")
                    .fetch_optional(&self.db.pool)
                    .await?
            }
        };
        Ok(chosen.filter(|model| !model.trim().is_empty()))
    }

    /// OpenCode Go's decision models, from its public listing. Read at most
    /// every ten minutes; a read that fails leaves the last answer standing.
    pub async fn go_decision_models(&self) -> Vec<decision::Listed> {
        const FRESH_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);
        if self.opencode_models_url.is_empty() {
            return Vec::new();
        }
        let mut listed = self.opencode_decisions.lock().await;
        let stale = listed
            .as_ref()
            .is_none_or(|(at, models)| models.is_empty() || at.elapsed() >= FRESH_FOR);
        if stale {
            match decision::listed_models(&self.opencode_models_url).await {
                Ok(models) => *listed = Some((std::time::Instant::now(), models)),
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
                Source::OpenRouter => crate::connectors::plans(decision::ENTRY)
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
                self.set_meta("decision_go_model", &model).await?;
            }
            Source::OpenRouter => {
                if let Some(model) = model {
                    self.set_connector_plan(decision::ENTRY, Some(model))
                        .await?;
                }
            }
        }
        self.set_meta("decision_source", source.id()).await?;
        self.decision_setup().await
    }

    /// Asks the connected model about a run. `None` when there is no model or
    /// it gave no usable answer; the reason is stored as a decision of `kind`.
    async fn ask_decision_model(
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
    async fn store_decision(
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
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into decisions (id, run_id, issue_id, kind, answer, probability, marker, used, model, latency_ms, cost_usd, error, created_at)
             values (?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(run.id)
        .bind(run.issue_id)
        .bind(kind)
        .bind(reading.map(|reading| reading.answer.as_str()))
        .bind(reading.map(|reading| reading.probability))
        .bind(marker)
        .bind(model)
        .bind(latency_ms)
        .bind(cost_usd)
        .bind(error)
        .bind(crate::db::now_rfc3339())
        .execute(&self.db.pool)
        .await?;
        Ok(id)
    }

    /// Records that Hulahoop acted on a decision.
    pub(crate) async fn use_decision(&self, id: Uuid) {
        let _ = sqlx::query("update decisions set used = 1 where id = ?")
            .bind(id)
            .execute(&self.db.pool)
            .await;
    }

    /// Reads how a turn ended from its closing message. Both answers are
    /// stored; the reading is only ever a suggestion shown to a person.
    pub(crate) async fn read_turn(
        &self,
        run: &Run,
        closing_message: &str,
        changed_files: usize,
    ) -> Option<TurnReading> {
        let asked = self
            .ask_decision_model(
                run,
                "turn_ending",
                closing_message,
                decision::turn_questions(changed_files),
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
                    None,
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

    /// Reads why a run failed from its error. Returns the category to store
    /// when the model is sure; `keyword` is what Hulahoop's own match said.
    pub(crate) async fn read_failure(
        &self,
        run: &Run,
        error: &str,
        keyword: Option<&str>,
    ) -> Option<String> {
        let asked = self
            .ask_decision_model(run, "failure", error, decision::failure_questions())
            .await?;
        let answer = asked.answers.get("failure");
        let id = self
            .store_decision(
                run,
                "failure",
                answer,
                keyword,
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
        self.use_decision(id).await;
        Some(answer.answer.clone())
    }

    /// Every question a decision model was asked about a run, oldest first.
    pub async fn run_decisions(&self, run_id: Uuid) -> Result<Vec<Decision>> {
        Ok(sqlx::query_as::<_, Decision>(
            "select id, run_id, kind, answer, probability, marker, used, model, latency_ms, cost_usd, error, created_at
               from decisions where run_id = ? order by created_at, rowid",
        )
        .bind(run_id)
        .fetch_all(&self.db.pool)
        .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::engine::RunCompletion;
    use chrono::Duration;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};

    const DOC: &str = "# Workflows\n\nTurns: 6\n\n## Backlog\n\nUsers: human\n\nNext: To do\n\n## To do\n\nUsers: human\n\nNext: In progress\n\n## In progress\n\nUsers: @Developer, @Reviewer\n\nNext: In progress - @Reviewer asks @Developer to work on it again\n\nNext: In review\n\n## Blocked\n\nUsers: human\n\nNext: In progress\n\n## In review\n\nUsers: human\n\nNext: Done\n\n## Done\n\nUsers: human\n\nNext: none\n";
    const KEY: &str = "sk-or-good-key";

    /// What the fake Decisions API answers, and what it was asked.
    #[derive(Default)]
    struct Fake {
        /// The answer to each question key.
        answers: Value,
        /// A status other than 200 to answer with.
        fails_with: Option<u16>,
        /// How long it takes to answer.
        delay_ms: u64,
        asked: Vec<Value>,
    }

    async fn decisions_api(fake: Arc<Mutex<Fake>>) -> String {
        use axum::extract::State;
        use axum::http::{HeaderMap, StatusCode};
        async fn decide(
            State(fake): State<Arc<Mutex<Fake>>>,
            headers: HeaderMap,
            axum::Json(body): axum::Json<Value>,
        ) -> (StatusCode, axum::Json<Value>) {
            let authorized = headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                == Some(&format!("Bearer {KEY}"));
            if !authorized {
                return (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(json!({ "error": { "message": "No auth credentials found" } })),
                );
            }
            let (answers, fails_with, delay_ms) = {
                let mut fake = fake.lock().unwrap();
                fake.asked.push(body.clone());
                (fake.answers.clone(), fake.fails_with, fake.delay_ms)
            };
            if delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
            if let Some(status) = fails_with {
                return (
                    StatusCode::from_u16(status).unwrap(),
                    axum::Json(json!({ "error": { "message": "upstream is down" } })),
                );
            }
            let mut out = serde_json::Map::new();
            for key in body["questions"].as_object().unwrap().keys() {
                let answer = match key.as_str() {
                    "greeting" => json!({ "type": "noul", "noul": 0.99 }),
                    other => answers
                        .get(other)
                        .cloned()
                        .unwrap_or(json!({ "type": "refusal" })),
                };
                out.insert(key.clone(), answer);
            }
            (
                StatusCode::OK,
                axum::Json(json!({
                    "id": "gen-dec-1",
                    "model": body["model"],
                    "answers": out,
                    "usage": { "input_tokens": 400, "output_tokens": 0, "cost": 0.0000168 }
                })),
            )
        }
        let app = axum::Router::new()
            .route("/api/alpha/decisions", axum::routing::post(decide))
            .with_state(fake);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{address}")
    }

    fn choice(winner: &str, probability: f64) -> Value {
        json!({
            "type": "choice",
            "choice": winner,
            "probabilities": { winner: probability, "other": 1.0 - probability },
            "confidence": probability
        })
    }

    struct Stage {
        directory: std::path::PathBuf,
        engine: Engine,
        fake: Arc<Mutex<Fake>>,
        issue: Uuid,
        /// A Developer run that is running.
        run: Uuid,
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    /// A task in progress with a Developer run running, and a fake Decisions
    /// API the engine points at. No decision model is connected yet.
    async fn stage(tag: &str) -> Stage {
        let directory =
            std::env::temp_dir().join(format!("hulahoop-decision-{tag}-{}", Uuid::now_v7()));
        let db = Db::open(&directory).await.unwrap();
        let workspace = db.seed_local().await.unwrap();
        let (project, repo, developer, reviewer, issue, run) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let now = Utc::now() - Duration::seconds(3);
        sqlx::query(
            "insert into projects (id, workspace_id, name, created_at) values (?,?, 'Decide',?)",
        )
        .bind(project)
        .bind(workspace)
        .bind(now)
        .execute(&db.pool)
        .await
        .unwrap();
        sqlx::query("insert into repos (id, project_id, name, remote_url, contract_version, created_at) values (?,?, 'repo','/tmp/repo','1',?)")
            .bind(repo).bind(project).bind(now).execute(&db.pool).await.unwrap();
        for (id, name) in [(developer, "Developer"), (reviewer, "Reviewer")] {
            sqlx::query("insert into agents (id, workspace_id, name, adapter, model, created_at, updated_at) values (?,?,?,'pi','model-x',?,?)")
                .bind(id).bind(workspace).bind(name).bind(now).bind(now).execute(&db.pool).await.unwrap();
        }
        sqlx::query("insert into issues (id, workspace_id, project_id, repo_id, issue_key, number, title, status, turn_queue, turn_served, turns_used, created_at, updated_at) values (?,?,?,?, 'DEC-1',1,'Task','in_progress','[\"Developer\",\"Reviewer\"]','[]',1,?,?)")
            .bind(issue).bind(workspace).bind(project).bind(repo)
            .bind(now).bind(now).execute(&db.pool).await.unwrap();
        sqlx::query("insert into runs (id, issue_id, repo_id, agent_id, attempt, base_bookmark, prompt_revision, artifact_dir, status, model, started_at, created_at) values (?,?,?,?,1,'main','prompt',?,'running','model-x',?,?)")
            .bind(run).bind(issue).bind(repo).bind(developer)
            .bind(directory.join("runs").join(run.to_string()).to_str().unwrap())
            .bind(now).bind(now)
            .execute(&db.pool).await.unwrap();
        let fake = Arc::new(Mutex::new(Fake::default()));
        let mut engine = Engine::new(db);
        engine.decision_api = decisions_api(fake.clone()).await;
        engine.set_workflow(workspace, DOC).await.unwrap();
        Stage {
            directory,
            engine,
            fake,
            issue,
            run,
        }
    }

    impl Stage {
        async fn connect(&self) {
            self.engine
                .set_agent_key(decision::ENTRY, KEY)
                .await
                .unwrap();
            self.fake.lock().unwrap().asked.clear();
        }

        fn answers(&self, answers: Value) {
            self.fake.lock().unwrap().answers = answers;
        }

        async fn finish(&self, completion: Value) -> Run {
            let completion: RunCompletion = serde_json::from_value(completion).unwrap();
            self.engine
                .complete_run(self.run, completion)
                .await
                .unwrap()
        }

        async fn status(&self) -> String {
            self.engine.issue(self.issue).await.unwrap().status
        }

        async fn last_note(&self) -> Option<(String, bool)> {
            sqlx::query_as(
                "select body, pinned from comments where issue_id = ? and author_type = 'server' order by rowid desc limit 1",
            )
            .bind(self.issue)
            .fetch_optional(&self.engine.db.pool)
            .await
            .unwrap()
        }

        async fn decisions(&self) -> Vec<Decision> {
            self.engine.run_decisions(self.run).await.unwrap()
        }

        /// What the `record_verdict` tool writes for the run.
        async fn record_verdict(&self, verdict: &str) {
            sqlx::query(
                "insert into run_turn_results (run_id, verdict, updated_at) values (?, ?, ?)",
            )
            .bind(self.run)
            .bind(verdict)
            .bind(Utc::now().to_rfc3339())
            .execute(&self.engine.db.pool)
            .await
            .unwrap();
        }
    }

    /// The pinned note a turn that recorded no result leaves, with the
    /// decision model's reading as `suggestion` (empty without one).
    fn waiting_note(suggestion: &str) -> String {
        format!(
            "Developer ended its turn without recording a verdict or a question. Its closing message is above.{suggestion} Answer here to give it another turn with your answer, or move the task yourself."
        )
    }

    /// A turn that changed files and closed with a question in prose.
    fn asked_in_prose() -> Value {
        json!({
            "status": "succeeded",
            "body": "I added the parser. Should dates before 1970 be rejected or clamped? I'll wait for your call.",
            "changed_paths": ["src/parser.rs"],
        })
    }

    #[tokio::test]
    async fn without_a_decision_model_nothing_is_asked_and_nothing_stored() {
        let stage = stage("none").await;
        assert!(stage.engine.decision_model().await.unwrap().is_none());

        stage.finish(asked_in_prose()).await;

        assert!(stage.fake.lock().unwrap().asked.is_empty());
        assert_eq!(stage.decisions().await.len(), 0);
        // A turn that changed files and recorded nothing waits for a person.
        assert_eq!(stage.status().await, "blocked");
        assert_eq!(stage.last_note().await, Some((waiting_note(""), true)));
    }

    #[tokio::test]
    async fn a_key_that_is_refused_says_why_and_stores_nothing() {
        let stage = stage("bad-key").await;
        let refused = stage
            .engine
            .set_agent_key(decision::ENTRY, "sk-or-wrong")
            .await
            .unwrap_err()
            .to_string();
        assert!(refused.contains("OpenRouter refused the key"), "{refused}");
        assert!(refused.contains("No auth credentials found"), "{refused}");
        assert!(stage.engine.decision_model().await.unwrap().is_none());
        let connection = stage
            .engine
            .connections()
            .await
            .unwrap()
            .into_iter()
            .find(|connection| connection.id == decision::ENTRY)
            .unwrap();
        assert!(!connection.connected);
    }

    #[tokio::test]
    async fn one_decision_model_is_connected_and_choosing_another_replaces_it() {
        let stage = stage("one").await;
        stage.connect().await;
        assert_eq!(
            stage.engine.decision_model().await.unwrap().unwrap().model,
            decision::DEFAULT_MODEL
        );

        stage
            .engine
            .set_connector_plan(decision::ENTRY, Some("cloudflare/clef"))
            .await
            .unwrap();
        let model = stage.engine.decision_model().await.unwrap().unwrap();
        assert_eq!(model.model, "cloudflare/clef");
        // A new key keeps the model that was chosen, and there is still one row.
        stage.connect().await;
        assert_eq!(
            stage.engine.decision_model().await.unwrap().unwrap().model,
            "cloudflare/clef"
        );
        let rows: i64 =
            sqlx::query_scalar("select count(*) from connectors where provider = 'decision'")
                .fetch_one(&stage.engine.db.pool)
                .await
                .unwrap();
        assert_eq!(rows, 1);

        // Disconnecting goes back to today's behaviour at once.
        stage
            .engine
            .clear_connection(decision::ENTRY)
            .await
            .unwrap();
        assert!(stage.engine.decision_model().await.unwrap().is_none());
    }

    const GO_KEY: &str = "ocg-good-key";

    /// OpenCode Go as the decision model needs it: its public model listing
    /// and its decisions address, which answers the listed decision models for
    /// the Go key. Returns the
    /// listing's URL, the decisions base, and the requests it was sent.
    async fn opencode_go() -> (String, String, Arc<Mutex<Vec<Value>>>) {
        use axum::extract::State;
        use axum::http::{HeaderMap, StatusCode};
        async fn decide(
            State(asked): State<Arc<Mutex<Vec<Value>>>>,
            headers: HeaderMap,
            axum::Json(body): axum::Json<Value>,
        ) -> (StatusCode, axum::Json<Value>) {
            let authorized = headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                == Some(&format!("Bearer {GO_KEY}"));
            if !authorized {
                return (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(json!({ "error": { "message": "bad key" } })),
                );
            }
            asked.lock().unwrap().push(body.clone());
            if body["model"] == "mute-decision-1" {
                return (
                    StatusCode::OK,
                    axum::Json(json!({ "model": body["model"], "answers": {} })),
                );
            }
            let mut answers = serde_json::Map::new();
            for key in body["questions"].as_object().unwrap().keys() {
                answers.insert(key.clone(), json!({ "type": "noul", "noul": 0.97 }));
            }
            (
                StatusCode::OK,
                axum::Json(json!({
                    "model": body["model"],
                    "answers": answers,
                    // As OpenCode Go answers: nothing charged, the list price beside it.
                    "usage": if body["state"] == "unpriced" {
                        json!({ "input_tokens": 1000, "output_tokens": 12 })
                    } else {
                        json!({ "input_tokens": 339, "output_tokens": 51, "cost": 0,
                            "opencode": { "billing_source": "go-plus", "list_cost": 0.00001424, "allowance": 0.00008543 } })
                    }
                })),
            )
        }
        let asked = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new()
            .route(
                "/v1/models",
                axum::routing::get(|| async {
                    axum::Json(json!({ "object": "list", "data": [
                        { "id": "deepseek-v4.1-flash", "type": "chat", "name": "DeepSeek" },
                        { "id": "jev-1.14", "type": "decision", "name": "Jev 1.14",
                          "cost": { "text": { "input": { "price": 0.042 }, "output": { "price": 0 } } } },
                        { "id": "mute-decision-1", "type": "decision", "name": "Mute Decision 1" }
                    ] }))
                }),
            )
            .route("/systemone/v1/systemone", axum::routing::post(decide))
            .with_state(asked.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (
            format!("http://{address}/v1/models"),
            format!("http://{address}/systemone/v1"),
            asked,
        )
    }

    /// A person with a Go key needs no other: the decision model is served by
    /// OpenCode Go once they choose it, from the models its listing marks as
    /// decision models, and the OpenRouter key stays for switching back.
    #[tokio::test]
    async fn opencode_go_serves_the_decision_model_once_chosen() {
        let mut stage = stage("go").await;
        let (listing, base, asked) = opencode_go().await;
        stage.engine.opencode_models_url = listing;
        stage.engine.opencode_decision_api = base;
        let engine = &stage.engine;
        engine.set_agent_key("decision", KEY).await.unwrap();

        // Not before OpenCode Go is connected.
        let refused = engine
            .set_decision_source("opencode-go", None)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("connect OpenCode Go"),
            "{refused}"
        );
        engine.set_agent_key("opencode-go", GO_KEY).await.unwrap();

        // Connecting the key for agents does not turn this on.
        let before = engine.decision_setup().await.unwrap();
        assert_eq!(before.source, "openrouter");
        assert_eq!(
            engine.decision_model().await.unwrap().unwrap().source,
            Source::OpenRouter
        );
        let go = &before.sources[0];
        assert_eq!((go.id.as_str(), go.connected), ("opencode-go", true));
        assert_eq!(go.model, None);
        // Only what the listing marks as a decision model, under its names.
        let offered: Vec<&str> = go.models.iter().map(|model| model.name.as_str()).collect();
        assert_eq!(offered, ["Jev 1.14", "Mute Decision 1"]);
        assert!(asked.lock().unwrap().is_empty());

        // A model that is not listed, or does not answer, is not chosen.
        for wrong in ["deepseek-v4.1-flash", "mute-decision-1"] {
            assert!(engine
                .set_decision_source("opencode-go", Some(wrong))
                .await
                .is_err());
        }
        assert_eq!(engine.decision_setup().await.unwrap().source, "openrouter");

        // Chosen without naming a model: the first one listed, asked once.
        let chosen = engine
            .set_decision_source("opencode-go", None)
            .await
            .unwrap();
        assert!(chosen.active);
        assert_eq!(chosen.source, "opencode-go");
        assert_eq!(chosen.sources[0].model.as_deref(), Some("jev-1.14"));
        let last = asked.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last["model"], "jev-1.14");
        assert!(last["questions"]["greeting"].is_object());

        // Asked at Go's address with the Go key, and priced from the listing.
        let model = engine.decision_model().await.unwrap().unwrap();
        assert_eq!(model.source, Source::OpenCodeGo);
        let answer = model
            .ask(
                "state",
                json!({ "q": { "type": "noul", "instructions": "?" } }),
            )
            .await
            .unwrap();
        assert!(answer.answers["q"].is("yes"));
        // The plan covered the call, so it is counted at the list price it reports.
        assert_eq!(answer.cost_usd, Some(0.00001424));
        // An answer with token counts alone is priced from the listing's rate.
        let unpriced = model
            .ask(
                "unpriced",
                json!({ "q": { "type": "noul", "instructions": "?" } }),
            )
            .await
            .unwrap();
        assert!((unpriced.cost_usd.unwrap() - 0.000042).abs() < 1e-12);

        // Switching back is one step: the OpenRouter key was kept.
        let back = engine
            .set_decision_source("openrouter", None)
            .await
            .unwrap();
        assert!(back.active);
        assert_eq!(
            engine.decision_model().await.unwrap().unwrap().source,
            Source::OpenRouter
        );
        // And Go remembers its model for the next switch.
        assert_eq!(back.sources[0].model.as_deref(), Some("jev-1.14"));
        assert!(engine.set_decision_source("somewhere", None).await.is_err());
    }

    /// A question asked in prose, with no question recorded: the task waits
    /// for a person, as any turn without a result does, and the model's
    /// reading is shown as a suggestion. It is stored and not acted on.
    #[tokio::test]
    async fn a_question_asked_in_prose_is_shown_as_a_suggestion() {
        let stage = stage("asks").await;
        stage.connect().await;
        stage.answers(json!({
            "ending": choice("asking_a_person", 0.93),
            "needs_person": { "type": "noul", "noul": 0.97 },
        }));

        let run = stage.finish(asked_in_prose()).await;

        assert_eq!(run.status, "succeeded");
        assert_eq!(stage.status().await, "blocked");
        assert_eq!(
            stage.last_note().await,
            Some((
                waiting_note(" Jev reads it as asking a person (0.93)."),
                true
            ))
        );
        // The model was shown the closing message and how many files changed.
        let asked = stage.fake.lock().unwrap().asked.clone();
        assert_eq!(asked.len(), 1);
        assert!(asked[0]["state"].as_str().unwrap().contains("before 1970"));
        assert!(asked[0]["questions"]["ending"]["instructions"]
            .as_str()
            .unwrap()
            .contains("changed 1 file"));
        // Both answers are kept with their probability; neither was acted on.
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 2);
        assert_eq!(decisions[0].kind, "turn_ending");
        assert_eq!(decisions[0].answer.as_deref(), Some("asking_a_person"));
        assert_eq!(decisions[0].probability, Some(0.93));
        assert!(!decisions[0].used);
        assert_eq!(decisions[0].cost_usd, Some(0.0000168));
        assert_eq!(decisions[1].kind, "needs_person");
        assert_eq!(decisions[1].answer.as_deref(), Some("yes"));
        assert!(!decisions[1].used);
    }

    #[tokio::test]
    async fn an_unsure_answer_changes_nothing() {
        let stage = stage("unsure").await;
        stage.connect().await;
        stage.answers(json!({
            "ending": choice("asking_a_person", 0.55),
            "needs_person": { "type": "noul", "noul": 0.6 },
        }));

        stage.finish(asked_in_prose()).await;

        assert_eq!(stage.status().await, "blocked", "as without a model");
        assert_eq!(stage.last_note().await, Some((waiting_note(""), true)));
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 2, "what it said is still kept");
        assert!(decisions.iter().all(|decision| !decision.used));
    }

    #[tokio::test]
    async fn an_error_from_the_model_changes_nothing_and_is_recorded() {
        let stage = stage("error").await;
        stage.connect().await;
        stage.fake.lock().unwrap().fails_with = Some(503);

        stage.finish(asked_in_prose()).await;

        assert_eq!(stage.status().await, "blocked");
        assert_eq!(stage.last_note().await, Some((waiting_note(""), true)));
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].answer, None);
        let error = decisions[0].error.clone().unwrap();
        assert!(error.contains("503"), "{error}");
        assert!(error.contains("upstream is down"), "{error}");
    }

    #[tokio::test]
    async fn a_model_that_is_too_slow_changes_nothing() {
        let mut stage = stage("slow").await;
        stage.connect().await;
        stage.engine.decision_timeout = std::time::Duration::from_millis(150);
        stage.fake.lock().unwrap().delay_ms = 1500;
        stage.answers(json!({ "ending": choice("asking_a_person", 0.99) }));

        let started = std::time::Instant::now();
        stage.finish(asked_in_prose()).await;

        assert!(started.elapsed() < std::time::Duration::from_millis(1200));
        assert_eq!(stage.status().await, "blocked");
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 1);
        assert!(decisions[0]
            .error
            .clone()
            .unwrap()
            .contains("did not answer within"));
    }

    /// The decision model only suggests: a turn that recorded no result and
    /// that it reads, surely, as finished still waits for a person. The note
    /// carries the reading; the reading is stored and not used.
    #[tokio::test]
    async fn the_decision_model_only_suggests() {
        let stage = stage("finished").await;
        stage.connect().await;
        stage.answers(json!({
            "ending": choice("done", 0.95),
            "needs_person": { "type": "noul", "noul": 0.03 },
        }));

        let run = stage
            .finish(json!({
                "status": "succeeded",
                "body": "Everything the task asks for was already in place; nothing needed changing.",
            }))
            .await;

        assert_eq!(run.status, "succeeded");
        assert_eq!(stage.status().await, "blocked");
        assert_eq!(
            stage.last_note().await,
            Some((waiting_note(" Jev reads it as finished (0.95)."), true))
        );
        let decisions = stage.decisions().await;
        assert!(decisions.iter().all(|decision| !decision.used));
        assert_eq!(decisions[0].answer.as_deref(), Some("done"));
    }

    /// A review's verdict gates a merge, so the model never supplies one: a
    /// review with no recorded verdict is still left to a person.
    #[tokio::test]
    async fn a_verdict_is_never_taken_from_the_model() {
        let stage = stage("gate").await;
        stage.connect().await;
        stage.answers(json!({
            "ending": choice("approved", 0.99),
            "needs_person": { "type": "noul", "noul": 0.02 },
        }));

        stage
            .finish(json!({ "status": "succeeded", "body": "Looks good to me, ship it." }))
            .await;

        assert_eq!(stage.status().await, "blocked");
        let (note, _) = stage.last_note().await.unwrap();
        assert!(
            note.contains("ended its turn without recording a verdict"),
            "got {note}"
        );
        assert!(stage
            .decisions()
            .await
            .iter()
            .all(|decision| !decision.used));
    }

    #[tokio::test]
    async fn a_recorded_verdict_is_followed_and_the_model_is_not_asked() {
        let stage = stage("recorded").await;
        stage.connect().await;
        stage.answers(json!({ "ending": choice("asking_a_person", 0.99) }));
        stage.record_verdict("done").await;

        stage
            .finish(json!({
                "status": "succeeded",
                "body": "Added the parser.",
                "changed_paths": ["src/parser.rs"],
            }))
            .await;

        assert!(stage.fake.lock().unwrap().asked.is_empty());
        assert_ne!(stage.status().await, "blocked");
    }

    #[tokio::test]
    async fn a_failure_is_categorised_by_the_model_over_the_keyword() {
        let stage = stage("failure").await;
        stage.connect().await;
        stage.answers(json!({ "failure": choice("auth", 0.91) }));

        let run = stage
            .finish(json!({
                "status": "failed",
                "error": "could not upload the artifact: 401 token expired\nlast output line",
            }))
            .await;

        assert_eq!(run.status, "failed");
        assert_eq!(run.failure_category.as_deref(), Some("auth"));
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 1);
        assert_eq!(decisions[0].kind, "failure");
        assert_eq!(decisions[0].marker.as_deref(), Some("artifact_limit"));
        assert!(decisions[0].used);
    }

    #[tokio::test]
    async fn a_run_the_host_stopped_stays_a_runner_failure_whatever_the_model_says() {
        let stage = stage("failure-host").await;
        stage.connect().await;
        stage.answers(json!({ "failure": choice("out_of_memory", 0.99) }));

        let run = stage
            .finish(json!({
                "status": "failed",
                "error": "the host ran out of memory, so this run was stopped: 9 GB",
            }))
            .await;

        assert_eq!(run.failure_category.as_deref(), Some("runner"));
    }

    #[tokio::test]
    async fn an_unsure_failure_reading_keeps_the_keyword_category() {
        let stage = stage("failure-unsure").await;
        stage.connect().await;
        stage.answers(json!({ "failure": choice("quota", 0.4) }));

        let run = stage
            .finish(json!({ "status": "failed", "error": "the provider rejected the model" }))
            .await;

        assert_eq!(run.failure_category.as_deref(), Some("provider"));
        assert!(!stage.decisions().await[0].used);
    }

    #[tokio::test]
    async fn a_cancelled_run_is_never_read() {
        let stage = stage("cancelled").await;
        stage.connect().await;
        stage.answers(json!({ "failure": choice("killed", 0.99) }));
        stage.engine.cancel_run(stage.run).await.unwrap();

        stage
            .finish(json!({ "status": "failed", "error": "the agent exited with Some(143)" }))
            .await;

        assert!(stage.fake.lock().unwrap().asked.is_empty());
        assert_eq!(stage.decisions().await.len(), 0);
    }
}
