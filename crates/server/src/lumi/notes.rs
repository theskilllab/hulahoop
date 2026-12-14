//! The notes Lumi is given with a question: the asker's own, always, and the
//! shared notes that apply, picked by the decision model when one is
//! connected and by the notes search when not. Giving a note writes nothing.

use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use hulahoop_core::memory::fts_query;
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::decision::Model;
use crate::engine::Engine;
use crate::services::memories::LumiNote;
use crate::services::MemoryService;

mod pick;

pub(crate) use pick::state;

/// The most of the asker's own notes given.
pub(crate) const ABOUT_MAX: usize = 12;
/// The most shared notes given.
pub(crate) const SHARED_MAX: usize = 8;
/// The most shared notes the decision model is asked about.
pub(crate) const PICK_CANDIDATES: usize = 30;
/// How long the question waits for the pick before the search decides.
pub(crate) const PICK_TIMEOUT: Duration = Duration::from_secs(4);
/// How much of a note's body the decision model is shown.
pub(crate) const FIRST_LINE_CHARS: usize = 160;

/// How many notes did not fit.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LeftOut {
    pub about_you: i64,
    pub shared: i64,
}

/// One request to the decision model, as the job's payload keeps it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pick {
    pub model: String,
    pub latency_ms: i64,
    pub cost_usd: Option<f64>,
    /// Why the search decided instead; none when the model did.
    pub error: Option<String>,
}

/// The notes given with one question, and how the shared ones were chosen.
#[derive(Debug, Clone)]
pub struct GivenNotes {
    /// The asker's private notes, newest change first.
    pub about_you: Vec<LumiNote>,
    /// Shared notes, in the order chosen.
    pub shared: Vec<LumiNote>,
    pub left_out: LeftOut,
    /// `decision_model` or `search`.
    pub chosen_by: &'static str,
    /// The request made, when one was.
    pub pick: Option<Pick>,
}

/// The shared half of [`GivenNotes`].
struct Shared {
    notes: Vec<LumiNote>,
    left_out: i64,
    chosen_by: &'static str,
    pick: Option<Pick>,
}

#[derive(Serialize)]
struct OwnNote<'a> {
    id: Uuid,
    kind: &'a str,
    title: &'a str,
    body: &'a str,
    updated: String,
}

#[derive(Serialize)]
struct SharedNote<'a> {
    id: Uuid,
    scope: &'a str,
    of: Option<&'a str>,
    kind: &'a str,
    title: &'a str,
    body: &'a str,
    updated: String,
}

#[derive(Serialize)]
struct Section<'a> {
    about_you: Vec<OwnNote<'a>>,
    shared: Vec<SharedNote<'a>>,
    left_out: &'a LeftOut,
}

fn updated(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl GivenNotes {
    /// The `## Notes` section, or "" when nothing is given and nothing left out.
    pub fn render(&self) -> Result<String> {
        if self.about_you.is_empty()
            && self.shared.is_empty()
            && self.left_out == LeftOut::default()
        {
            return Ok(String::new());
        }
        let section = Section {
            about_you: self.about_you.iter().map(own_note).collect(),
            shared: self.shared.iter().map(shared_note).collect(),
            left_out: &self.left_out,
        };
        Ok(format!(
            "\n## Notes\n\n```json\n{}\n```\n",
            serde_json::to_string_pretty(&section)?
        ))
    }

    /// What the job's payload keeps under `notes`.
    pub fn record(&self) -> Value {
        let given: Vec<Uuid> = self
            .about_you
            .iter()
            .chain(&self.shared)
            .map(|n| n.id)
            .collect();
        json!({
            "given": given,
            "left_out": self.left_out,
            "chosen_by": self.chosen_by,
            "pick": self.pick,
        })
    }
}

fn own_note(note: &LumiNote) -> OwnNote<'_> {
    OwnNote {
        id: note.id,
        kind: &note.kind,
        title: &note.title,
        body: &note.body,
        updated: updated(note.updated_at),
    }
}

fn shared_note(note: &LumiNote) -> SharedNote<'_> {
    SharedNote {
        id: note.id,
        scope: &note.scope,
        of: note.of.as_deref(),
        kind: &note.kind,
        title: &note.title,
        body: &note.body,
        updated: updated(note.updated_at),
    }
}

impl Engine {
    /// The notes `asked_by` is given with `question`. It only reads.
    pub async fn lumi_notes(
        &self,
        workspace: Uuid,
        asked_by: Uuid,
        question: &str,
        context: Option<&str>,
    ) -> Result<GivenNotes> {
        let (about_you, total) = MemoryService::new(&self.db)
            .about(workspace, asked_by, count(ABOUT_MAX))
            .await?;
        let words = fts_query(question);
        let shared = match self.connected_decision_model().await {
            Some(model) => {
                let state = state(question, context);
                self.picked_notes(workspace, words.as_deref(), model, &state)
                    .await?
            }
            None => self.searched_notes(workspace, words.as_deref()).await?,
        };
        Ok(GivenNotes {
            left_out: LeftOut {
                about_you: total - count(about_you.len()),
                shared: shared.left_out,
            },
            about_you,
            shared: shared.notes,
            chosen_by: shared.chosen_by,
            pick: shared.pick,
        })
    }

    /// `lumi_notes` rendered and recorded, or nothing when gathering failed:
    /// a question to Lumi is never refused for its notes.
    pub(crate) async fn lumi_notes_or_none(
        &self,
        workspace: Uuid,
        asked_by: Uuid,
        question: &str,
        context: Option<&str>,
    ) -> (String, Value) {
        let given = self
            .lumi_notes(workspace, asked_by, question, context)
            .await
            .and_then(|notes| Ok((notes.render()?, notes.record())));
        given.unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "could not gather Lumi's notes"
            );
            (String::new(), Value::Null)
        })
    }

    /// The decision model, or none when there is none or it cannot be read.
    async fn connected_decision_model(&self) -> Option<Model> {
        self.decision_model().await.unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "could not read the decision model"
            );
            None
        })
    }

    async fn matching_notes(
        &self,
        workspace: Uuid,
        words: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<LumiNote>, i64)> {
        let Some(words) = words else {
            return Ok((Vec::new(), 0));
        };
        MemoryService::new(&self.db)
            .shared_matching(workspace, words, count(limit))
            .await
    }

    async fn searched_notes(&self, workspace: Uuid, words: Option<&str>) -> Result<Shared> {
        let (notes, total) = self.matching_notes(workspace, words, SHARED_MAX).await?;
        Ok(searched(notes, total, None))
    }

    /// The search's matches come first among the candidates, then the notes
    /// changed last, so the model sees what the search would have given.
    async fn picked_notes(
        &self,
        workspace: Uuid,
        words: Option<&str>,
        model: Model,
        state: &str,
    ) -> Result<Shared> {
        let (matches, total) = self
            .matching_notes(workspace, words, PICK_CANDIDATES)
            .await?;
        let recent = MemoryService::new(&self.db)
            .shared_recent(workspace, count(PICK_CANDIDATES))
            .await?;
        let mut candidates = matches.clone();
        for note in recent {
            if !candidates.iter().any(|c| c.id == note.id) {
                candidates.push(note);
            }
        }
        candidates.truncate(PICK_CANDIDATES);
        if candidates.is_empty() {
            return Ok(searched(matches, total, None));
        }
        let picked = pick::pick(model, state, &candidates).await;
        let Some(chosen) = picked.chosen else {
            return Ok(searched(matches, total, Some(picked.pick)));
        };
        Ok(Shared {
            left_out: count(picked.yes - chosen.len()),
            notes: chosen
                .into_iter()
                .map(|at| candidates[at].clone())
                .collect(),
            chosen_by: "decision_model",
            pick: Some(picked.pick),
        })
    }
}

/// The search's first [`SHARED_MAX`] matches of `total`.
fn searched(mut matches: Vec<LumiNote>, total: i64, pick: Option<Pick>) -> Shared {
    matches.truncate(SHARED_MAX);
    Shared {
        left_out: total - count(matches.len()),
        notes: matches,
        chosen_by: "search",
        pick,
    }
}
