//! A run's report of its own end that the server cannot read.
//!
//! The runner posts it again in a bare form, but if that never arrives the
//! run is left for the reaper; the refusal is kept on the run so the reaper
//! can name it instead of a silent runner.

use crate::engine::Engine;
use crate::services::RunService;
use axum::extract::rejection::JsonRejection;
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

/// Logs and records the refusal of `run`'s report, and answers with the
/// rejection's own status and text: a body refused as too large still
/// reaches the runner as 413, so it sends its minimal form.
pub(super) async fn refuse(engine: &Engine, run: Uuid, rejection: JsonRejection) -> Response {
    let refusal = rejection.body_text();
    tracing::error!(%run, refusal, "refused a run's report of its end");
    if let Err(error) = RunService::new(&engine.db)
        .note_refused_report(run, &refusal)
        .await
    {
        tracing::warn!(%run, "recording a refused report: {error:#}");
    }
    rejection.into_response()
}
