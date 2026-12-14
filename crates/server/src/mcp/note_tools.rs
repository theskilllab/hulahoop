//! The person tools for the workspace's notes: listing, archiving, saving
//! and forgetting one. A note saved in the `person` scope is private to the
//! person who saved it, and no other caller reaches it.

use super::person_tools::{workspace, Actor};
use super::tools::{optional, required, Args, Kind, Tool, Type, When, WORKSPACE};
use super::{undo, Touched};
use crate::engine::Engine;
use crate::services::memories::{NewMemory, Outcome};
use crate::services::{McpCallService, MemoryService};
use anyhow::{bail, Result};
use hulahoop_core::memory::{
    body_max, clean_body, one_line, MEMORY_TITLE_MAX, MEMORY_WRITES_PER_RUN,
};
use serde_json::{json, Value};
use uuid::Uuid;

/// The kinds a person's note may have: not a repository's onboarding note.
const NOTE_KINDS: [&str; 5] = ["decision", "convention", "preference", "fact", "gotcha"];
/// Where a person's note may go: not an agent's own notes.
const NOTE_SCOPES: [&str; 4] = ["person", "workspace", "project", "repository"];

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "save_note",
        kind: Kind::Person,
        when: When::Always,
        about: "Save a note to the workspace's memory: for everyone (workspace, project, repository) or about yourself, which only you see. A note that nearly repeats a live one replaces it. Lumi does this only when asked in the conversation, at most 3 times in one answer.",
        params: &[
            WORKSPACE,
            required("scope", Type::OneOf(&NOTE_SCOPES), "person (only you see it), workspace, project or repository."),
            optional("project", Type::Text, "The project's id; needed for a project note."),
            optional("repository", Type::Text, "The repository's id; needed for a repository note."),
            required("kind", Type::OneOf(&NOTE_KINDS), "decision, convention, preference, fact or gotcha."),
            required("title", Type::Text, "One sentence that stands alone, at most 120 characters."),
            required("body", Type::Text, "The rest, at most 600 characters."),
            optional("replaces", Type::Text, "The id of a live note in the same place that this one takes the place of."),
        ],
    },
    Tool {
        name: "forget_note",
        kind: Kind::Person,
        when: When::Always,
        about: "Forget a note for good. It cannot be brought back. Lumi does this only when asked in the conversation.",
        params: &[required("id", Type::Text, "The note's id.")],
    },
];

/// The note tools whose rows sit in the main table.
const LISTED_ELSEWHERE: [&str; 2] = ["list_notes", "archive_note"];

/// Whether `tool` is one of the note tools handled here.
pub(super) fn offers(tool: &str) -> bool {
    LISTED_ELSEWHERE.contains(&tool)
        || TOOLS
            .iter()
            .any(|offered| offered.name == tool && offered.kind == Kind::Person)
}

pub(super) async fn call(
    engine: &Engine,
    actor: &Actor,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    match tool {
        "list_notes" => list_notes(engine, actor, args, touched).await,
        "archive_note" => archive_note(engine, actor.user, args, touched).await,
        "save_note" => save_note(engine, actor, args, touched).await,
        _ => forget_note(engine, actor.user, args, touched).await,
    }
}

async fn list_notes(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    let notes: Vec<Value> = MemoryService::new(&engine.db)
        .list_for(
            workspace,
            actor.user,
            args.text("scope"),
            args.text("query"),
            args.flag("include_archived", false),
        )
        .await?
        .into_iter()
        .map(|n| {
            json!({ "id": n.id, "scope": n.scope, "scope_ref": n.scope_ref, "kind": n.kind,
                    "title": n.title, "body": n.body, "archived": n.archived_at.is_some(),
                    "author": n.author, "private": n.private_to.is_some(),
                    "updated_at": n.updated_at.to_rfc3339() })
        })
        .collect();
    Ok(json!({ "notes": notes }))
}

/// The workspace of the note named by `id`, which `user` must be able to
/// see; it is recorded as the call's.
async fn visible_note(
    engine: &Engine,
    user: Uuid,
    tool: &str,
    args: &Args,
    touched: &mut Touched,
) -> Result<Uuid> {
    let Some(id) = args.id("id")? else {
        bail!("{tool} needs id");
    };
    let workspace = MemoryService::new(&engine.db)
        .workspace_for_member(id, user)
        .await?;
    let Some(workspace) = workspace else {
        bail!("no such note: {id}");
    };
    touched.workspace = Some(workspace);
    Ok(id)
}

async fn archive_note(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let id = visible_note(engine, user, "archive_note", args, touched).await?;
    let notes = MemoryService::new(&engine.db);
    let was_archived = notes.get(id).await?.archived_at.is_some();
    let archived = args.flag("archived", true);
    let note = notes.archive(id, archived).await?;
    touched.undo = undo::note(id, archived, was_archived);
    Ok(json!({ "id": note.id, "archived": note.archived_at.is_some() }))
}

async fn forget_note(
    engine: &Engine,
    user: Uuid,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let id = visible_note(engine, user, "forget_note", args, touched).await?;
    MemoryService::new(&engine.db).forget(id).await?;
    Ok(json!({ "id": id, "forgotten": true }))
}

async fn save_note(
    engine: &Engine,
    actor: &Actor,
    args: &Args,
    touched: &mut Touched,
) -> Result<Value> {
    let workspace = workspace(engine, actor.user, args, touched).await?;
    if let Some(ask) = &actor.lumi {
        let saved = McpCallService::new(&engine.db)
            .worked_in_job(ask.job, "save_note")
            .await?;
        if saved >= MEMORY_WRITES_PER_RUN as i64 {
            bail!("Lumi saves at most {MEMORY_WRITES_PER_RUN} notes in one answer.");
        }
    }
    let new = new_note(engine, actor, workspace, args).await?;
    let remembered = MemoryService::new(&engine.db)
        .remember(&new, args.id("replaces")?, actor.user)
        .await?;
    let (outcome, replaced) = match remembered.outcome {
        Outcome::Added => ("added", None),
        Outcome::Replaced(old) => ("replaced", Some(old)),
        Outcome::AlreadySaved => ("already_saved", None),
    };
    if remembered.outcome != Outcome::AlreadySaved {
        touched.undo = Some(undo::remembered(remembered.id));
    }
    Ok(
        json!({ "id": remembered.id, "scope": new.scope, "outcome": outcome,
               "replaced": replaced }),
    )
}

/// The note `save_note`'s arguments describe, its text checked and its place
/// resolved.
async fn new_note(
    engine: &Engine,
    actor: &Actor,
    workspace: Uuid,
    args: &Args,
) -> Result<NewMemory> {
    let (scope, kind) = (args.given("scope"), args.given("kind"));
    let title = one_line(args.given("title"));
    if title.is_empty() || title.chars().count() > MEMORY_TITLE_MAX {
        bail!("a title has 1 to {MEMORY_TITLE_MAX} characters");
    }
    let body = clean_body(kind, args.given("body"));
    let most = body_max(kind);
    if body.is_empty() || body.chars().count() > most {
        bail!("a body has 1 to {most} characters");
    }
    let (scope_ref, private_to) = MemoryService::new(&engine.db)
        .scope_ref_for(
            workspace,
            actor.user,
            scope,
            args.id("project")?,
            args.id("repository")?,
        )
        .await?;
    let author = if actor.lumi.is_some() {
        "lumi"
    } else {
        "human"
    };
    Ok(NewMemory {
        workspace_id: workspace,
        scope: scope.into(),
        scope_ref,
        kind: kind.into(),
        title,
        body,
        source_issue_id: None,
        source_run_id: None,
        source_comment_id: None,
        author: author.into(),
        private_to,
    })
}
