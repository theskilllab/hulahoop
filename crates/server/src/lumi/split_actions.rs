//! Lumi's `accept_split` and `reject_split`: a person asks Lumi to decide a
//! proposed split, and applying the proposal decides it as that person, the
//! same way the buttons and the person tools do.

use super::Engine;
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use uuid::Uuid;

impl Engine {
    /// Applies `accept_split` (args `issue`) or `reject_split` (args `issue`,
    /// optional `reason`). Both need the person who applies them.
    pub(super) async fn apply_lumi_split(
        &self,
        workspace_id: Uuid,
        action: &str,
        args: &Value,
        by: Option<Uuid>,
    ) -> Result<()> {
        let by = by.ok_or_else(|| anyhow!("{action} needs a signed-in person to apply it"))?;
        let issue = self.lumi_issue(workspace_id, args).await?;
        match action {
            "accept_split" => {
                self.accept_split(issue.id, by).await?;
            }
            "reject_split" => {
                self.reject_split(issue.id, args["reason"].as_str(), by)
                    .await?;
            }
            other => bail!("“{other}” is not a split action"),
        }
        Ok(())
    }
}
