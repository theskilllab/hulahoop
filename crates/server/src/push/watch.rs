//! Looking at a workspace: what is new in its Inbox since the last look, and
//! which tasks reached Done. The loop looks after every change that can
//! matter; registering a device looks at once.

use super::message::badge;
use super::rule::{waiting, Item, Kind};
use super::Seen;
use crate::changes::Change;
use crate::engine::Engine;
use crate::services::{IssueService, PushDeviceService};
use anyhow::Result;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

/// What one look found to send, and the badge every message carries.
type Events = (Vec<(Item, Kind)>, u32);

/// Whether a change can move a task in or out of the Inbox; a run's events
/// alone cannot, and reading after each would be wasted.
fn can_matter(change: &Change) -> bool {
    let mut tables = change.tables.iter();
    tables.any(|table| table == "issues" || table == "issue_links")
}

impl Engine {
    /// Looks at every workspace with a device, then at each one a change
    /// names, for as long as the change feed runs.
    pub(crate) async fn push_loop(self: Arc<Self>) {
        if self.push_relay.is_empty() {
            return;
        }
        let mut changes = self.db.changes.subscribe();
        self.push_observe_all().await;
        loop {
            match changes.recv().await {
                Ok(change) => match change.workspace_id {
                    None => self.push_observe_all().await,
                    Some(workspace) if can_matter(&change) => self.push_observe(workspace).await,
                    Some(_) => {}
                },
                Err(RecvError::Lagged(_)) => self.push_observe_all().await,
                Err(RecvError::Closed) => return,
            }
        }
    }

    async fn push_observe_all(&self) {
        match PushDeviceService::new(&self.db).workspaces().await {
            Ok(workspaces) => {
                for workspace in workspaces {
                    self.push_observe(workspace).await;
                }
            }
            Err(error) => tracing::warn!(%error, "could not read which workspaces have devices"),
        }
    }

    /// Looks at the workspace and sends one message per event since the last
    /// look. Nothing is returned: a failed read is logged and the last look
    /// stays as it was.
    pub(crate) async fn push_observe(&self, workspace: Uuid) {
        if self.push_relay.is_empty() {
            return;
        }
        let mut seen = self.push.seen.lock().await;
        match self.push_events(workspace, &mut seen).await {
            Ok((events, badge)) => {
                for (item, kind) in events {
                    self.push_send(workspace, kind, item, badge).await;
                }
            }
            Err(error) => tracing::warn!(%workspace, %error, "could not look at the Inbox"),
        }
    }

    async fn push_events(&self, workspace: Uuid, seen: &mut HashMap<Uuid, Seen>) -> Result<Events> {
        if PushDeviceService::new(&self.db)
            .of_workspace(workspace)
            .await?
            .is_empty()
        {
            seen.remove(&workspace);
            return Ok((Vec::new(), 0));
        }
        let issues = IssueService::new(&self.db);
        let now = Seen {
            items: issues
                .waiting_in(workspace)
                .await?
                .iter()
                .flat_map(waiting)
                .collect(),
            unfinished: issues.unfinished_ids(workspace).await?,
        };
        let Some(before) = seen.get(&workspace) else {
            seen.insert(workspace, now);
            return Ok((Vec::new(), 0));
        };
        let mut events: Vec<(Item, Kind)> = now.items.difference(&before.items).cloned().collect();
        events.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        let gone: Vec<Uuid> = before
            .unfinished
            .difference(&now.unfinished)
            .copied()
            .collect();
        let mut done: Vec<Uuid> = issues
            .statuses_of(&gone)
            .await?
            .into_iter()
            .filter_map(|(id, status)| (status == "done").then_some(id))
            .collect();
        done.sort();
        events.extend(done.into_iter().map(|id| (Item::task(id), Kind::Done)));
        let badge = badge(now.items.len());
        seen.insert(workspace, now);
        Ok((events, badge))
    }
}
