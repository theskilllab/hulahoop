//! A release's notes written by the workspace's Lumi harness from the ticked
//! tasks. The writer reads with read-only person tools and answers with the
//! notes; the server stores them in `release_writings`, keyed by the tasks,
//! and never in `releases.notes`, so a person's edit is never replaced.

use uuid::Uuid;

mod brief;
mod clean;
mod complete;
mod key;
mod resolve;
mod writer;

#[cfg(test)]
mod tests;

pub use writer::WRITER_PROMPT;

/// What the notes say when no task is ticked: nothing is invented.
pub const NOTHING_NEW: &str = "Nothing new in this release.";

/// The notes to show, and where their writing stands.
#[derive(Debug, Clone)]
pub struct ResolvedNotes {
    pub text: String,
    pub writing: NotesWriting,
}

/// Where the writing of a set of tasks stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesWriting {
    pub state: NotesState,
    /// True only when the notes shown are a writing's text.
    pub written: bool,
    /// Why the last writing failed.
    pub reason: Option<String>,
    /// The ticked tasks the notes are about.
    pub task_count: i64,
}

/// The state of a writing, as the app shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesState {
    /// No writer, no ticked task, never asked, or notes a person edited.
    None,
    Writing,
    Ready,
    Failed,
}

impl NotesWriting {
    /// Nothing is being written about `task_count` tasks.
    pub fn none(task_count: i64) -> Self {
        NotesWriting {
            state: NotesState::None,
            written: false,
            reason: None,
            task_count,
        }
    }
}

/// A request for the notes of a release, as the preview takes it.
#[derive(Debug, Clone, Default)]
pub struct WriteNotes {
    pub repo_id: Uuid,
    pub commit: Option<String>,
    pub prerelease: bool,
    pub left_out: Vec<Uuid>,
    /// Write again even when notes for these tasks exist.
    pub again: bool,
}
