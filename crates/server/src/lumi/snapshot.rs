//! What Lumi is handed about the workspace in its prompt: enough for an easy
//! question to take one round. Everything else it reads with the person tools.

use crate::engine::Engine;
use crate::routines::schedule::zone_named;
use crate::services::issues::OPEN_STATUSES;
use crate::services::{IssueService, ProjectService, UserService, WorkspaceService};
use anyhow::Result;
use chrono::Utc;
use serde_json::{json, Map, Value};
use uuid::Uuid;

impl Engine {
    /// The workspace, who asks, today's date, the workspace's time zone and
    /// whether an owner set it, the projects with how many open tasks each
    /// has, and the open tasks counted by status.
    pub async fn lumi_snapshot(&self, workspace_id: Uuid, asked_by: Uuid) -> Result<Value> {
        let workspace = WorkspaceService::new(&self.db).get(workspace_id).await?;
        let asker = UserService::new(&self.db).find(asked_by).await?;
        let projects = ProjectService::new(&self.db).list(workspace_id).await?;
        let open = IssueService::new(&self.db)
            .open_counts(workspace_id)
            .await?;

        let mut counts: Map<String, Value> = OPEN_STATUSES
            .iter()
            .map(|status| (status.to_string(), json!(0)))
            .collect();
        for (_, status, count) in &open {
            let before = counts
                .get(status)
                .and_then(Value::as_i64)
                .unwrap_or_default();
            let total = before + count;
            counts.insert(status.clone(), json!(total));
        }
        let open_in = |project: Uuid| -> i64 {
            open.iter()
                .filter(|(of, ..)| *of == Some(project))
                .map(|(.., count)| count)
                .sum()
        };
        let projects: Vec<Value> = projects
            .iter()
            .map(|project| {
                json!({
                    "id": project.id,
                    "name": project.name,
                    "prefix": project.key_prefix(),
                    "open": open_in(project.id),
                })
            })
            .collect();
        Ok(json!({
            "workspace": { "id": workspace.id, "name": workspace.name },
            "asked_by": asker.map_or_else(|| "someone".to_string(), |user| user.name),
            "today": Utc::now().date_naive().to_string(),
            "time_zone": zone_named(workspace.time_zone.as_deref()).name(),
            "time_zone_set": workspace.time_zone.is_some(),
            "projects": projects,
            "counts": counts,
        }))
    }
}
