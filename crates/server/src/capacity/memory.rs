//! The memory a run is predicted to need, from the history of runs like it.

use super::{percentile, Measure, DEFAULT_MEMORY, TYPICAL};

/// The typical memory of `history`, its typical largest process and the
/// cores its runs were typically allowed: `(memory_bytes, floor_bytes,
/// measured_cores)`. The defaults for an empty history.
pub(super) fn memory_of(history: &[Measure]) -> (u64, u64, Option<f64>) {
    let memory: Vec<u64> = history.iter().map(|m| m.0.max(0) as u64).collect();
    let floor: Vec<u64> = history
        .iter()
        .filter_map(|m| m.3)
        .map(|bytes| bytes.max(0) as u64)
        .collect();
    let allowed: Vec<f64> = history
        .iter()
        .filter_map(|m| m.4)
        .filter(|cores| *cores >= 1.0)
        .collect();
    let floor_bytes = percentile(&floor, TYPICAL).unwrap_or(0);
    let measured_cores = percentile(&allowed, 50.0);
    // Runs are measured with whatever share of the cores they had, so
    // their peaks are not compared as they are: each says what one core
    // added above its largest process, and the prediction is that, for
    // the cores the history was typically given.
    let per_core: Vec<f64> = history
        .iter()
        .filter_map(|m| {
            let cores = m.4.filter(|cores| *cores >= 1.0)?;
            let above = (m.0.max(0) as u64).saturating_sub(m.3?.max(0) as u64);
            Some(above as f64 / cores)
        })
        .collect();
    let every_run_said = per_core.len() == history.len();
    let memory_bytes = match (percentile(&per_core, TYPICAL), measured_cores) {
        (Some(per_core), Some(cores)) if every_run_said => {
            floor_bytes.saturating_add((per_core * cores) as u64)
        }
        _ => percentile(&memory, TYPICAL).unwrap_or(DEFAULT_MEMORY),
    };
    (memory_bytes, floor_bytes, measured_cores)
}
