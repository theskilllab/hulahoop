//! A run that started light and asked for build room.

use super::Run;

impl Run {
    /// Whether the run is running and waits for the build room it asked for.
    pub fn waits_for_room(&self) -> bool {
        self.status == "running" && self.room_asked_at.is_some() && self.room_granted_at.is_none()
    }
}
