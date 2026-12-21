//! The one message the relay is handed per event. The relay refuses any key
//! it does not know, so these types are the whole of what leaves the server.

use super::rule::{Item, Kind};
use crate::services::push_devices::PushDevice;
use serde::Serialize;

/// The most devices one send may name; more go in further sends.
pub(crate) const MAX_DEVICES: usize = 20;
/// The largest badge the relay accepts.
const MAX_BADGE: u32 = 99_999;

/// One notification for some of a workspace's devices.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Message {
    pub(crate) kind: Kind,
    pub(crate) item: Item,
    pub(crate) badge: u32,
    pub(crate) devices: Vec<Device>,
}

/// A device as the relay addresses it.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Device {
    pub(crate) platform: String,
    pub(crate) token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) environment: Option<String>,
    /// Sent only as `false`: the relay plays a sound when it is absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sound: Option<bool>,
}

impl From<&PushDevice> for Device {
    fn from(device: &PushDevice) -> Self {
        Self {
            platform: device.platform.clone(),
            token: device.token.clone(),
            environment: device.environment.clone(),
            sound: (!device.sound).then_some(false),
        }
    }
}

/// The badge for `count` waiting items, within what the relay accepts.
pub(crate) fn badge(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX).min(MAX_BADGE)
}
