//! The person tools that list and read artifacts where they are attached: a
//! milestone, a project or a task. They only read, and the bytes stay where
//! they are: a caller gets text in the result, never a path or a copy.

mod read;
mod zip;

#[cfg(test)]
mod tests;

use super::person_tools::{member, task_named};
use super::tools::{optional, required, Args, Kind, Tool, Type, When, WORKSPACE};
use super::Touched;
use crate::engine::Engine;
use crate::model::{Artifact, ArtifactFile};
use crate::services::{ArtifactService, MilestoneService, ProjectService};
use anyhow::{anyhow, bail, Error, Result};
use serde_json::{json, Value};
use uuid::Uuid;

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "list_artifacts",
        kind: Kind::Person,
        when: When::Always,
        about: "List what a milestone, a project or a task keeps: each artifact's title, kind and sizes, and its files.",
        params: &[
            optional("milestone", Type::Text, "A milestone id."),
            optional(
                "project",
                Type::Text,
                "A project id: what is attached to the project itself.",
            ),
            optional("task", Type::Text, "A task id, or a key such as HUL-4."),
            WORKSPACE,
        ],
    },
    Tool {
        name: "read_artifact",
        kind: Kind::Person,
        when: When::Always,
        about: "Read one artifact as text: its document, one of its files, a zip's file list, or one file inside a zip. At most 64 KiB a call; next_offset says where to go on.",
        params: &[
            required("artifact", Type::Text, "An artifact id."),
            optional(
                "file",
                Type::Text,
                "A file id from list_artifacts; needed when the artifact holds several.",
            ),
            optional("entry", Type::Text, "A path inside a zip file."),
            optional(
                "offset",
                Type::Number,
                "Where to start, in bytes: a next_offset from the last call. 0 by default.",
            ),
        ],
    },
];

pub(super) async fn call(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "list_artifacts" => list(engine, user, args, touched).await,
        "read_artifact" => read::read(engine, user, args, touched).await,
        other => bail!("no person tool {other}"),
    }
}

async fn list(engine: &Engine, user: Uuid, args: &Args, touched: &mut Touched) -> Result<Value> {
    let service = ArtifactService::new(&engine.db);
    let mut listed = Vec::new();
    for artifact in owned(engine, user, args, touched).await? {
        let files = service.files(artifact.id).await?;
        listed.push(artifact_json(&artifact, &files));
    }
    Ok(json!({ "artifacts": listed }))
}

/// The artifacts of the one owner the call names, oldest first.
async fn owned(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Vec<Artifact>> {
    let narrowed = args.id("workspace")?;
    let service = ArtifactService::new(&engine.db);
    match [
        args.text("milestone"),
        args.text("project"),
        args.text("task"),
    ] {
        [Some(given), None, None] => {
            let refusal = || no_such("milestone", given);
            let found = match parsed(given) {
                Some(id) => MilestoneService::new(&engine.db).find(id).await?,
                None => None,
            };
            let milestone = found.ok_or_else(refusal)?;
            let reach = Reach::new(engine, user, narrowed);
            reach
                .check(milestone.workspace_id, touched, refusal)
                .await?;
            service.of_milestone(milestone.id).await
        }
        [None, Some(given), None] => {
            let refusal = || no_such("project", given);
            let found = match parsed(given) {
                Some(id) => ProjectService::new(&engine.db).find(id).await?,
                None => None,
            };
            let project = found.ok_or_else(refusal)?;
            let reach = Reach::new(engine, user, narrowed);
            reach.check(project.workspace_id, touched, refusal).await?;
            service.of_project_only(project.id).await
        }
        [None, None, Some(given)] => {
            let issue = task_named(engine, user, given, touched).await?;
            if narrowed.is_some_and(|workspace| workspace != issue.workspace_id) {
                return Err(no_such("task", given));
            }
            service.of_issue(issue.id).await
        }
        _ => bail!("name one of milestone, project or task"),
    }
}

/// Whether a caller may reach a workspace: as a member, and only the
/// workspace `narrowed` names when the call names one. What lies outside is
/// "no such …", so a refusal never tells a stranger that the thing exists.
struct Reach<'a> {
    engine: &'a Engine,
    user: Uuid,
    narrowed: Option<Uuid>,
}

impl<'a> Reach<'a> {
    fn new(engine: &'a Engine, user: Uuid, narrowed: Option<Uuid>) -> Self {
        Self {
            engine,
            user,
            narrowed,
        }
    }

    /// Records the call in `workspace` when the caller reaches it; otherwise
    /// the call is refused with `refusal`.
    async fn check(
        &self,
        workspace: Uuid,
        touched: &mut Touched,
        refusal: impl Fn() -> Error,
    ) -> Result<()> {
        if self.narrowed.is_some_and(|narrowed| narrowed != workspace) {
            return Err(refusal());
        }
        member(self.engine, self.user, workspace)
            .await
            .map_err(|_| refusal())?;
        touched.workspace = Some(workspace);
        Ok(())
    }
}

/// An id as given, or `None` when it is not one: an id that cannot exist is
/// refused like one that does not.
fn parsed(given: &str) -> Option<Uuid> {
    Uuid::try_parse(given.trim()).ok()
}

fn no_such(what: &str, given: &str) -> Error {
    anyhow!("no such {what}: {}", given.trim())
}

fn artifact_json(artifact: &Artifact, files: &[ArtifactFile]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "id": file.id,
                "filename": file.filename,
                "mime": file.mime,
                "size": file.size,
                "zip": zip::is_zip(&file.mime, &file.filename),
            })
        })
        .collect();
    json!({
        "id": artifact.id,
        "title": artifact.title,
        "kind": artifact.artifact_type,
        "text_size": artifact.content.len(),
        "updated_at": artifact.updated_at.to_rfc3339(),
        "files": files,
    })
}
