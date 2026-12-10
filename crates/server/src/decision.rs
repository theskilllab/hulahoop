//! The optional decision model: a small model that answers typed questions
//! with a probability instead of writing text. Hulahoop asks it how a turn
//! ended and whether a person is needed, beside what the turn recorded; and
//! why a run failed, falling back to a keyword match whenever
//! the model is absent, slow, wrong or unsure.
//!
//! The model is reached through OpenRouter's Decisions API, which serves
//! TypeSafe's Jev and Cloudflare's Clef behind one request shape: some text
//! (`state`) and a map of typed `questions` go in, a map of typed `answers`
//! comes out. OpenCode Go serves decision models behind the same shape at its
//! own address, paid from the Go plan, so a person who has a Go key needs no
//! other ([`Source`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::env;

/// The connector's provider name in the `connectors` table.
pub const PROVIDER: &str = "decision";
/// The connector's id on the Connectors screen.
pub const ENTRY: &str = "decision";
/// The model asked when none was chosen.
pub const DEFAULT_MODEL: &str = "typesafe/jev-1.14";
/// An answer is acted on, or shown as a suggestion, only at or above this
/// probability.
pub const THRESHOLD: f64 = 0.8;
/// How long the model has to answer. A turn's completion waits for it, so a
/// slow answer is no answer.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How much of a closing message or an error the model is shown. Clef reads
/// about 64,000 tokens and truncates beyond that; the end of a message is
/// where it says how it ended.
const STATE_CHARS: usize = 24_000;

/// Who serves the decision model. Both take the same request and give the
/// same answers; they differ in address, key and the models on offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A pasted OpenRouter key, billed to that account.
    OpenRouter,
    /// The OpenCode Go key already connected for agents, counted against the
    /// Go plan.
    OpenCodeGo,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::OpenCodeGo, Source::OpenRouter];

    pub fn id(self) -> &'static str {
        match self {
            Source::OpenRouter => "openrouter",
            Source::OpenCodeGo => "opencode-go",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Source::OpenRouter => "OpenRouter",
            Source::OpenCodeGo => "OpenCode Go",
        }
    }

    pub fn parse(id: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|source| source.id() == id)
    }

    fn endpoint(self, base: &str) -> String {
        match self {
            Source::OpenRouter => format!("{base}/api/alpha/decisions"),
            Source::OpenCodeGo => format!("{base}/systemone"),
        }
    }
}

/// Where OpenCode Go answers decision requests. `HULAHOOP_OPENCODE_DECISION_API`
/// points a test somewhere else.
pub fn opencode_api_base() -> String {
    env::var("HULAHOOP_OPENCODE_DECISION_API")
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| "https://opencode.ai/inference/go/systemone/v1".to_string())
}

/// A decision model in OpenCode Go's public listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    /// Dollars per million input tokens, when the listing says.
    pub input_price: Option<f64>,
}

/// The decision models in OpenCode Go's model listing: the entries it marks
/// `"type": "decision"`, in its order. The listing is public and needs no key.
pub async fn listed_models(url: &str) -> Result<Vec<Listed>> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let listing: Value = http
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(listing["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["type"] == "decision")
        .filter_map(|model| {
            let id = model["id"].as_str()?;
            Some(Listed {
                id: id.to_string(),
                name: model["name"].as_str().unwrap_or(id).to_string(),
                input_price: model["cost"]["text"]["input"]["price"].as_f64(),
            })
        })
        .collect())
}

/// Where the Decisions API lives. `HULAHOOP_DECISION_API` points a test, or a
/// compatible gateway, somewhere else.
pub fn api_base() -> String {
    env::var("HULAHOOP_DECISION_API")
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| "https://openrouter.ai".to_string())
}

/// The name a person knows a model by: `typesafe/jev-1.14` is "Jev".
pub fn short_name(model: &str) -> &'static str {
    let name = model.rsplit('/').next().unwrap_or(model);
    if name.starts_with("jev") {
        "Jev"
    } else if name.starts_with("clef-flash") {
        "Clef Flash"
    } else if name.starts_with("clef") {
        "Clef"
    } else {
        "the decision model"
    }
}

/// A connected decision model.
#[derive(Debug, Clone)]
pub struct Model {
    pub source: Source,
    pub base: String,
    pub key: String,
    pub model: String,
    /// How long it has to answer; [`TIMEOUT`] outside tests.
    pub timeout: Duration,
    /// Dollars per million input tokens, for a source whose answer carries
    /// token counts but no cost.
    pub input_price: Option<f64>,
}

/// One answer: what the model chose and how sure it is of that.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// The chosen option's key, or `yes` / `no` for a yes-or-no question.
    pub answer: String,
    /// The probability of `answer`.
    pub probability: f64,
}

impl Reading {
    /// Whether the answer is `wanted` with enough probability to act on.
    pub fn is(&self, wanted: &str) -> bool {
        self.answer == wanted && self.probability >= THRESHOLD
    }
}

/// Everything one request returned.
#[derive(Debug, Clone)]
pub struct Asked {
    /// By question key. A question the model refused, or answered in a shape
    /// that was not asked for, is absent: not answered.
    pub answers: HashMap<String, Reading>,
    /// The model that answered, as the API names it.
    pub model: String,
    pub latency_ms: i64,
    pub cost_usd: Option<f64>,
}

/// The end of `text`, cut to what the model is shown, on a character boundary.
fn tail(text: &str) -> &str {
    let count = text.chars().count();
    if count <= STATE_CHARS {
        return text;
    }
    let skip = count - STATE_CHARS;
    match text.char_indices().nth(skip) {
        Some((index, _)) => &text[index..],
        None => text,
    }
}

impl Model {
    /// Asks every question about `state` in one request.
    pub async fn ask(&self, state: &str, questions: Value) -> Result<Asked> {
        let started = Instant::now();
        let http = reqwest::Client::builder()
            .timeout(self.timeout)
            .build()
            .context("building the decision model's HTTP client")?;
        let response = http
            .post(self.source.endpoint(&self.base))
            .bearer_auth(&self.key)
            .json(&json!({
                "model": self.model,
                "state": tail(state),
                "questions": questions,
            }))
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    anyhow!(
                        "the decision model did not answer within {:.0} seconds",
                        self.timeout.as_secs_f64().max(1.0)
                    )
                } else {
                    anyhow!("the decision model could not be reached: {error}")
                }
            })?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let said = body["error"]["message"]
                .as_str()
                .or_else(|| body["error"].as_str())
                .or_else(|| body["message"].as_str())
                .unwrap_or_default();
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                bail!(
                    "{} refused the key ({status}){}",
                    self.source.name(),
                    reason(said)
                );
            }
            bail!("the decision model answered {status}{}", reason(said));
        }
        let mut answers = HashMap::new();
        for (key, answer) in body["answers"].as_object().into_iter().flatten() {
            if let Some(reading) = reading(answer) {
                answers.insert(key.clone(), reading);
            }
        }
        Ok(Asked {
            answers,
            model: body["model"].as_str().unwrap_or(&self.model).to_string(),
            latency_ms: started.elapsed().as_millis() as i64,
            // OpenCode Go reports `cost: 0` for a call its plan covered and
            // the list price beside it; costs are counted at list price.
            cost_usd: body["usage"]["opencode"]["list_cost"]
                .as_f64()
                .or_else(|| body["usage"]["cost"].as_f64())
                .or_else(|| {
                    // Output is free on every decision model priced this way.
                    let tokens = body["usage"]["input_tokens"].as_f64()?;
                    Some(tokens * self.input_price? / 1_000_000.0)
                }),
        })
    }

    /// One small question, to learn whether the key and the model work before
    /// anything is stored.
    pub async fn check(&self) -> Result<()> {
        let asked = self
            .ask(
                "Hello, thank you for your help.",
                json!({ "greeting": { "type": "noul", "instructions": "Is this text a greeting?" } }),
            )
            .await?;
        if !asked.answers.contains_key("greeting") {
            bail!(
                "{} answered, but not the question it was asked; choose another model",
                self.model
            );
        }
        Ok(())
    }
}

fn reason(said: &str) -> String {
    let said = said.trim();
    if said.is_empty() {
        String::new()
    } else {
        format!(": {}", said.chars().take(200).collect::<String>())
    }
}

/// One typed answer as a reading. A refusal, or anything unexpected, is none.
fn reading(answer: &Value) -> Option<Reading> {
    match answer["type"].as_str()? {
        "choice" => {
            let choice = answer["choice"].as_str()?;
            let probability = answer["probabilities"][choice]
                .as_f64()
                .or_else(|| answer["confidence"].as_f64())?;
            Some(Reading {
                answer: choice.to_string(),
                probability,
            })
        }
        "noul" => {
            let yes = answer["noul"].as_f64()?;
            Some(if yes >= 0.5 {
                Reading {
                    answer: "yes".to_string(),
                    probability: yes,
                }
            } else {
                Reading {
                    answer: "no".to_string(),
                    probability: 1.0 - yes,
                }
            })
        }
        _ => None,
    }
}

/// How an agent's turn ended, read from its closing message.
pub const ENDINGS: [&str; 6] = [
    "done",
    "handing_over",
    "asking_a_person",
    "could_not_do",
    "approved",
    "changes_requested",
];

/// What a closing message needs from a person before work can go on.
/// `nothing` is the only answer that needs no person.
pub const NEEDS: [&str; 5] = [
    "nothing",
    "a_decision",
    "a_secret",
    "access",
    "something_else",
];

/// The two questions asked about a closing message.
pub fn turn_questions(changed_files: usize) -> Value {
    json!({
        "ending": {
            "type": "choice",
            "instructions": format!(
                "This is the closing message of a coding agent's turn on a task. The turn changed {changed_files} file(s). How did the turn end?"
            ),
            "criteria": {
                "done": "The agent says its own work on the task is complete.",
                "handing_over": "The agent did part of the work and passes the rest to the next agent, without asking anyone anything.",
                "asking_a_person": "The agent cannot go on until a person answers a question or makes a decision.",
                "could_not_do": "The agent says it could not do the work this turn was for, or cannot go on.",
                "approved": "The agent reviewed someone else's work and accepts it.",
                "changes_requested": "The agent reviewed someone else's work and wants it changed before it is accepted."
            }
        },
        "needs_person": {
            "type": "choice",
            "instructions": "What does this message need from a person before work on the task can continue?",
            "criteria": {
                "nothing": "Work can continue without a person.",
                "a_decision": "A choice or an answer only a person can give.",
                "a_secret": "A key, password, token or sign-in.",
                "access": "A permission, an account or a system the agent cannot reach.",
                "something_else": "Anything else only a person can supply."
            }
        }
    })
}

/// Why a run failed, in the categories Cost control ranks.
pub const FAILURES: [&str; 13] = [
    "auth",
    "rate_limit",
    "network",
    "quota",
    "wrong_model",
    "out_of_memory",
    "killed",
    "timeout",
    "test_failure",
    "conflict",
    "setup",
    "task",
    "other",
];

/// The question asked about a failed run's error.
pub fn failure_questions() -> Value {
    json!({
        "failure": {
            "type": "choice",
            "instructions": "This is how a coding agent's run ended: first the reason, then the end of its output, then its setup log when the agent never started. Why did the run fail?",
            "criteria": {
                "auth": "A login, token or API key was missing, expired or refused.",
                "rate_limit": "The model provider asked to slow down: too many requests for now.",
                "network": "A connection failed, or a provider answered with a server error (5xx) or was overloaded: a passing fault outside the task.",
                "quota": "A plan's usage limit or credit balance was used up.",
                "wrong_model": "The model named does not exist or is not available to this account.",
                "out_of_memory": "A process ran out of memory.",
                "killed": "The process was killed or stopped from outside, not for memory or time.",
                "timeout": "The run took longer than it was allowed.",
                "test_failure": "Tests, a build, a lint or a format check failed.",
                "conflict": "A merge, rebase or version-control conflict.",
                "setup": "The repository's setup command or the preparation of the checkout failed before the agent could work: a broken lockfile, a failed install, a missing program.",
                "task": "The agent could not do the task as written: it is contradictory, impossible, or needs something only a person can supply.",
                "other": "None of the above."
            }
        }
    })
}

/// How a person's typed answer to a proposed split is read. Only `accept`
/// files sub-tasks; anything the model is unsure of decides nothing.
pub const SPLIT_ANSWERS: [&str; 4] = ["accept", "accept_with_change", "reject", "unclear"];

/// The question asked about an answer to a split question. The state is the
/// question followed by the person's answer.
pub fn split_answer_questions() -> Value {
    json!({
        "split_answer": {
            "type": "choice",
            "instructions": "An agent proposed splitting a task into sub-tasks and asked a person to decide. The text is the proposal, then the person's answer. What does the answer decide?",
            "criteria": {
                "accept": "The person agrees to the split exactly as proposed, in any language. A bare yes, ok, go ahead or accept counts.",
                "accept_with_change": "The person agrees to split, but wants something different: the order, the number of sub-tasks or what they contain.",
                "reject": "The person does not want this split: they want one task, or another approach.",
                "unclear": "The answer does not say whether to split: a question back, another subject, or too vague to tell."
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_reads_as_its_winner_and_that_winners_probability() {
        let answer = json!({
            "type": "choice",
            "choice": "asking_a_person",
            "probabilities": { "done": 0.04, "asking_a_person": 0.93, "approved": 0.03 },
            "confidence": 0.9
        });
        let read = reading(&answer).unwrap();
        assert_eq!(read.answer, "asking_a_person");
        assert_eq!(read.probability, 0.93);
        assert!(read.is("asking_a_person"));
        assert!(!read.is("done"));
    }

    #[test]
    fn a_yes_or_no_reads_as_the_likelier_side() {
        let yes = reading(&json!({ "type": "noul", "noul": 0.96 })).unwrap();
        assert_eq!((yes.answer.as_str(), yes.probability), ("yes", 0.96));
        let no = reading(&json!({ "type": "noul", "noul": 0.1 })).unwrap();
        assert_eq!(no.answer, "no");
        assert!((no.probability - 0.9).abs() < 1e-9);
        // Sure of neither: an answer, but not one to act on.
        let unsure = reading(&json!({ "type": "noul", "noul": 0.6 })).unwrap();
        assert!(!unsure.is("yes"));
    }

    #[test]
    fn a_refusal_or_an_unexpected_shape_is_no_answer() {
        assert_eq!(reading(&json!({ "type": "refusal" })), None);
        assert_eq!(reading(&json!({ "type": "choice" })), None);
        assert_eq!(reading(&json!({ "type": "score", "score": 2.0 })), None);
        assert_eq!(reading(&json!("done")), None);
    }

    #[test]
    fn a_long_message_is_shown_from_its_end() {
        let long = format!("{}THE END", "é".repeat(STATE_CHARS + 500));
        let shown = tail(&long);
        assert_eq!(shown.chars().count(), STATE_CHARS);
        assert!(shown.ends_with("THE END"));
        assert_eq!(tail("short"), "short");
    }

    #[test]
    fn models_are_named_the_way_people_say_them() {
        assert_eq!(short_name("typesafe/jev-1.14"), "Jev");
        assert_eq!(short_name("typesafe/jev-1.14-20261014"), "Jev");
        assert_eq!(short_name("cloudflare/clef"), "Clef");
        assert_eq!(short_name("cloudflare/clef-flash"), "Clef Flash");
        assert_eq!(short_name("someone/else"), "the decision model");
    }

    #[test]
    fn every_ending_and_failure_is_an_option_of_its_question() {
        let turn = turn_questions(0);
        for ending in ENDINGS {
            assert!(turn["ending"]["criteria"][ending].is_string(), "{ending}");
        }
        for need in NEEDS {
            assert!(turn["needs_person"]["criteria"][need].is_string(), "{need}");
        }
        let split = split_answer_questions();
        for option in SPLIT_ANSWERS {
            assert!(
                split["split_answer"]["criteria"][option].is_string(),
                "{option}"
            );
        }
        let failure = failure_questions();
        for category in FAILURES {
            assert!(
                failure["failure"]["criteria"][category].is_string(),
                "{category}"
            );
        }
    }

    #[test]
    fn the_needs_are_four_that_go_on_then_four_that_stop() {
        assert_eq!(
            NEEDS,
            [
                "nothing",
                "a_warning",
                "unverified",
                "for_later",
                "an_answer",
                "an_overrule",
                "a_secret",
                "access",
            ]
        );
        for need in BLOCKING_NEEDS {
            assert!(NEEDS.contains(&need), "{need}");
            assert!(need_blocks(need), "{need}");
        }
        for need in [
            "nothing",
            "a_warning",
            "unverified",
            "for_later",
            "a_decision",
            "something_else",
        ] {
            assert!(!need_blocks(need), "{need}");
        }
    }

    #[test]
    fn the_stop_rule_names_the_kind_that_stops() {
        let read = |answer: &str, probability: f64| Reading {
            answer: answer.to_string(),
            probability,
        };
        let overrule = reads_as_stop(
            Some(&read("handing_over", 0.61)),
            Some(&read("an_overrule", 0.78)),
        );
        assert_eq!(overrule, Some(("needs_person", 0.78)));
        let asking = reads_as_stop(
            Some(&read("asking_a_person", 0.75)),
            Some(&read("nothing", 0.6)),
        );
        assert_eq!(asking, Some(("turn_ending", 0.75)));
        let not_tried = reads_as_stop(
            Some(&read("asking_a_person", 0.71)),
            Some(&read("for_later", 0.91)),
        );
        assert_eq!(not_tried, None);
        assert_eq!(STOP_THRESHOLD, 0.7);
    }
}
