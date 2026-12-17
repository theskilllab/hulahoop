//! A run that starts light: it holds an allowance until the server grants
//! it build room, and a grant is applied once.

use super::{Meter, Need};
use std::sync::atomic::Ordering;

impl Meter {
    /// What the run is expected to take now: the granted need, else the one
    /// it was claimed with.
    pub fn need(&self) -> Need {
        self.granted.get().copied().unwrap_or(self.first)
    }

    /// Gives the run the build room it was granted. The first grant wins;
    /// `true` when this one was applied.
    pub fn grant(&self, need: Need) -> bool {
        self.granted
            .set(Need {
                light: false,
                ..need
            })
            .is_ok()
    }

    /// A grant that names only its memory, as a heartbeat brings it: the
    /// rank, disk and cores stay those of the first need.
    pub fn grant_memory(&self, bytes: Option<u64>) -> bool {
        self.grant(Need {
            memory_bytes: bytes.unwrap_or(Need::DEFAULT.memory_bytes),
            ..self.first
        })
    }

    /// Whether the run started light and has not been granted build room.
    pub fn is_light(&self) -> bool {
        self.first.light && self.granted.get().is_none()
    }

    /// The memory a light run may hold without asking for build room.
    pub fn allowance(&self) -> u64 {
        self.first.memory_bytes
    }

    /// The agent's process started (`true`) or ended (`false`).
    pub fn agent_runs(&self, live: bool) {
        self.agent_live.store(live, Ordering::Relaxed);
    }

    /// Whether the light ceiling holds now: only for the agent of a light
    /// run, so setup, format and check commands keep the ordinary limit.
    pub fn capped(&self) -> bool {
        self.is_light() && self.agent_live.load(Ordering::Relaxed)
    }
}
