//! Skills a workspace starts with that no agent carries: the release notes
//! rules, read by the notes writer and edited on the Skills screen.

use super::{new_skill, split_front_matter, SkillService};
use crate::db::now_rfc3339;
use crate::model::Skill;
use crate::services::SettingService;
use crate::skills::{RELEASE_NOTES, RELEASE_NOTES_NAME};
use anyhow::Result;
use hulahoop_entity::prelude::Skills;
use hulahoop_entity::skills::Column;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

impl SkillService<'_> {
    /// Give a workspace the release notes rules, once. After that the skill
    /// is the workspace's own: an edit or a delete is never undone.
    pub async fn seed_release_notes(&self, workspace_id: Uuid) -> Result<()> {
        let marker = format!("release_notes_seeded:{workspace_id}");
        let settings = SettingService::new(self.db);
        if settings.get(&marker).await?.is_some() {
            return Ok(());
        }
        let now = now_rfc3339();
        if self
            .named(workspace_id, RELEASE_NOTES_NAME)
            .await?
            .is_none()
        {
            let (_, description, body) = split_front_matter(RELEASE_NOTES_NAME, "", RELEASE_NOTES);
            let row = new_skill(
                Uuid::now_v7(),
                workspace_id,
                RELEASE_NOTES_NAME,
                &description,
                &body,
                &now,
            );
            Skills::insert(row)
                .exec_without_returning(&self.db.orm)
                .await?;
        }
        settings.set_if_absent(&marker, &now).await?;
        Ok(())
    }

    /// The workspace's skill called `name`, if it has one.
    pub async fn named(&self, workspace_id: Uuid, name: &str) -> Result<Option<Skill>> {
        Skills::find()
            .filter(Column::WorkspaceId.eq(workspace_id))
            .filter(Column::Name.eq(name))
            .one(&self.db.orm)
            .await?
            .map(Skill::try_from)
            .transpose()
    }
}

/// The shipped release notes rules without their front matter.
pub(crate) fn shipped_release_notes() -> String {
    split_front_matter(RELEASE_NOTES_NAME, "", RELEASE_NOTES).2
}
