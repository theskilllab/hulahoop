//! A task's checkout and a scratch directory: locks, ownership, and the files
//! written into them for the agent.

use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::{fs, result};
use tokio::sync;
use tokio::sync::RwLock;

/// The lock that makes changes to one mirror take turns inside this runner:
/// clones, fetches, workspaces, carries, bookmarks, pushes, abandons. jj
/// records every one as an operation, and two at once in one repository leave
/// divergent operations behind. One map serves every executor and lane, so
/// concurrent runs, jobs and Lumi all wait on the same lock per mirror.
pub(super) fn mirror_lock(path: &Path) -> Arc<sync::Mutex<()>> {
    static LOCKS: PathLocks<sync::Mutex<()>> = OnceLock::new();
    path_lock(&LOCKS, path)
}

/// The lock that gives a task's checkout to one run at a time, and keeps a
/// cleanup from deleting it under a run. The server allows one live run per
/// task, but a run it cancelled or declared dead can still be finishing here
/// when the next one, or the cleanup, comes. Taken before a mirror's lock.
pub(super) fn checkout_lock(path: &Path) -> Arc<sync::Mutex<()>> {
    static LOCKS: PathLocks<sync::Mutex<()>> = OnceLock::new();
    path_lock(&LOCKS, path)
}

/// Held shared by every run with a checkout of the mirror, for the whole
/// run, and alone by forgetting the mirror: its checkouts are workspaces of it.
pub(super) fn mirror_use(path: &Path) -> Arc<RwLock<()>> {
    static LOCKS: PathLocks<RwLock<()>> = OnceLock::new();
    path_lock(&LOCKS, path)
}

type PathLocks<L> = OnceLock<Mutex<HashMap<PathBuf, Arc<L>>>>;

/// The one lock `locks` keeps for `path`, shared by every executor and lane.
pub(super) fn path_lock<L: Default>(locks: &'static PathLocks<L>, path: &Path) -> Arc<L> {
    let mut locks = locks
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.entry(path.to_path_buf()).or_default().clone()
}

/// A bookmark's name on the remote the mirror was cloned from; empty for no
/// bookmark.
pub(super) fn on_origin(bookmark: &str) -> String {
    let bookmark = bookmark.trim();
    if bookmark.is_empty() {
        String::new()
    } else {
        format!("{bookmark}@origin")
    }
}

/// The checkout of the task `issue` in project `project`, derived here instead
/// of taken from the server: the runner rebuilds and deletes this directory, so
/// it is only ever one under the data directory's `checkouts/` that it owns.
pub(super) fn owned_checkout(data_dir: &Path, project: &Value, issue: &Value) -> Result<PathBuf> {
    let id = |value: &Value, what: &str| {
        value
            .as_str()
            .and_then(|raw| uuid::Uuid::parse_str(raw.trim()).ok())
            .with_context(|| format!("the server named no {what} for the task's checkout"))
    };
    let project = id(project, "project")?;
    let issue = id(issue, "task")?;
    let checkout = contract::checkout_dir(data_dir, &project.to_string(), &issue);
    if !contract::is_owned_checkout(data_dir, &checkout) {
        bail!(
            "refusing to use {}: a task checkout must be a real directory under {}",
            checkout.display(),
            data_dir.join("checkouts").display()
        );
    }
    Ok(checkout)
}

/// What the agent is told when moving the task onto the newest base conflicted.
/// Resolving them comes first: a head with conflicts cannot be pushed or merged.
pub(super) fn conflict_note(landing: &str, conflicts: &[String]) -> String {
    let files = conflicts
        .iter()
        .map(|path| format!("- `{path}`"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "\n\nBefore this turn the loop moved the task's work onto the newest `{landing}`, and these files conflict:\n{files}\n\nIf your turn changes the work, resolve them first: edit each file so it keeps both `{landing}`'s changes and the task's intent, and remove every conflict marker; `jj resolve --list` must print nothing before you finish, or the turn's work is not published. A review judges the work as it will land, conflicts included."
    )
}

/// What the agent is told when an earlier attempt at this turn failed and its
/// changes were brought into the checkout.
pub(super) fn unfinished_note() -> &'static str {
    "\n\nAn earlier attempt at this turn was cut short before it ended. What it had changed is already in the checkout, as uncommitted work of this turn. Read those changes first, check that they hold, and carry on from them instead of starting over."
}

/// Whether the server sent a run for a task with no repository. Such a run has
/// no checkout to make: the server says so with `checkout: "none"`.
pub(super) fn is_repo_less(spec: &Value) -> bool {
    spec["checkout"].as_str() == Some("none")
}

/// A fresh, empty working directory for a repo-less run, private to it:
/// `data_dir/scratch/<run_id>`. Anything left from an earlier attempt with the
/// same id is cleared first, so the agent always starts from nothing. The run id
/// must be a uuid, which also keeps it from naming a path outside `scratch/`.
pub(super) fn prepare_scratch(data_dir: &Path, run_id: &str) -> Result<PathBuf> {
    let id =
        uuid::Uuid::parse_str(run_id).with_context(|| format!("run id {run_id} is not a uuid"))?;
    let dir = contract::scratch_dir(data_dir, &id);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("clearing a stale scratch directory at {}", dir.display()))?;
    }
    fs::create_dir_all(&dir)
        .with_context(|| format!("creating the scratch directory {}", dir.display()))?;
    Ok(dir)
}

/// Deletes a repo-less run's scratch directory. Best effort: a leftover is
/// cleared by `prepare_scratch` the next time the id is used.
pub(super) fn remove_scratch(data_dir: &Path, run_id: &str) {
    if let Ok(id) = uuid::Uuid::parse_str(run_id) {
        let _ = fs::remove_dir_all(contract::scratch_dir(data_dir, &id));
    }
}

pub(super) fn write_skills(spec: &Value, checkout: &Path) -> Result<()> {
    // The checkout is reused across turns, and the agent of an earlier turn may
    // have had other skills: only this turn's agent's skills are left in it.
    let root = checkout.join(".hulahoop").join("skills");
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&root)?,
        Ok(_) => fs::remove_file(&root)?,
        Err(_) => {}
    }
    let Some(skills) = spec["skills"].as_array() else {
        return Ok(());
    };
    for skill in skills {
        let name = skill["name"].as_str().unwrap_or_default().trim();
        let body = skill["body"].as_str().unwrap_or_default();
        if name.is_empty() || body.trim().is_empty() {
            continue;
        }
        let dir = checkout
            .join(".hulahoop")
            .join("skills")
            .join(slugify(name));
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("SKILL.md"), body)?;
    }
    Ok(())
}

/// Writes the notes the prompt's index lists into `.hulahoop/memory/`. The
/// directory is rebuilt each turn, so a note forgotten since the last turn is
/// gone from a reused checkout.
pub(super) fn write_memories(spec: &Value, checkout: &Path) -> Result<()> {
    let root = checkout.join(".hulahoop").join("memory");
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&root)?,
        Ok(_) => fs::remove_file(&root)?,
        Err(_) => {}
    }
    let Some(notes) = spec["memories"].as_array() else {
        return Ok(());
    };
    fs::create_dir_all(&root)?;
    for note in notes {
        // The name comes from the server, but never let it leave the directory.
        let file = note["file"].as_str().unwrap_or_default();
        let Some(name) = Path::new(file).file_name() else {
            continue;
        };
        fs::write(root.join(name), note["body"].as_str().unwrap_or_default())?;
    }
    Ok(())
}

impl Executor {
    /// Hulahoop's tools for a run: the endpoint checked with the run token,
    /// then the settings and the skill written into `home`, which must be
    /// seeded already. `Ok(None)` for a fake run the server handed no token:
    /// it runs as it always has. The inner `Err` is the run's error text when
    /// the tools cannot be reached; the agent must then not be started.
    pub(super) async fn prepare_tools(
        &self,
        spec: &Value,
        adapter: Adapter,
        home: &Path,
    ) -> Result<result::Result<Option<RunTools>, String>> {
        let given = |key: &str| spec[key].as_str().filter(|value| !value.is_empty());
        let (url, token, skill) = (given("mcp_url"), given("mcp_token"), given("tools_skill"));
        if adapter == Adapter::Fake && token.is_none() {
            return Ok(Ok(None));
        }
        let (Some(url), Some(token)) = (url, token) else {
            return Ok(Err(tools::unreachable_error(
                "the server handed this run no address or token for them",
            )));
        };
        if let Err(reason) = tools::check(self.client.http(), url, token, tools::VERDICT_TOOL).await
        {
            return Ok(Err(tools::unreachable_error(&reason)));
        }
        let Some(skill) = skill else {
            return Ok(Err(tools::unreachable_error(
                "the server sent no guidance for them",
            )));
        };
        Ok(Ok(Some(tools::write(home, adapter, url, Some(skill))?)))
    }

    /// Write the agent's skills into the checkout, where the harness can open the
    /// one its description calls for.
    ///
    /// They live under `.hulahoop/`, which the runner keeps out of every commit
    /// through the mirror's private exclude list: a file the agent was given to
    /// read is not part of the change it is making, so it must not show up in the
    /// diff, in the commit, or in a review.
    pub(super) fn write_skills(&self, spec: &Value, checkout: &Path) -> Result<()> {
        write_skills(spec, checkout)
    }
}
