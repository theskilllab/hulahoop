//! What the engine does with a decision model: find the connected one, ask it
//! about a turn or a failure, and keep every answer.
//!
//! Nothing here can fail a run. No connector, an error, a timeout or an unsure
//! answer all come back as "no reading", and the caller goes on with what it
//! would have done without a model.

use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::decision::{self, Asked, Model, Reading};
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
    /// The decision model a person connected, if any, with its key opened.
    pub async fn decision_model(&self) -> Result<Option<Model>> {
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "select secret_ciphertext, plan from connectors where provider = ? and kind = ?",
        )
        .bind(decision::PROVIDER)
        .bind(crate::connectors::KIND_API_KEY)
        .fetch_optional(&self.db.pool)
        .await?;
        let Some((payload, model)) = row else {
            return Ok(None);
        };
        let vault = self.vault()?;
        let Some(key) = Self::open_field(&vault, &payload, "secret") else {
            return Ok(None);
        };
        Ok(Some(Model {
            base: self.decision_api.clone(),
            key,
            model: model
                .filter(|model| !model.trim().is_empty())
                .unwrap_or_else(|| decision::DEFAULT_MODEL.to_string()),
            timeout: self.decision_timeout,
        }))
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
    /// stored whether or not anything acts on them.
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
        // As today: a turn that changed files and gave no marker moves on.
        assert_eq!(stage.status().await, "in_progress");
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

    #[tokio::test]
    async fn a_question_asked_without_the_question_line_reaches_a_person() {
        let stage = stage("asks").await;
        stage.connect().await;
        stage.answers(json!({
            "ending": choice("asking_a_person", 0.93),
            "needs_person": { "type": "noul", "noul": 0.97 },
        }));

        let run = stage.finish(asked_in_prose()).await;

        assert_eq!(run.status, "succeeded");
        assert_eq!(stage.status().await, "blocked");
        let (note, pinned) = stage.last_note().await.unwrap();
        assert!(pinned);
        assert!(
            note.starts_with("Developer is waiting for a person: its closing message asks something (read by Jev, 0.93)."),
            "got {note}"
        );
        // The model was shown the closing message and how many files changed.
        let asked = stage.fake.lock().unwrap().asked.clone();
        assert_eq!(asked.len(), 1);
        assert!(asked[0]["state"].as_str().unwrap().contains("before 1970"));
        assert!(asked[0]["questions"]["ending"]["instructions"]
            .as_str()
            .unwrap()
            .contains("changed 1 file"));
        // Both answers are kept with their probability; the one acted on says so.
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 2);
        assert_eq!(decisions[0].kind, "turn_ending");
        assert_eq!(decisions[0].answer.as_deref(), Some("asking_a_person"));
        assert_eq!(decisions[0].probability, Some(0.93));
        assert!(decisions[0].used);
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

        assert_eq!(stage.status().await, "in_progress", "as without a model");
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

        assert_eq!(stage.status().await, "in_progress");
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
        assert_eq!(stage.status().await, "in_progress");
        let decisions = stage.decisions().await;
        assert_eq!(decisions.len(), 1);
        assert!(decisions[0]
            .error
            .clone()
            .unwrap()
            .contains("did not answer within"));
    }

    /// A turn that changed nothing and gave no verdict is left to a person
    /// without a model. With one that reads it, surely, as finished, the task
    /// moves on instead.
    #[tokio::test]
    async fn a_turn_without_a_verdict_that_reads_as_finished_moves_on() {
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
        assert_ne!(stage.status().await, "blocked");
        let decisions = stage.decisions().await;
        assert!(decisions[0].used);
        assert_eq!(decisions[0].answer.as_deref(), Some("done"));
    }

    /// A review's verdict gates a merge, so the model never supplies one: a
    /// review with no verdict line is still left to a person.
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
        assert!(note.contains("finished without"), "got {note}");
        assert!(stage
            .decisions()
            .await
            .iter()
            .all(|decision| !decision.used));
    }

    #[tokio::test]
    async fn a_marker_is_followed_and_the_model_is_not_asked() {
        let stage = stage("marker").await;
        stage.connect().await;
        stage.answers(json!({ "ending": choice("asking_a_person", 0.99) }));

        stage
            .finish(json!({
                "status": "succeeded",
                "body": "Added the parser.",
                "verdict": "done",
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
