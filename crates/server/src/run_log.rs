//! Reading a run's log, `agent.jsonl`, wherever it is: plain while the run is
//! fresh, compressed once its events have been archived.

use crate::event_archive;
use std::path::Path;
use tokio::task;

/// The run log in `dir` as text; empty when there is none or it cannot be
/// read, as a run from before logs existed reads.
pub async fn read(dir: &Path) -> String {
    let dir = dir.to_path_buf();
    task::spawn_blocking(move || event_archive::read_log(&dir))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}
