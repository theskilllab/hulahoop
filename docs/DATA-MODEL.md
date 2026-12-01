# Workspaces, projects, repositories and where a run works

`$DATA` is the server's data directory: `~/.local/share/hulahoop` by default,
`/var/lib/hulahoop` under the NixOS module.

## Where a run works

Every run works inside the data directory: the repository is a mirror Hulahoop
cloned from its url (`$DATA/mirrors/<repo-id>`), and the task has one jj workspace of
it at `$DATA/checkouts/<project-id>/<issue-id>`, reused across the task's turns and
deleted by a `cleanup` job once the task is Done or Cancelled. A checkout on the
user's machine is never borrowed, and there is no other runner mode. Artifacts live
under `$DATA/runs/<run-id>/` and outlive the checkout.

Why a workspace and not a clone per task: a workspace costs the working copy and
nothing else, and the runs of one repository share one object store. Keeping the
checkout across turns keeps what the project built, so a rework does not rebuild from
nothing.

## Projects, milestones and artifacts

A workspace holds projects, a project holds repositories, and every issue is named by
its project.

| thing | what it is | where it lives |
| --- | --- | --- |
| project | a unit of work with a prefix (`BAL`, `ATL`) | `projects`, `projects.prefix` unique per workspace |
| issue key | `BAL-15`: prefix and number, stored, not computed on read | `issues.issue_key`, `issues.number` |
| projectless issue | planning that has no project yet, named by the workspace prefix | `issues.project_id` null, `workspaces.default_prefix` (`LOC` for a workspace named `Local`) |
| milestone | a name, a date and a body for a body of work | `milestones`, `issues.milestone_id` |
| artifact | bytes plus an index row; optionally filed under a milestone | `artifacts` table, `$DATA/artifacts/<id>/<filename>` on disk |

Three deliberate rules:

1. **An issue key is stored.** Renaming a project's prefix rewrites its issues' keys
   (`setProjectPrefix`), because a key is what people quote in a commit message and a
   ticket; recomputing it on read would silently rewrite history.
2. **A run follows the repository, and a task may have none.** A task filed under a
   project takes that project's first repository (`issues.repo_id`); a task with no
   project, or under a project with no repository, has `repo_id` null. Its runs still
   start: the runner gives the agent an empty private scratch directory
   (`$DATA/scratch/<run-id>`, deleted afterwards) with no clone, no repository lock,
   no preflight, no house checks, no diff and no pull request. The agent's output is
   its closing summary, its question and the files it leaves in
   `$HULAHOOP_ARTIFACT_DIR`; its `record_verdict` or `ask_question` call moves the task
   through the workflow as usual, and merging it is only the transition to Done.
   Repo-less runs take no repository slot, so several run at once (still one per
   task). `updateIssue(projectId:)` moves a task into a project (taking its first
   repository) or out of every project, while no run is live; the key is kept.
3. **An artifact is a file with an index row, and a download is authenticated.** The
   mutation takes base64 (`createArtifact`), the server writes
   `$DATA/artifacts/<id>/<filename>` and stores size, sha256, mime and kind; the
   desktop downloads through `GET /artifacts/<id>` with its bearer token, so no
   artifact is ever reachable without the token.

The screen side: a project picker in the rail (with `all projects`), keys on every
board card and issue title, `Milestones` and `Artifacts` screens, a milestone selector
on an issue, and a repository list per project in Settings — several repositories may
hang off one project, and the first is the one a run clones.

## Attaching a repository from GitHub

Settings lists every repository the installed GitHub app can reach, so a project can
be attached to a repository that has no checkout on this machine.

- **Listing needs `Metadata: Read`**, which every GitHub App has whether it asks or
  not. `Metadata` is enough to see names, owners and clone URLs; `Contents: Write` is
  what the loop already needs for pushing. `Checks: Read` and `Actions: Read` are
  display features for a later screen and stay optional.
- **The list goes through an installation token.** An app JWT can read the app and its
  installations; the repository list hangs off each installation, so the server lists
  installations first and then their repositories, one token at a time. An app with no
  installation gets a sentence saying so rather than an empty list.
- **Every repository is a mirror Hulahoop owns.** The server gives it a path under
  `$DATA/mirrors/<repo-id>`, the first job clones into it (with a token minted for that
  one repository when it is on GitHub), later runs fetch, and the loop never works
  inside a checkout the user is using.

## Workspaces

A workspace is the root of the tree: projects, milestones, artifacts and issues all
carry its id, and a server can hold several.

- **An issue with no project is still filed somewhere.** It belongs to the workspace
  and is keyed by the workspace prefix, which is derived from the name — a workspace
  called `Local` files `LOC-1`, `LOC-2` — and is editable in Settings. That is the key
  for work that spans every project in the workspace.
- **Prefixes are per workspace and non-overlapping.** A project prefix must be unique
  inside the workspace and must not equal the workspace prefix, or two sets of issues
  would share one key space; both directions are refused with the reason.
- **Changing a prefix rewrites the keys that already exist**, for the project
  (`setProjectPrefix`) and for the workspace (`updateWorkspace`). The key is what
  people quote in a commit message, so it is stored and rewritten rather than
  recomputed later.
- **The rail carries a workspace switcher** once a server has more than one, and
  Settings creates them: name plus an optional prefix, defaulting from the name
  (`Bali` → `BAL`). Switching reloads projects, issues, milestones and artifacts, and
  the choice is remembered between reloads.
