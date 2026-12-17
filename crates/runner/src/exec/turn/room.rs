//! The agent's loop for a run that started light: the time it waits for
//! build room is not running time, and holding more than its allowance
//! without asking stops it.

use super::{over_allowance_message, RunWatch};
use hulahoop_core::{StopKind, ROOM_WAIT_MINUTES};
use std::time::Duration;

/// Timeout when the run used its wall clock, not counting `waited`;
/// RoomWait when it waited longer than ROOM_WAIT_MINUTES; else none.
/// RoomWait is checked first.
pub(super) fn out_of_time(
    elapsed: Duration,
    waited: Duration,
    wall_clock: Duration,
) -> Option<StopKind> {
    let most_waiting = Duration::from_secs((ROOM_WAIT_MINUTES as u64).saturating_mul(60));
    if waited > most_waiting {
        return Some(StopKind::RoomWait);
    }
    (elapsed.saturating_sub(waited) > wall_clock).then_some(StopKind::Timeout)
}

/// Whether a light run is over its allowance now: the kernel killed in its
/// group, or it held more than the allowance on this sample and the one
/// before. A sample within the allowance starts the count again.
pub(super) fn over_allowance(held: u64, allowance: u64, kills: u64, strikes: &mut u32) -> bool {
    if kills > 0 {
        return true;
    }
    if held <= allowance {
        *strikes = 0;
        return false;
    }
    *strikes += 1;
    *strikes >= 2
}

/// Why a run that waited too long for build room was stopped.
pub(super) fn room_wait_message() -> String {
    format!("no build room came free in {ROOM_WAIT_MINUTES} minutes, so the run was stopped")
}

/// What the agent's loop keeps between heartbeats for a light run.
#[derive(Default)]
pub(super) struct RoomClock {
    waited: Duration,
    strikes: u32,
}

impl RoomClock {
    /// Once per heartbeat tick, after the sample and the heartbeat: counts
    /// the tick as waiting when the run waits for room, and asks a light run
    /// over its allowance to stop. A granted run is never checked.
    pub(super) fn tick(&mut self, watch: &RunWatch, every: Duration) {
        if watch.waits_for_room() {
            self.waited += every;
        }
        let meter = &watch.meter;
        if !meter.is_light() {
            return;
        }
        let held = meter.held();
        if !over_allowance(
            held,
            meter.allowance(),
            meter.oom_kills(),
            &mut self.strikes,
        ) {
            return;
        }
        let largest = meter.largest();
        let message = over_allowance_message(
            meter.allowance() >> 20,
            held >> 20,
            largest
                .as_ref()
                .map(|(name, bytes)| (name.as_str(), bytes >> 20)),
        );
        watch.stop_for_memory(StopKind::OverAllowance, message);
    }

    /// How long the run has waited for build room so far.
    pub(super) fn waited(&self) -> Duration {
        self.waited
    }
}
