//! Skills a workspace starts with that no agent carries: the release notes
//! rules, read by the notes writer and edited on the Skills screen.

use super::{split_front_matter, SkillService};
use crate::db::now_rfc3339;
use crate::model::Skill;
use crate::skills::{RELEASE_NOTES, RELEASE_NOTES_NAME};
use anyhow::Result;
use uuid::Uuid;

impl SkillService<'_> {
    /// Give a workspace the release notes rules, once. After that the skill
    /// is the workspace's own: an edit or a delete is never undone.
    pub async fn seed_release_notes(&self, workspace_id: Uuid) -> Result<()> {
        let marker = format!("release_notes_seeded:{workspace_id}");
        let seeded: Option<(String,)> = sqlx::query_as("select value from meta where key = ?")
            .bind(&marker)
            .fetch_optional(&self.db.pool)
            .await?;
        if seeded.is_some() {
            return Ok(());
        }
        let now = now_rfc3339();
        if self
            .named(workspace_id, RELEASE_NOTES_NAME)
            .await?
            .is_none()
        {
            let (_, description, body) = split_front_matter(RELEASE_NOTES_NAME, "", RELEASE_NOTES);
            sqlx::query(
                "insert into skills (id, workspace_id, name, description, source, created_at, updated_at)
                 values (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::now_v7())
            .bind(workspace_id)
            .bind(RELEASE_NOTES_NAME)
            .bind(&description)
            .bind(&body)
            .bind(&now)
            .bind(&now)
            .execute(&self.db.pool)
            .await?;
        }
        sqlx::query("insert or ignore into meta (key, value) values (?, ?)")
            .bind(&marker)
            .bind(&now)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The workspace's skill called `name`, if it has one.
    pub async fn named(&self, workspace_id: Uuid, name: &str) -> Result<Option<Skill>> {
        Ok(sqlx::query_as::<_, Skill>(
            "select * from skills where workspace_id = ? and name = ? limit 1",
        )
        .bind(workspace_id)
        .bind(name)
        .fetch_optional(&self.db.pool)
        .await?)
    }
}

/// The shipped release notes rules without their front matter.
pub(crate) fn shipped_release_notes() -> String {
    split_front_matter(RELEASE_NOTES_NAME, "", RELEASE_NOTES).2
}
