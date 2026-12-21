//! Sending one message through the relay: its key, its daily limit, and the
//! devices it says are gone. Nothing here returns an error to a caller; a
//! log line never holds a device token or the key.

use super::message::{Device, Message, MAX_DEVICES};
use super::relay::{self, Answer, Registered};
use super::rule::{Item, Kind};
use crate::engine::Engine;
use crate::services::push_devices::PushDevice;
use crate::services::{PushDeviceService, SettingService};
use chrono::{DateTime, Days, NaiveTime, Utc};
use uuid::Uuid;

const KEY: &str = "push_relay_key";
const KEY_OF: &str = "push_relay_of";
const PAUSED_UNTIL: &str = "push_paused_until";

/// The relay's limit lifts at the next UTC midnight when it does not say.
fn next_midnight() -> String {
    let tomorrow = Utc::now().date_naive() + Days::new(1);
    tomorrow.and_time(NaiveTime::MIN).and_utc().to_rfc3339()
}

impl Engine {
    /// Sends `(kind, item)` to every device of the workspace, in groups of
    /// [`MAX_DEVICES`].
    pub(super) async fn push_send(&self, workspace: Uuid, kind: Kind, item: Item, badge: u32) {
        if self.push_paused().await {
            return;
        }
        let devices = match PushDeviceService::new(&self.db)
            .of_workspace(workspace)
            .await
        {
            Ok(devices) if !devices.is_empty() => devices,
            Ok(_) => return,
            Err(error) => return tracing::warn!(%error, "could not read the devices"),
        };
        let Some(mut key) = self.push_key().await else {
            return;
        };
        for group in devices.chunks(MAX_DEVICES) {
            let message = Message {
                kind,
                item: item.clone(),
                badge,
                devices: group.iter().map(Device::from).collect(),
            };
            if !self.push_group(&mut key, &message, group).await {
                return;
            }
        }
    }

    /// Sends one group; a key the relay does not know is replaced once and
    /// the group sent again. Whether the next group may go.
    async fn push_group(&self, key: &mut String, message: &Message, group: &[PushDevice]) -> bool {
        let client = &self.push.client;
        let mut answer = relay::send(client, &self.push_relay, key, message).await;
        if matches!(answer, Answer::UnknownKey) {
            self.push_setting(KEY_OF, "").await;
            let Some(fresh) = self.push_key().await else {
                return false;
            };
            *key = fresh;
            answer = relay::send(client, &self.push_relay, key, message).await;
        }
        match answer {
            Answer::Sent { results } => {
                for result in results.iter().filter(|r| r.status == "invalid_token") {
                    self.push_forget(group.get(result.device)).await;
                }
                true
            }
            Answer::LimitReached { lifts_at } => {
                self.push_pause(lifts_at).await;
                false
            }
            Answer::UnknownKey => warned("the relay refused the key it had just issued"),
            Answer::Unavailable => warned("the relay is not ready to send"),
            Answer::Refused => warned("the relay refused the message"),
            Answer::Failed => warned("could not reach the relay"),
        }
    }

    async fn push_forget(&self, device: Option<&PushDevice>) {
        let Some(device) = device else { return };
        if let Err(error) = PushDeviceService::new(&self.db).forget(device.id).await {
            tracing::warn!(%error, "could not forget a dead device");
        }
    }

    /// The key the relay issued to this server at this address, registering
    /// for one when there is none.
    async fn push_key(&self) -> Option<String> {
        let vault = match self.vault() {
            Ok(vault) => vault,
            Err(error) => return warned_none(&error.to_string()),
        };
        let settings = SettingService::new(&self.db);
        let of = settings.get(KEY_OF).await.ok().flatten();
        let sealed = settings.get(KEY).await.ok().flatten();
        if let (Some(of), Some(sealed)) = (of, sealed) {
            if of == self.push_relay {
                if let Ok(key) = vault.open_string(&sealed) {
                    return Some(key);
                }
            }
        }
        match relay::register(&self.push.client, &self.push_relay).await {
            Registered::Key(key) => {
                let sealed = vault.seal_string(&key).ok()?;
                self.push_setting(KEY, &sealed).await;
                self.push_setting(KEY_OF, &self.push_relay).await;
                Some(key)
            }
            Registered::LimitReached { lifts_at } => {
                self.push_pause(lifts_at).await;
                None
            }
            Registered::Failed => warned_none("could not register with the relay"),
        }
    }

    async fn push_pause(&self, lifts_at: Option<String>) {
        let until = lifts_at
            .filter(|at| DateTime::parse_from_rfc3339(at).is_ok())
            .unwrap_or_else(next_midnight);
        tracing::info!(%until, "the push relay's daily limit is reached; sending waits until it lifts");
        self.push_setting(PAUSED_UNTIL, &until).await;
    }

    async fn push_paused(&self) -> bool {
        let until = SettingService::new(&self.db).get(PAUSED_UNTIL).await;
        let until = until.ok().flatten();
        until
            .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
            .is_some_and(|at| at > Utc::now())
    }

    async fn push_setting(&self, key: &str, value: &str) {
        if let Err(error) = SettingService::new(&self.db).set(key, value).await {
            tracing::warn!(%error, key, "could not store a push setting");
        }
    }
}

fn warned(what: &str) -> bool {
    tracing::warn!("{what}");
    false
}

fn warned_none(what: &str) -> Option<String> {
    tracing::warn!("{what}");
    None
}
