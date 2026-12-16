//! The server's answer to a run's heartbeat.

use serde_json::Value;

/// What the server thinks of a run, as its heartbeat's reply says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Beat {
    /// `running`, or `cancelled` or `failed` for a run the server stopped;
    /// none from a server too old to say.
    pub status: Option<String>,
    /// Where the run's request for build room stands; none when it asked
    /// for none or the server does not say.
    pub room: Option<Room>,
}

/// Where a run's request for build room stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// It asked and waits.
    Waiting,
    /// It was granted this much memory; none when the server named no figure.
    Granted(Option<u64>),
}

impl Beat {
    /// Reads a heartbeat's reply. A room state this build does not know
    /// reads as no room.
    pub fn from_reply(reply: &Value) -> Beat {
        let room = &reply["room"];
        let room = match room["state"].as_str() {
            Some("waiting") => Some(Room::Waiting),
            Some("granted") => Some(Room::Granted(room["need"]["memoryBytes"].as_u64())),
            _ => None,
        };
        Beat {
            status: reply["status"].as_str().map(str::to_string),
            room,
        }
    }
}
