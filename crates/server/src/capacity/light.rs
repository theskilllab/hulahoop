//! Light turns: runs predicted to need little memory, which may start past a
//! run that waits for memory. No more of them run at once than would leave
//! the waiting run its room on an otherwise idle runner, so it still starts
//! once the heavy runs end, however many light turns arrive.

use super::predicted::Predicted;
use super::reason::Reason;
use super::{Capacity, Need, GIB};
use crate::engine::Engine;
use crate::services::RunService;
use anyhow::Result;

/// The most memory a turn may be predicted to need and still start past a
/// run that waits for memory.
pub const LIGHT_MEMORY: u64 = GIB;

/// Whether a run with this need is light.
pub fn is_light(need: &Need) -> bool {
    need.memory_bytes <= LIGHT_MEMORY
}

/// How many light turns may run at once beside a waiting run that needs
/// `needs` bytes: whole turns of [`LIGHT_MEMORY`] in what an idle runner has
/// beyond that need, none when the runner does not say what it has idle.
pub fn cap(capacity: &Capacity, needs: u64) -> u32 {
    capacity
        .idle_memory_bytes
        .and_then(|idle| idle.checked_sub(needs))
        .map_or(0, |room| {
            u32::try_from(room / LIGHT_MEMORY).unwrap_or(u32::MAX)
        })
}

/// What one claim has learned about passing a hold.
#[derive(Default)]
pub(super) struct Passing {
    /// The task and need of the first run refused for memory.
    waiting: Option<(String, u64)>,
    /// A run was refused for something other than memory. Disk does not come
    /// back when a run ends, so nothing passes it.
    blocked: bool,
    /// The light turns running on the runner, once counted.
    running: Option<u32>,
}

impl Passing {
    /// Notes a run the claim refused. Not called for a run that was let
    /// through a hold, so such a run never becomes the one others wait for.
    pub(super) fn refused(&mut self, key: &str, reason: &Reason) {
        match reason {
            Reason::Memory { needs, .. } => {
                if self.waiting.is_none() {
                    self.waiting = Some((key.to_string(), *needs));
                }
            }
            _ => self.blocked = true,
        }
    }
}

impl Engine {
    /// How many of the runner's running runs are predicted light.
    pub(super) async fn light_running(
        &self,
        runner_id: &str,
        cache: &mut Predicted,
    ) -> Result<u32> {
        let mut light = 0;
        for run in RunService::new(&self.db)
            .running_on_runner(runner_id)
            .await?
        {
            let need = self
                .need_of(&run, cache)
                .await
                .at_least(run.memory_floor_bytes);
            if is_light(&need) {
                light += 1;
            }
        }
        Ok(light)
    }

    /// Why a run under `hold` still waits, or None when it may be tried
    /// anyway: a light turn while the queue waits for memory and fewer light
    /// turns run than the cap allows.
    pub(super) async fn past_hold(
        &self,
        hold: Reason,
        need: &Need,
        runner_id: &str,
        capacity: &Capacity,
        passing: &mut Passing,
        cache: &mut Predicted,
    ) -> Result<Option<Reason>> {
        let waiting = match &passing.waiting {
            Some(waiting) if is_light(need) && !passing.blocked => waiting.clone(),
            _ => return Ok(Some(hold)),
        };
        let running = match passing.running {
            Some(running) => running,
            None => {
                let running = self.light_running(runner_id, cache).await?;
                passing.running = Some(running);
                running
            }
        };
        let (key, needs) = waiting;
        if running < cap(capacity, needs) {
            return Ok(None);
        }
        Ok(Some(Reason::KeptFor { key }))
    }
}
