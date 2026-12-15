//! The notes an unedited release shows, worked out on read the same way for
//! an unsaved release and a saved draft: nothing new, the written text for
//! exactly these tasks, or the plain lines.

use super::key::input_key;
use super::{NotesState, NotesWriting, ResolvedNotes, NOTHING_NEW};
use crate::engine::Engine;
use crate::release_drafts::{plain_notes, DraftTask};
use crate::services::release_writings::{ReleaseWritingService, WritingState};
use anyhow::Result;
use chrono::Utc;
use uuid::Uuid;

impl Engine {
    /// The notes of `repo_id`'s release holding `tasks`, each with its mark.
    pub async fn resolved_notes(
        &self,
        repo_id: Uuid,
        tasks: &[DraftTask],
    ) -> Result<ResolvedNotes> {
        let ticked: Vec<Uuid> = tasks
            .iter()
            .filter(|task| !task.left_out)
            .map(|task| task.issue.id)
            .collect();
        let count = ticked.len() as i64;
        if ticked.is_empty() {
            return Ok(ResolvedNotes {
                text: NOTHING_NEW.into(),
                writing: NotesWriting::none(0),
            });
        }
        let plain = plain_notes(tasks);
        let key = input_key(repo_id, &ticked);
        let Some(row) = ReleaseWritingService::new(&self.db)
            .find(repo_id, &key)
            .await?
        else {
            return Ok(ResolvedNotes {
                text: plain,
                writing: NotesWriting::none(count),
            });
        };
        let writing = |state, written, reason| NotesWriting {
            state,
            written,
            reason,
            task_count: count,
        };
        Ok(match row.state(Utc::now()) {
            WritingState::Ready(text) => ResolvedNotes {
                text,
                writing: writing(NotesState::Ready, true, None),
            },
            WritingState::Writing => ResolvedNotes {
                text: plain,
                writing: writing(NotesState::Writing, false, None),
            },
            WritingState::Failed(reason) => ResolvedNotes {
                text: plain,
                writing: writing(NotesState::Failed, false, Some(reason)),
            },
        })
    }
}
