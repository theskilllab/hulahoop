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
| Ready marker | a person's judgement that a task in Backlog is described well enough to work from; 0 (Unplanned) for every task until a person marks it, never cleared by a move, read by nothing that starts work | `issues.ready` |
| place in the line | when a piece of work (a parent with its sub-tasks, or a task with no parent) entered the queue's line, RFC 3339, on the piece's head only. **Written** by the piece's first run, in the transaction that creates it, where empty; **kept** through every later turn, Blocked and a review that sends work back; **cleared** when that task's status is written as Backlog. A sub-task in Backlog does not clear its parent's | `issues.line_entered_at` |
| Lumi question | a question Lumi left on a task for a person; open while the task names it, answered by a comment whose `answers_comment_id` names it | `issues.lumi_question_id` (a `comments` row by `server`/`lumi`) |
| artifact | an index row (title, type, text) that owns files; filed under a task or a milestone | `artifacts` and `artifact_files` tables, `$DATA/artifacts/<artifact id>/<filename>` on disk |

Three deliberate rules:

1. **An issue key is stored.** Renaming a project's prefix rewrites its issues' keys
   (`setProjectPrefix`), because a key is what people quote in a commit message and a
   ticket; recomputing it on read would silently rewrite history.
2. **A run follows the repository, and a task may have none.** A task filed under a
   project with exactly one repository takes it (`issues.repo_id`); a task with no
   project, or under a project with none, has `repo_id` null. Under a project with
   several, the task starts with `repo_id` null and its turn chooses through the MCP
   tool `choose_repository`: the choice is kept on `run_turn_results.repo_id` and
   `repo_reason` and applied when the turn hands on with a verdict, which sets
   `issues.repo_id` and writes `issue_repo_choices` (task, repository, run, agent,
   reason, and the status it was made in). Moving the task back into that status
   before any turn wrote to a checkout clears both, and the turn chooses again. Its runs still
   start: the runner gives the agent an empty private scratch directory
   (`$DATA/scratch/<run-id>`, deleted afterwards) with no clone, no repository lock,
   no preflight, no house checks, no diff and no pull request. The agent's output is
   its closing summary, its question and the files it leaves in
   `$HULAHOOP_ARTIFACT_DIR`; its `record_verdict` or `ask_question` call moves the task
   through the workflow as usual, and merging it is only the transition to Done.
   Repo-less runs take no repository slot, so several run at once (still one per
   task). `updateIssue(projectId:)` moves a task into a project (by the same rule)
   or out of every project, while no run is live; the key is kept.
3. **An artifact is an index row that owns files, and a download is authenticated.**
   Each file is an `artifact_files` row with its own name, mime, size and sha256;
   the artifact row carries none of them. The mutation takes base64
   (`createArtifact`, `addArtifactFile`), the server writes
   `$DATA/artifacts/<artifact id>/<filename>`; the desktop downloads a file
   through `GET /artifacts/<file id>` with its bearer token, so no file is ever
   reachable without the token. A plain upload's file shares its artifact's id.

The screen side: a project picker in the rail (with `all projects`), keys on every
board card and issue title, `Milestones` and `Artifacts` screens, a milestone selector
on an issue, and a repository list per project in Settings — several repositories may
hang off one project, and a task's first turn chooses the one its runs clone.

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
- **An empty repository gets its base.** When the base does not resolve after a
  fetch and the remote advertises no refs at all (`git ls-remote` prints
  nothing), the fetch job makes one commit with git's empty tree, no parent and
  the message `Initial commit`, as the GitHub app (`<app id>+<slug>[bot]`, or
  `hulahoop@hulahoop.invalid` with no app), and pushes it, never forced, to the
  base. A remote with any ref is never pushed to. A refused push fails the
  fetch with "This repository is empty and `<base>` could not be created:
  <git's reason>"; the link stays and the repository's row shows the error
  (`Repo.fetchProblem`, the error of its newest finished fetch).
- **`repos.base_empty`** is whether the base revision had no files at the last
  fetch, whoever made it. While it is set no onboarding task is filed and the
  repository's tasks start without waiting for onboarding; the first fetch that
  finds files clears it and files the onboarding task. A new url resets it.

## Links between tasks

A link joins two tasks: a row of `issue_links (issue_id, linked_id, kind,
position, created_at)`, deleted with either task. Nothing in it names a
repository.

| kind | means | per task |
| --- | --- | --- |
| `part_of` | `issue_id` is a sub-task of `linked_id` | at most one, held by the unique index `issue_links_one_parent` |
| `after` | `issue_id` starts and merges after `linked_id` | any number |

A `part_of` row carries the sub-task's `position` among its parent's sub-tasks
(read in order of `position`, then `created_at`; detaching leaves a gap); an
`after` row has none. A parent is a task some `part_of` row points to; nothing
on the task itself says so. Sub-tasks are one level deep: a sub-task has no
sub-tasks. `after` links join any two tasks of a workspace and never form a
circle. The engine checks these rules (`sub_tasks.rs`); only "one parent" is
also the database's.

A sub-task's accepted split keeps the one level: its pieces are siblings under
the same parent. The sub-task stays as the first piece, the others get
`part_of` rows right after it, and every position of the family is written
again from 0. Each new piece copies the sub-task's own `after` links, and each
task `after` the sub-task gets an `after` link to every piece.

A merge order is a chain of `after` links between neighbours; a task's place in
it is derived by following the links, never stored. A task waits on the tasks
before it that are neither merged nor cancelled. Sub-tasks have a merge order
only when an `after` link joins two of them; the parent has no place in it.

A split by repository uses both kinds. A turn that chooses its repository may
list the other repositories the work needs (`choose_repository`'s `others`,
kept on `run_turn_results.split`). When the choice is applied, the task becomes
a parent with no repository and no repository choice, and one sub-task is
filed per repository, the chosen one included, at positions in merge order:
the `before` entries, the chosen repository, the `after` entries. Each is
`after` the one before it. The chosen repository's sub-task (title
`<title> (<repository>)`) goes to To do; the others wait in the backlog.
Moving a task to another project takes it out: the chain is joined around it,
then its links are deleted.

### What the links make the server start

The engine decides this in `waits.rs`; the reads are in
`services/issue_links/holds.rs`.

- **Finished** means merged, Done or Cancelled. A task closed without a
  repository never merges, so its status counts.
- **Let through** means a person started the task: `startRun`, `retry_run`
  or a person's Resume of a failed run sets `issues.let_through_at`, once. A
  task let through is never held again, so a person's Start is needed once
  and its later turns follow by themselves. A run the server started does not
  let a task through. Tasks that had a run before migration 0085 are let
  through from their first run.
- A task that is not let through is **held**, at every turn the server
  starts, while a task it reaches through `after` links (any number of steps)
  has not finished, also when the link was added after the task had runs.
  A sub-task is also held by an unfinished sibling whose repository may be
  its own: the same one, or either of the two has none yet, as it may still
  choose the other's. Only two siblings that both chose, and chose different
  repositories, never hold each other. Between such a sibling `i` and the
  task `t`:

  | `i` is | `t` waits for `i` when |
  |---|---|
  | earlier than `t` | `i` is out of Backlog or has a run, and not (`t` has a run and `i` has none) |
  | later than `t` | `i` has a run and `t` has none |

  An earlier sibling in Backlog that never ran holds nothing: the order is
  not a hard dependency. The two rows exclude each other, so siblings never
  wait for each other. In the queue of runs a parent's
  sub-tasks keep the slots the ranking gave them and fill them in position
  order. A sub-task is ranked by its parent's priority, not its own, and once
  its family is underway it goes before other tasks of that priority
  (`docs/WORKFLOW.md`, "Which queued run goes first").
- A task held between turns keeps its status and its work; it gets no next
  run, and the next turn starts when what held it finishes. When a sub-task's
  repository is chosen, its siblings are dispatched again, as one that waited
  only for the choice may now start.
- The server's dispatch and Lumi's `start_run` do not start a held task; the
  dispatch is silent (a log line names the holder), Lumi's is refused. A
  person's Start (`startRun`, `retry_run`) passes the hold. The server running
  a failed turn again (a remedy) passes it too, and lets nothing through.
- A **parent** gets no run, from anyone, and no pull request. A task with a
  pull request or a live run cannot be given sub-tasks.
- When a task becomes Done or Cancelled, the tasks with an `after` link to it
  and its siblings are dispatched again. Cancelling a parent cancels its
  sub-tasks that have not started and leaves the others.
- A parent's `status` is derived from its sub-tasks and stored by the server
  (`parents/`): Done, with `merged_at`, once every one has finished, and
  otherwise what the rule in `docs/WORKFLOW.md` ("A parent's status") gives.
  A derived Blocked has no `status_before_blocked`; a parent blocked on its
  own question keeps it and is left alone. A parent that is Blocked or In
  review through its sub-tasks is not an Inbox item and is not pushed; its
  sub-tasks are.
- A sub-task's run input carries the parent's key, title, description and
  plan as `part_of`.

## A turn returned to an earlier agent

A turn that ends with the MCP tool `return_task` keeps the agent it returned
the task to on `run_turn_results.return_to` (`on delete set null`) and why on
`run_turn_results.return_reason`; a turn ends with a return exactly when the
reason is set, and recording one clears `verdict` and `question` (and they
clear it). When the return is carried out, the pair `"<from agent id>><to agent
id>"` is added to `issues.turn_returns`, a JSON list (`'[]'` by default) that is
emptied wherever a status's queue starts again, so a move to another status
forgets it. A pair already in the list is not carried out a second time: the
task goes to a person instead.

## A turn a person's comment started

`runs.reply_to_comment_id` names the person's comment (or answer) that started
the run, set right after the dispatch when the task's live run is no older than
the comment and has no stamp yet; a run that was already live, a run the
workflow started and a run Lumi's comment started have none. Such a run is
handed the comment as `started_by` and its runner sends the agent's first text
once, as a `first_words` event. The server stores that text as the agent's
comment with `comments.replies_to_comment_id` naming the stamped comment, at
most one per run. Both columns are `on delete set null`. A reply is not the
run's closing message: that is posted at the end of the run as before.

## A task's merge record

`issues.merged_at` dates a finished task's work, and the cost screen and a
sub-task's "settled" state read it. `issues.merge_revision` names the revision
the work became.

- Every person's move to Done writes both in the same statement as the
  status (`IssueService::finish`): dragging the card, the status menu, the
  Inbox pane, the Merge button, `move_task` and Lumi. A task with a pull
  request is read from GitHub first and finishes only when it merged; while
  it is open, or GitHub cannot be asked, the move is refused and nothing is
  written. A task whose pull request merged may go to Done from any status,
  unless a run is queued or running on it.
- A task with no repository and an onboarding task get `merged_at` and no
  revision. A parent's status follows its sub-tasks: a move to Done or Merge
  on a parent that has not finished is refused, and its `merged_at` is
  written only when its last sub-task finishes. A task with a repository and no pull request lands the
  reviewed head and records it as the revision. When no run published a
  head, there is nothing to land: the task gets `merged_at` and no revision,
  and a server comment says there was nothing to merge. That close is
  refused while a run is queued or running on the task.
- `issues.merge_checked_at`: when the repair at start got GitHub's answer
  about a Done task that had a pull request and no `merged_at`. The repair
  records a merged pull request's time and revision (not the repository's
  base, which has moved on since) and never asks about that task again; a
  task GitHub could not be asked about is asked at the next start.

## Why a run failed, as the decision model read it

`run_readings` holds one row per failed run the decision model read surely
when the run was handed to a person: `cause` (a `stuck_cause` key), `quote`
(the line it chose, redacted, as sent), `quote_from` (`error`, `setup_log` or
`output`), `action` (a `stuck_action` key, or null when it was unsure),
`model`, `probability` (the lower of the cause's and the line's) and
`created_at`. The sentences shown are worded from `cause` and `action` when
read, not stored. A run has at most one row; nothing in the engine reads it
to decide anything.

## Remedies of failed runs

What Hulahoop does about a failed run by itself, by its reading
(`docs/DECISIONS.md`):

- `run_remedies`: one row per failed run (`run_id`) a remedy was applied to:
  `reading` (a failure category), `source` (`own` or `model`), the
  `decision_id` when the model's reading was acted on, `remedy` (`again`,
  `again_with_memory`, `again_after` or `tell_person`) and `next_run_id`, the
  run it started. Following `next_run_id` back is how a remedy's bound is
  counted. A run some row names as `next_run_id` is not an attempt for the
  run cap.
- `runs.not_before`: no runner claims the queued run before this time.
- `runs.memory_floor_bytes`: the queued run is admitted with at least this
  much memory, above its prediction.
- `runs.allowance_bytes`: the memory a run started light reserves (1 GiB)
  until it is given build room; null for a run claimed with its whole
  predicted need (a runner that does not speak rooms).
- `runs.room_asked_at`: when the light run asked for build room through
  `ask_for_build_room`. A run that is running, has asked and has no
  `room_granted_at` **waits for room**: the claim writes its `wait_reason`
  and `wait_detail`, and it counts as waiting, not running.
- `runs.room_granted_at`, `runs.room_memory_bytes`: when the claim granted the
  room, in the queue's order, and how much memory it granted.
- `runs.stop_kind`: why the run stopped, a `hulahoop_core::StopKind` name
  (`host_lost`, `memory_lone`, `setup` and the rest in `docs/DECISIONS.md`);
  null for a run that succeeded or was cancelled. Its `failure_category`, the
  sweep's one retry and Hulahoop's own reading come from it, never from
  `runs.error`.

## A repository's tools

A repository in the `host` environment records what its runs need from the
runner's machine; a `flake` repository records none of it, and the server
refuses it (`EnvironmentKind::records_tools` in `hulahoop-core`).

- **Tool folders** are `repo_tool_folders`: a folder (`path`, unique per
  repository), the sub-folders of it on a run's PATH (`on_path`, one per
  line), `why`, and `state` `pending`, `approved` or `refused`. A run's ask
  (`ask_for_folder`) stores one as `pending` with `asked_by_run` and
  `asked_in_issue`; a person's entry is `approved` at once. `decided_by` and
  `decided_at` name who decided it. Only approved folders go in a run's
  envelope (`repository.tool_folders`).
- **Cache variables** are `repos.cache_variables`, names one per line, sent as
  `repository.cache_variables`. Like the environment and the two commands,
  who set them is a `repo_recordings` row with `field` `cache_variables`.

## A repository's releases

A release is a tag on a repository's base branch. Nothing about a release is
stored and nobody assigns a task to one: the server works it out on read from
two tables a fetch fills, and the tasks' merge records.

- **`repo_commits (repo_id, position, revision)`** is the base branch's
  first-parent line as the last fetch saw it: position 1 is the root commit,
  the base revision has the highest. The runner owns the mirror, so the fetch
  job reports the line (`git rev-list --first-parent`) and the server stores
  it. The job's spec carries `history_head`, the newest stored commit, and the
  runner then sends only the commits after it; when that commit is no longer
  on the line it resends the whole line from position 1. A fetch that does
  not follow the stored head is a stale one and its commits are skipped.
- **`repo_tags (repo_id, name, revision, tagged_at)`** is every tag in the
  mirror, peeled to its commit, replaced whole on every fetch. A changed
  repository url forgets both tables.
- **Reachable** means position: a merge is in a tag when both are on the line
  and the merge's position is not after the tag's. A tag whose commit is not
  on the line is not a release; a task whose `merge_revision` is not on the
  line is in no release and shows as not released, off the base.
- **Which tags are releases.** A name `<prefix><numbers><pre><build>`: 2 to
  4 groups of digits joined by `.`, after any prefix that does not end in a
  digit or a `.` (`v`, `release-`, `mypkg@`, or none), with an optional
  `-pre` and `+build`. `latest`, `nightly` or `v1` are not releases. There is
  no setting. A tag with a `-pre` part is a pre-release.
- **Order and previous.** Releases are ordered by position, a pre-release
  before a full release on the same commit, then by name. A full release
  counts from the previous full release, so `v0.2.0` lists what `v0.2.0-rc1`
  had; a pre-release counts from the previous release of either kind.
- **A release's tasks** are the tasks of the repository in status Done with a
  `merge_revision`, merged after the previous release and up to this one.
  Milestone and project play no part; a task without a merge record is
  nowhere and is no error.
- **Not released** are the finished tasks merged after the last release of
  either kind, and those off the line. With no tags, every finished task.
- **A preview at a commit** (a full revision or a prefix of 7 or more hex
  characters; the newest line commit by default) lists the tasks merged after
  the last release at or before it (a full one unless it would be a
  pre-release) and up to it.
- **The suggested version** is the last full release with its last number
  raised by one, same prefix (`v0.1.3` → `v0.1.4`); none without a full
  release.

GraphQL reads it as `Repo.releases` and `Repo.releasePreview`, MCP as
`list_releases` and `preview_release`; both call `ReleaseService`.

## Notes

`memories` holds the short notes agents and people save. `scope` says whose a
note is and `scope_ref` names it: a project id, a repository id, an agent's
name, empty for the workspace.

- **`scope = 'person'` has two forms.** A note an agent saves as
  `person:<name>` keeps the name in `scope_ref` and is shared like any other.
  A note a person saves about themselves (`save_note` with scope `person`)
  has their user id in `scope_ref` and in `private_to`.
- **`memories.private_to`** is the one user who may see the note; null for a
  shared one. It is deleted with the user. Every read is closed by default:
  the workspace's list, a run's index and its search leave private notes out,
  and only `list_for` adds the reader's own. Archiving, editing and forgetting
  another person's private note are answered as for a note that does not
  exist.
- **A replaced note** points at its replacement through `replaced_by`, which
  is set null when the replacement is deleted, so forgetting a new note brings
  the old one back.

## Releases

A release made in Hulahoop is stored: a person drafts it from a milestone for
one repository of that milestone's project, edits it, and publishes it.
What it holds is still derived, as above.

- **`releases`** is one row per release: the milestone, the repository, the
  `version` (the tag name, unique per repository), an optional `name`, the
  `target` as typed (a branch or a commit) and `target_commit`, the commit
  GitHub said the target meant when it was last saved. A save without a
  target never moves the commit. `notes` is null until a person edits them,
  and a stored text is never regenerated. `prerelease` defaults to on for a
  version with a suffix (a `-` directly after a digit). The publish columns
  are written only by publishing (`publishRelease`, as the GitHub App); a row
  is a draft while `published_at` is null, and only a draft that no publish
  is waiting on can be changed or deleted.
  - `publish_started_at` is set before GitHub is asked to create the page. It
    is kept while the answer is unknown (no answer, a 5xx, a success without
    the page's id and url), so the next press looks for the tag and adopts
    the page an earlier try made. It is cleared when GitHub refuses, when the
    tag turns out to be someone else's, and on success. A failure before
    GitHub is asked leaves it as it was.
  - `publish_error` holds why the last try left the row a draft; it is
    cleared when the next try asks GitHub or succeeds.
  - `published_at`, `published_by`, `github_release_id` and `github_url` are
    set once, in one write, when GitHub made the page; the row is read-only
    from then. There is no unpublish.
  - `notes` is fixed at publish to the text sent, so a published release no
    longer follows its tasks' writing. Unedited notes whose tasks are not
    known yet are not published.
- **`release_left_out (release_id, issue_id)`** is the tasks a person left
  out of the notes. Nothing else about a release's tasks is stored.
- **Derived on read:** the tasks are the repository's release preview at
  `target_commit` (counted as a pre-release when the row is one), each with
  its mark; while the stored line does not hold the commit the list is empty
  and says why, and the save that resolved it queued a fetch. Unedited notes
  are `Nothing new in this release.` when no task is ticked, the written text
  of a ready `release_writings` row for exactly the ticked tasks, or else
  one line per task not left out, `- {title} (#{pr})`. A release's tasks
  never count from its own tag, so a published release keeps its list after
  the fetch records the tag.
- **`release_writings`** is notes written by the workspace's Lumi harness,
  one row per repository and set of ticked tasks (`input_key`, the sha256 of
  the repository id and the sorted task ids), whatever the version or commit,
  so an unsaved release and the draft saved from it find the same text.
  `status` is `writing`, `ready` (with `notes`) or `failed` (with `reason`);
  a row still writing 15 minutes after `started_at` reads as failed. Only the
  answer of the row's current `job_id` is taken. Its text is never copied
  into `releases.notes`.

GraphQL reads and writes it as `releases(milestoneId)`, `release(id)`,
`createRelease`, `updateRelease`, `deleteRelease` and `publishRelease`; MCP
(which cannot publish) as
`read_release`, `draft_release`, `update_release`, `delete_release` and
`list_releases` with `drafts`. Both call the engine in
`crates/server/src/release_drafts/`, which stores through
`ReleaseDraftService`.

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

## Devices that hear of the Inbox

`push_devices` holds one row per phone that registered through `PUT /auth/device`
([AUTH.md](AUTH.md)): the session that registered it (`session_hash`), its person,
its workspace, `platform`, `token`, `environment` and `sound`. `(platform, token)` is
unique. No code deletes a row at sign-out, expiry or a person's removal: the foreign
keys to `sessions`, `users` and `workspaces` cascade. A device whose person is no
longer a member of its workspace is not sent to; one the relay answers
`invalid_token` is forgotten. The table is silent in the change feed.

The server watches its own change feed (`crates/server/src/push/`) and hands the relay
one message per event: a new Inbox item (`question`, `ask`, `stopped`, `review`, by
the same rule as the app's Inbox, held to `fixtures/inbox-rule.json`) or a task that
reached `done`. The message carries only the kind, the item's id (the task id or
`ask:<task id>`), the badge and the devices. Three settings in `meta` go with it:
`push_relay_key` (the relay's key, sealed with the vault), `push_relay_of` (the
address that issued it; another address registers again) and `push_paused_until`
(RFC 3339; while it is in the future nothing is sent, after the relay's `429`).

## Id columns

Every id is a 16-byte value, as sqlx's `Uuid` writes it, and every column that
holds one is declared `uuid_text`, so that `sea-orm-cli` types it `Uuid`. A
new id column is declared `uuid_text`, never `text` or `blob`; a test that runs
every migration fails on one that is not.

The declared type is only a name: `uuid_text` has TEXT affinity, which keeps a
blob as it is. Migration 0090 redeclared the older `text` and `blob` id
columns by editing the stored schema text, so no row was rewritten.

Columns named like an id that hold something else, and stay as declared:

| column | what it holds |
| --- | --- |
| `comments.author_id` | an id or a name such as `lumi`, written as text |
| `issues.assignee_id` | the assignee, written as text |
| `runs.runner_id`, `runs.connector_id`, `cost_plans.connector_id` | runner and connector names |
| `releases.github_release_id` | GitHub's number for the release |
| `repo_recordings.set_by` | `person`, `run` or `upgrade` |
| `memories.scope_ref` | what a note's scope names, as text |
