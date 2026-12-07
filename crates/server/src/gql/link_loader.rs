//! Batched reads of sub-tasks and parents. A list of tasks that asks each for
//! its `subTasks` or `parent` costs one query for the whole list, not one per
//! task. The loader keeps no cache, so every request reads what is stored now.

use crate::engine::Engine;
use crate::model::Issue;
use crate::services::IssueLinkService;
use anyhow::Error;
use async_graphql::dataloader::Loader;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

/// The key for a task's sub-tasks, in order.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SubTasksOf(pub Uuid);

/// The key for a task's parent.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParentOf(pub Uuid);

/// Reads the `part_of` links of many tasks at once.
pub struct LinkLoader {
    engine: Arc<Engine>,
}

impl LinkLoader {
    /// A loader reading through `engine`'s database.
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }
}

impl Loader<SubTasksOf> for LinkLoader {
    type Value = Vec<Issue>;
    type Error = Arc<Error>;

    async fn load(
        &self,
        keys: &[SubTasksOf],
    ) -> Result<HashMap<SubTasksOf, Vec<Issue>>, Arc<Error>> {
        let parents: Vec<Uuid> = keys.iter().map(|key| key.0).collect();
        let rows = IssueLinkService::new(&self.engine.db)
            .sub_tasks_of(&parents)
            .await?;
        let mut found: HashMap<SubTasksOf, Vec<Issue>> = HashMap::new();
        for (parent, issue) in rows {
            found.entry(SubTasksOf(parent)).or_default().push(issue);
        }
        Ok(found)
    }
}

impl Loader<ParentOf> for LinkLoader {
    type Value = Issue;
    type Error = Arc<Error>;

    async fn load(&self, keys: &[ParentOf]) -> Result<HashMap<ParentOf, Issue>, Arc<Error>> {
        let children: Vec<Uuid> = keys.iter().map(|key| key.0).collect();
        let rows = IssueLinkService::new(&self.engine.db)
            .parents_of(&children)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(child, parent)| (ParentOf(child), parent))
            .collect())
    }
}
