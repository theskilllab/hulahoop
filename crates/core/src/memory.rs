//! Long-term memory: the pure rules shared by the server and the runner.
//!
//! Agents save a note with the `save_note` tool; the server checks and stores it.
//! Everything here is free of I/O so it can be tested alone.

use std::cmp::Reverse;
use std::collections::HashSet;

/// Memories one run may save.
pub const MEMORY_WRITES_PER_RUN: usize = 3;
/// Word-set overlap (see [`similarity`]) at or above which a new memory in the
/// same scope updates the existing one instead of adding another. The server
/// uses this for dedupe; `fts_query` only ranks the prompt index.
pub const MEMORY_DEDUPE_MIN: f64 = 0.6;
/// The prompt index never costs more than this many estimated tokens.
pub const MEMORY_INDEX_BUDGET_TOKENS: usize = 1500;
pub const MEMORY_TITLE_MAX: usize = 120;
pub const MEMORY_BODY_MAX: usize = 600;
/// A memory unused for this many runs falls to the bottom of the index.
pub const MEMORY_STALE_RUNS: i64 = 40;
/// A memory unused for this many runs is archived.
pub const MEMORY_ARCHIVE_RUNS: i64 = 200;

/// The kinds a memory can have.
pub const KINDS: [&str; 6] = [
    "decision",
    "convention",
    "preference",
    "fact",
    "gotcha",
    "onboarding",
];
/// Whose a memory can be.
pub const SCOPES: [&str; 5] = ["workspace", "project", "person", "agent", "repository"];

/// The kind of a repository's one note on how to work there. Every run in the
/// repository is given it whole, outside the index budget.
pub const ONBOARDING: &str = "onboarding";
/// An onboarding note holds testing, linting and quirks, so it may be longer
/// than other notes and keeps its line breaks.
pub const ONBOARDING_BODY_MAX: usize = 4000;
/// The file a run finds its repository's onboarding note in.
pub const ONBOARDING_FILE: &str = "onboarding.md";

/// The longest body a note of `kind` may have.
pub fn body_max(kind: &str) -> usize {
    if kind == ONBOARDING {
        ONBOARDING_BODY_MAX
    } else {
        MEMORY_BODY_MAX
    }
}

/// A body as it is stored for a note of `kind`: one line for every kind but
/// onboarding, which keeps its lines with their trailing whitespace trimmed.
pub fn clean_body(kind: &str, text: &str) -> String {
    if kind != ONBOARDING {
        return one_line(text);
    }
    let kept: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let lines: Vec<&str> = kept.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryLine {
    pub scope: String,
    pub kind: String,
    pub title: String,
    pub body: String,
}

/// `text` on one line: whitespace runs (newlines included) become one space and
/// other control characters are dropped.
pub fn one_line(text: &str) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Lowercase alphanumeric words, in order.
pub fn normalize_tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Connective words that say nothing about a subject, so two notes sharing only
/// these are not duplicates.
const STOP_WORDS: [&str; 24] = [
    "a", "an", "and", "are", "as", "at", "be", "by", "for", "in", "is", "it", "of", "on", "or",
    "that", "the", "this", "to", "was", "when", "with", "not", "do",
];

fn content_words(text: &str) -> HashSet<String> {
    normalize_tokens(text)
        .into_iter()
        .filter(|word| !STOP_WORDS.contains(&word.as_str()))
        .collect()
}

/// Content-word overlap (Jaccard) from 0 to 1, for spotting near-duplicates.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (content_words(a), content_words(b));
    let union = a.union(&b).count();
    if union == 0 {
        return 0.0;
    }
    a.intersection(&b).count() as f64 / union as f64
}

/// Most words one search query carries; a long task body must not build a query
/// SQLite refuses.
pub const FTS_QUERY_MAX_WORDS: usize = 24;

/// An FTS5 `OR` query of the first distinct words, quoted, or `None` when there
/// is nothing to search for. Quoting keeps user text from being read as FTS
/// syntax, so no word needs to be dropped as a keyword.
pub fn fts_query(text: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let words: Vec<String> = normalize_tokens(text)
        .into_iter()
        .filter(|word| seen.insert(word.clone()))
        .take(FTS_QUERY_MAX_WORDS)
        .map(|word| format!("\"{word}\""))
        .collect();
    (!words.is_empty()).then(|| words.join(" OR "))
}

/// Rough token count: four characters to a token.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count() / 4
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexCandidate {
    pub seq: i64,
    pub scope: String,
    pub kind: String,
    pub title: String,
    pub stale: bool,
    /// Position among the full-text matches for the task, best first.
    pub match_rank: Option<i64>,
    pub use_count: i64,
    pub updated_at: i64,
}

const INDEX_HEADER: &str = "Memory index (open .hulahoop/memory/<file> for the full note):\n";

fn index_line(candidate: &IndexCandidate) -> String {
    format!(
        "- [{} {}] {} ({})\n",
        candidate.scope,
        candidate.kind,
        candidate.title,
        note_file_name(candidate.seq, &candidate.title)
    )
}

/// The candidates that fit `budget` tokens, most relevant first: fresh before
/// stale, then matches, then most used, then newest.
pub fn select_index(mut candidates: Vec<IndexCandidate>, budget: usize) -> Vec<IndexCandidate> {
    candidates.sort_by_key(|c| {
        (
            c.stale,
            c.match_rank.is_none(),
            c.match_rank,
            Reverse(c.use_count),
            Reverse(c.updated_at),
        )
    });
    let mut used = estimate_tokens(INDEX_HEADER);
    let mut chosen = Vec::new();
    for candidate in candidates {
        let cost = estimate_tokens(&index_line(&candidate)).max(1);
        if used + cost > budget {
            break;
        }
        used += cost;
        chosen.push(candidate);
    }
    chosen
}

/// The index text for the prompt; empty when nothing was chosen.
pub fn render_index(chosen: &[IndexCandidate]) -> String {
    if chosen.is_empty() {
        return String::new();
    }
    let lines: String = chosen.iter().map(index_line).collect();
    format!("{INDEX_HEADER}{lines}")
}

/// A file name for a note: `<seq>-<slug>.md`, only `[a-z0-9-]`.
pub fn note_file_name(seq: i64, title: &str) -> String {
    let slug: String = crate::slugify(title).chars().take(40).collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        format!("{seq}.md")
    } else {
        format!("{seq}-{slug}.md")
    }
}
