//! What a run is told about its repository's environment and commands.

use crate::db::Db;
use crate::model::Repo;
use crate::services::RepoService;
use anyhow::Result;
use serde_json::{json, Value};

/// The envelope's `repository` section: the environment the repository
/// records and its two commands. A run that onboards the repository (`onboarding`) is
/// sent no commands: it tries them itself, and a recorded setup that broke
/// must not stop the run that repairs it. `null` for a run with no
/// repository.
pub(super) fn section(repo: Option<&Repo>, onboarding: bool) -> Value {
    let Some(repo) = repo else {
        return Value::Null;
    };
    let command = |text: &str| {
        if onboarding {
            String::new()
        } else {
            text.to_string()
        }
    };
    json!({
        "environment": repo.environment,
        "setup_command": command(&repo.setup_command),
        "format_command": command(&repo.format_command),
    })
}

/// [`section`] with what the repository records for its runs' tools: the
/// approved folders (`tool_folders`, each `{path, on_path}`) and the cache
/// variable names (`cache_variables`). Each is left out while it is empty,
/// which the runner reads as none.
pub(super) async fn section_for_run(
    db: &Db,
    repo: Option<&Repo>,
    onboarding: bool,
) -> Result<Value> {
    let mut section = section(repo, onboarding);
    let Some(repo) = repo else {
        return Ok(section);
    };
    let folders: Vec<Value> = RepoService::new(db)
        .tool_folders(repo.id)
        .await?
        .into_iter()
        .filter(|folder| folder.state == "approved")
        .map(|folder| json!({ "path": folder.path, "on_path": folder.on_path }))
        .collect();
    if !folders.is_empty() {
        section["tool_folders"] = json!(folders);
    }
    let names: Vec<&str> = repo.cache_variables.lines().collect();
    if !names.is_empty() {
        section["cache_variables"] = json!(names);
    }
    Ok(section)
}
