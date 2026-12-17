# The MCP server

Hulahoop serves the [Model Context Protocol](https://modelcontextprotocol.io) so
a client works with tasks through tools instead of text. This page is the
contract the harness settings and guidance in `hulahoop-extensions` depend on:
**contract version 1**. The code is `crates/server/src/mcp.rs` and
`crates/server/src/mcp/`.

## Address and transport

- `POST <server>/mcp` on the server's own address and port (the one in
  `connection.json`). Only `POST`: `GET` and `DELETE` answer `405` with
  `Allow: POST`.
- Streamable HTTP in its simplest form: one JSON-RPC 2.0 object in, one
  `application/json` response out. No `Mcp-Session-Id`, no SSE stream, no
  batches.
- `Authorization: Bearer <token>` on every request.

| Situation | HTTP status | Body |
| --- | --- | --- |
| No token, an unknown one, or a run token whose run has ended | `401`, `WWW-Authenticate: Bearer` | `{"error":"unauthorized"}` |
| An `Origin` header that is not the desktop's | `403` | `{"error":"forbidden"}` |
| Body is not JSON | `400` | JSON-RPC error `-32700` |
| Body is an array (a batch) or not an object | `400` | JSON-RPC error `-32600` |
| A notification (no `id`), e.g. `notifications/initialized` | `202` | empty |
| Any request | `200` | a JSON-RPC `result` or `error` |

Agents' HTTP clients send no `Origin`; a browser page does, and only the
desktop's origins are let through.

The server listens on loopback unless started with `--listen <ip>`. To reach it
from another machine, start it with `--listen` and put it behind HTTPS or on a
private network (WireGuard, Tailscale): tokens travel in the header, in clear
text over plain HTTP. Nothing else is needed on the server.

## Tokens

| Token | Looks like | Who it is | Lifetime |
| --- | --- | --- | --- |
| Run token | `hrt_<run id, 32 hex>_<64 hex>` | one run and its task | while the run is `queued` or `running` |
| Lumi token | `hlt_<job id, 32 hex>_<64 hex>` | the person who asked Lumi, marked as Lumi | while the question's job is `running` |
| Personal API token | `hat_…` | its owner, with that person's workspace membership | until revoked |
| Session token or the server token | `hs_…`, `connection.json`'s `token` | the signed-in person, or the machine account | as for GraphQL |

- A **run token** is minted by the server for one run (an HMAC of the run id
  under a key kept in the database) and handed to the runner in the run's spec,
  never in `input.json`. It sees only the run tools below, only for its own
  task, and is refused everywhere else: `/graphql`, `/internal/*` and
  `/artifacts/*` answer `401`. The moment its run finishes, fails, times out or
  is cancelled, it is unknown (`401`).
- A **person** is any credential `/graphql` accepts (see [AUTH.md](AUTH.md)). It
  sees the person tools below, limited to the workspaces it is a member of.
- A **Lumi token** is minted for one Lumi question's job (an HMAC of `lumi:`
  and the job id under the run token key, so no run token is ever one) and
  handed to the runner in the job's spec when it claims it, never in the job's
  payload. See [Lumi](#lumi).

## Lumi

A Lumi question is answered by a runner job that is handed the endpoint and a
Lumi token. Lumi is the person who asked: every tool checks that person's
workspace membership on each call, so Lumi reaches only what they reach, and a
person taken out of a workspace mid-question is refused on the next call.

- A tool that takes `workspace`, called without it, reads the workspace the
  question was asked in, not the server's primary one. The recorded arguments
  show the workspace used.
- Lumi is offered every person tool, the same list a person's token gets,
  and acts at once: there is no Apply step. A run tool is "there is no tool
  named … for this token" (`-32602`).
- Lumi's `comment` is Lumi's own: stored with author type `server` and author
  id `lumi`. Agent mentions in it act as in a person's comment; `@Lumi` in it
  is ignored, so Lumi never asks itself a question.
- A change declared `asked_only` in `crates/server/src/mcp/effects.rs` is
  refused to Lumi when no person asked for it in a conversation, with "Lumi
  does this only when a person asks for it in the conversation." The refusal
  is checked after the arguments validate and before the tool runs, and is
  recorded as a failed call. The `asked_only` tools are `mark_task`,
  `rerun_failed_checks`, `update_branch`, `create_routine`,
  `update_routine`, `stop_routine`, `start_routine`, `delete_routine`,
  `set_time_zone`, `save_note`, `forget_note`, `draft_release`,
  `update_release`, `delete_release` and `write_release_notes`.
- A release's notes writer is a Lumi job too (its payload has
  `release_notes`). Its token lists only `list_releases`, `read_release`,
  `preview_release`, `read_task` and `read_comments`; any other tool is
  refused with "the notes writer only reads releases and tasks", a task that
  is not ticked in the notes with "this task is not in the notes", and every
  call past the job's `max_calls` (refused calls count) with "you have read
  enough; write the notes now from what you have read".
- The token opens nothing but `/mcp`: `/graphql`, `/internal/*` and
  `/artifacts/*` answer `401`. Before its job is claimed and once it has
  finished, it is unknown (`401`).
- A routine's firing is a Lumi job too, and its token is a routine caller
  (origin `Routine`): it has the access of the person the routine acts for,
  and the `asked_only` tools are refused to it with the sentence above, since
  no person asked in a conversation.
- A routine must never start a task that came from outside before a person
  accepted it. Main has no tasks from outside yet (GitHub issue sync is not
  built), so there is nothing to refuse; the change that brings them adds its
  refusal on `Origin::Routine`.

### Undo

A change Lumi made can be put back when its tool offered an Undo: the inverse
person tool call, stored with the call's record. Everything in it is named by
id, never by key, so it cannot land on a task of another workspace.

| Tool | Undo |
| --- | --- |
| `set_priority` | `set_priority` with the priority it had |
| `update_task` | `update_task` with the title and body it had (only the ones changed) |
| `set_milestone` | `set_milestone` with the milestone it had, or `none` |
| `set_assignee` | `set_assignee` with the agent id it had, `me` for a person, or `none` |
| `move_task` | `move_task` back to the status it had |
| `add_after` / `remove_after` | the other one, same two tasks |
| `archive_note` | `archive_note` with the opposite `archived` |
| `save_note` | `forget_note` of the note it wrote; a note it replaced is live again |

No other tool offers one; a tool whose changes are never undone
(`cancel_run`, `retry_run`, `answer_question`, `comment_and_resume`,
`ask_person`, `answer_lumi` and the like) reads `never`.
An Undo is offered only when the call changed something it can restore:

- `move_task`: not when the move started a run, not from or to `done` (a
  finish and a merge are not put back by a move), not for a parent, and only
  when the workflow declares the move back.
- `add_after`: only when the link was not there before.
- `remove_after`: not when the removal started a run.
- `archive_note`: only when the note's archived state changed.
- `save_note`: not when the outcome is `already_saved`, which wrote nothing.

`undoLumiAction(callId: UUID!): LumiAction!` runs the stored call as the
person who presses Undo, who must be a member of the call's workspace; a call
that is not Lumi's, or in a workspace they are not in, is "no such action".
The inverse goes through the same path as that person's own MCP call, with the
same refusals, and leaves a `person` row. A second Undo is "this action was
already undone", and an action with none is "this action has no Undo". When
the tool refuses (the workflow changed since, say), the refusal is the
mutation's error and the action stays available. Undoing after a later change
writes the old value over the newer one, as doing it by hand would.

## What a run is handed

The runner sets both or neither of these on every agent it starts:

| Variable | Value |
| --- | --- |
| `HULAHOOP_MCP_URL` | the runner's own server address plus `/mcp`, e.g. `http://127.0.0.1:4317/mcp` |
| `HULAHOOP_MCP_TOKEN` | the run token; redacted from transcripts like `GITHUB_TOKEN` |

The sandbox leaves the network open, so a sandboxed agent reaches the address.

For a Pi or Claude Code run the runner also hands the harness the settings
that name the endpoint and the `hulahoop` skill, which says when to use which
tool. The skill is `crates/server/skills/hulahoop.md`, a word-for-word copy of
`skills/hulahoop/SKILL.md` in `theskilllab/hulahoop-extensions`, sent to the
runner in the claim envelope as `tools_skill` (never in `input.json`). The
runner writes, owner-only, into the run home:

| File | Holds |
| --- | --- |
| `.hulahoop-tools/mcp.json` | the settings: server `hulahoop`, `type: http`, the address, `Authorization: Bearer ${HULAHOOP_MCP_TOKEN}`, `exposure: direct` |
| `.hulahoop-tools/skills/hulahoop/SKILL.md` | the skill |
| `.hulahoop-tools/.claude-plugin/plugin.json` | a manifest that makes the directory a one-skill plugin |
| `.pi/agent/mcp.json` (Pi only) | the same settings, where Pi reads its servers |

The address is written as it is, because Pi does not expand a variable in
`url`; the token is only ever the variable, expanded from the agent's
environment, so no file holds it. `exposure: direct` is needed because Pi's
default exposure goes through an extension a run starts without.

- **Pi** starts with `-e builtin:mcp` (its `--no-extensions` turns off its MCP
  too) and `--skill <run home>/.hulahoop-tools/skills/hulahoop`. Pi has no flag
  naming a settings file; besides the home's, it reads a repository's own
  `.pi/mcp.json`. That file belongs to the repository whose code the run
  already executes, so it gains nothing secret, but it can add servers or
  shadow `hulahoop`.
- **Claude Code** keeps `--strict-mcp-config` and adds `--mcp-config <file>`,
  `--plugin-dir <run home>/.hulahoop-tools` (Claude Code has no `--skill`) and
  `--allowedTools=mcp__hulahoop`, since a run has nobody to answer a prompt.

Before it starts the agent, the runner calls `tools/list` on the endpoint with
the run token. When that fails, when the answer lists no `record_verdict`, or
when the spec has no address, token or skill, the agent is not started: the run
ends `failed` with an error starting `the run could not reach Hulahoop's
tools:`, which the server files as `failure_category = 'runner'`, a failure of
the host. It is kept out of the run cap and the task stays where it is. A
`fake`-adapter run without a token skips all of this.

`hulahoop doctor` makes each installed harness connect to a running server's
endpoint (`pi mcp list --json`, `claude mcp add-json` then `claude mcp list`, in
a throwaway home, with the server token in the environment only) and prints one
`tools` line per harness; with no server running it prints a `skip` line.

A turn after an answer is handed `blocked_answer`: the pinned `question` and
its `answer`, the newest comment that answers that question (a person's later
comment does not replace it). Its `note` says how the pair concerns the agent:
for the agent that asked, to carry on from where it stopped; for an agent the
answer mentions, that it was named to take the next turn and the asker follows;
empty for anyone else. The question stays pinned, and so is handed to each run
that is built, until the asker has been handed it or the asker is no longer owed
a turn in the task's status.

A turn after a return is handed `returned`: `by`, the name of the agent that
returned the task to it, and `reason`, why that agent could not go on. It is
set when the newest succeeded run on the task before this one returned the
task to this run's agent, so a retry still reads it and the next round does
not.

## Protocol methods

| Method | Answer |
| --- | --- |
| `initialize` | `protocolVersion` (the client's when it is `2025-06-18` or `2025-03-26`, else `2025-06-18`), `capabilities: {"tools": {}}`, `serverInfo: {"name": "hulahoop", "version": …}`, `instructions` |
| `ping` | `{}` |
| `tools/list` | `{"tools": [{"name", "description", "inputSchema"}]}`: only the caller's tools. Every `inputSchema` is a closed object (`additionalProperties: false`). |
| `tools/call` | `{"content": [{"type": "text", "text": <JSON>}], "isError": false}` |
| anything else | JSON-RPC error `-32601` |

A tool's result is one text block holding JSON (no `structuredContent`). A tool
that refuses or fails answers `isError: true` with a plain sentence as the text.
A tool name the caller does not have, or arguments that fail the schema (a
missing required argument, a wrong type, an unknown key) is JSON-RPC error
`-32602`. A `null` optional argument counts as left out.

## Run tools

All act on the token's own run and task. Where `task` is accepted it is
optional; when given it must be the task's own id or key, otherwise the call is
refused with "this token is limited to <KEY>".

### `record_verdict`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `verdict` | `done` \| `approved` \| `changes_requested` | yes | how the turn ends |

Result: `{"recorded": "verdict", "verdict": …, "takes_effect": "when the turn ends"}`.
Clears an earlier `ask_question` or `return_task`. The findings stay in the final message, which
remains the review body.

### `ask_question`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `question` | string | yes | one question for a person, at most 4096 bytes |

Result: `{"recorded": "question", "takes_effect": "when the turn ends"}`.
Clears an earlier `record_verdict` or `return_task`. Refused when blank or too
long.

### return_task

Ends the turn by returning the task to an agent that comes before the caller in
the same status, because that agent's output (the plan, the tests) must change
before the caller can go on. Not for a decision only a person can make: that is
`ask_question`.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `to` | string | yes | an agent's name, compared as mentions are (case, spaces and a leading `@` ignored) |
| `reason` | string | yes | why its work must change, at most 4096 bytes; the agent reads it |

Result: `{"recorded": "return", "to": "<agent's name>", "takes_effect": "when
the turn ends"}`, plus `"warning": "You have already returned this task to {To}
in {Status}. A second return is not carried out: the task goes to a person, with
your reason as the question."` when this pair has returned the task in this
status before. Clears an earlier `record_verdict` or `ask_question`.

Who comes before the caller is read from the document's order for the task's
status (`Users:`), not from a queue a mention may have turned. Refused, in this
order, recording nothing:

| When | Refusal |
| --- | --- |
| blank reason | `a return needs a reason` |
| reason past 4096 bytes | `a reason is at most 4096 bytes` |
| an onboarding task | `an onboarding task is not returned; to ask a person, call ask_question` |
| a task with sub-tasks | `a task with sub-tasks is not returned: its status follows from its sub-tasks` |
| the status does not name the caller | `{Caller} has no turn in {Status} per WORKFLOWS.md, so it cannot return the task. To ask a person, call ask_question.` |
| `to` names no agent of the status (`human` included) | `{Name} has no turn in {Status} per WORKFLOWS.md. A task is returned only to an agent that comes before you in the same status: {names}.` |
| `to` is the caller or comes after it | `{Name} does not come before you in {Status}. A task is returned only to an agent before you: {names}. To hand your own work on, call record_verdict.` |

`{names}` lists the agents before the caller, or says `nobody comes before
you`.

### ask_for_build_room

No arguments. A run claimed by a runner that speaks rooms starts light: it
reserves 1 GiB (`runs.allowance_bytes`). Before a build, a test run or anything
else heavy the agent calls this tool, which asks once (`runs.room_asked_at`)
and holds the call for at most 240 s while the request waits in the queue's
line beside the queued runs. A later claim grants it (`runs.room_granted_at`,
`runs.room_memory_bytes`); every waiting call is woken by a grant or a run's
end and reads its run again, and reads it every 2 s regardless.

| Answer | When |
| --- | --- |
| `{"room": "granted", "memory_bytes": …}` | granted; `memory_bytes` is what the grant gave |
| `{"room": "granted"}` | at once, for a run that did not start light (a runner that does not speak rooms) |
| `{"room": "waiting", "reason": …, "next": "Call ask_for_build_room again now, and do nothing else until it answers granted."}` | the hold ran out; `reason` is the run's wait reason, or `Waiting for room` before a claim wrote one |

A call made again keeps the request's place in the line. Refused with `the run
is no longer running` once the run has ended.

### `ask_for_folder`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `path` | string | yes | a folder on the runner's machine, absolute, at most 1024 bytes |
| `why` | string | yes | why the repository's runs need it, at most 500 bytes |
| `on_path` | string | no | sub-folders of it that go on a run's PATH, one per line; `.` is the folder itself |

For a repository in an environment that records tool folders (`host`). A
folder widens the sandbox, so a run cannot record one: it asks, and an owner
decides in the Inbox, on the task that asked. Results:

- a new folder: `{"recorded": "question", "folder": {"path", "state": "pending"}, "takes_effect": "when the turn ends"}`.
  The folder is stored as pending and the turn's question, which replaces an
  earlier verdict or question, names every folder this run asked for. The
  task resumes once each is decided; the next turn's `blocked_answer` has one
  line per folder, `` `<path>`: approved `` or `` `<path>`: refused ``.
- a folder already waiting: `{"folder": {"path", "state": "pending"}}`; nothing is recorded.
- an approved folder: `{"folder": {"path", "state": "approved"}}`; the next run reads it.

Refused when the run has no repository, its environment is not recorded or
records no tool folders, a person refused the folder, the path or an entry is
not of the right form, the repository records 32 folders, or the question
would pass 4096 bytes. The server checks only the form; the runner refuses the
home folder, Hulahoop's data and credential folders when a run starts
(`docs/SANDBOX.md`).

### `record_repository`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `environment` | string | yes | the runner environment the repository's tools come from, by name (`flake`, `host`) |
| `setup` | string | yes | the exact shell text run before an agent starts; empty when there is none; at most 4096 bytes |
| `format` | string | yes | the exact shell text run on the tree after an agent ends; empty when there is none; at most 4096 bytes |
| `files` | string | no | repository files the commands depend on, one per line, at most 20; a run that changes one is flagged |

Records how the run's repository is set up, at once; every later run of the
repository is prepared with it. All three values are given every time. A value
a person set is never replaced: it is kept and named in `kept`. Result:
`{"recorded": {"environment", "setup_command", "format_command"}, "kept": [{"field", "value", "why": "a person set it"}]}`,
where `recorded` is what the repository holds after the call. The run of a
repository's onboarding task calls it before `save_note` (kind `onboarding`);
its `done` counts only with both. Refused when the run has no repository, the
environment is not one the runner knows, a command is too long, or a file is
absolute or leaves the repository.

### `name_commit`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `title` | string | yes | the turn's commit title |

Result: `{"recorded": "commit", "title": <as stored>}`. Cleaned (wrapping
backticks, quotes and asterisks stripped, cut to 72 characters at a word);
refused when nothing is left.

### `name_branch`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `name` | string | yes | the whole name of the branch the task's pull request is opened from |

Result: `{"recorded": "branch", "name": <as stored>}`. Stored at once, on the
task. For a task whose skills or repository set a branch naming convention,
such as gitflow's `feat/` and `fix/`; without a call the branch is the task's
key and title, as `hul-95-remove-the-repository-line`. A later call replaces
an earlier one. Refused when:

- the name has anything but letters, digits, `-`, `_`, `.` and `/`, is longer
  than 100 characters, or is one git does not take;
- it is the branch the repository's pull requests are opened against;
- it is another task's branch, or already a branch on GitHub;
- the task's pull request is open: its branch does not change;
- the task has no repository.

### `describe_pull_request`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `title` | string | no | the whole title of the task's pull request, one line, at most 256 characters |
| `description` | string | no | the whole description in Markdown, at most 65536 characters |

Result: `{"recorded": "pull request", "title": <stored or null>, "description":
<stored or null>}`: what the task holds after the call. Stored at once, on the
task, trimmed of surrounding whitespace and otherwise as given. For a task
whose skills or repository set a convention for pull requests, such as a
`fix:` prefix or a template. Without a call the title is the task's title and
the description is the run's summary, followed by the reviewer's verdict (and,
for a split task, preceded by the merge order). Given, each is used exactly,
with nothing added; giving one leaves the other on its default. A later call
replaces what it gives and keeps the rest; new text updates an open pull
request at its next push. Refused, storing nothing, when:

- neither argument is given;
- the title is empty, has a line break, or is over 256 characters;
- the description is empty or over 65536 characters;
- the task has no repository.

### `save_note`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `scope` | string | yes | `workspace`, `project`, `repository`, `agent`, `agent:<name>` or `person:<name>`; `agent` alone is the run's own agent, `repository` the run's own repository |
| `kind` | `decision` \| `convention` \| `preference` \| `fact` \| `gotcha` \| `onboarding` | yes | what kind of note; `onboarding` only with scope `repository` |
| `title` | string | yes | at most 120 characters |
| `body` | string | yes | at most 600 characters, on one line; an onboarding note keeps its line breaks and may have 4000 |

Result: `{"saved": "added" | "updated" | "replaced" | "unchanged", "id": <note id | null>}`.
Saved at once, with the near-duplicate rule every note follows. At most 3
saves per run; the fourth is refused. A note saved here stays even when the run
later fails.

A repository note belongs to the repository the run works in; a run with no
repository is refused with `this run has no repository`. A repository has one
live onboarding note, how to work there: saving one replaces the last (which
is kept as replaced), and one with the same body is `unchanged`. Every run in
the repository is given it whole, in its prompt and as
`.hulahoop/memory/onboarding.md`, outside the index budget. An ordinary note is
never merged into it.

### `search_notes`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `query` | string | yes | words to match |
| `limit` | integer | no | how many, 10 by default, at most 50 |

Result: `{"notes": [{"id", "scope", "kind", "title", "body", "updated_at"}]}`,
only notes in the run's reach: the workspace's, the people's shared ones, its project's,
its own agent's and, for a run in a repository, the notes of every repository
of its project. A repository note carries one more key, `"repository"`, the
repository's name. A person's private note is never in reach, of a search or
of a run's index.

### `read_task`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `task` | string | no | the run's own task |

Result: `{"id", "key", "title", "body", "status", "priority", "milestone": {"id", "title"} | null, "assignee": {"type", "id", "name"} | null, "project": {"id", "name"} | null, "repository": {"name", "chosen_by", "reason"} | null, "pull_request": {"number", "url"} | null, "plan": {"title", "author", "updated_at", "content"} | null, "merge_order": <int> | null, "siblings": [{"key", "title", "status", "repository", "merge_order", "pull_request": {"number", "url"} | null, "settled"}], "part_of": <key> | null, "sub_tasks": [{"id", "key", "title", "status"}], "comes_after": [<key>], "followed_by": [<key>], "lumi_question": {"id", "question", "asked_at"} | null}`.
`merge_order` is the task's place in the merge order of its split, from 1, and
`siblings` the other tasks of the split in that order; `null` and `[]` outside
a split or when no `after` link joins two of its tasks. `settled` is true once
a sibling is merged or cancelled. `assignee.type` is `agent` (with the agent's
id and name) or `human` (id `me`, the app's local person). `part_of` is the
task's parent, `sub_tasks` its sub-tasks in their order, `comes_after` the
tasks it has a direct `after` link to and `followed_by` those with one to it.
A task in `backlog` carries one more key, `"ready"`: true when a person marked
it Ready (`mark_task`), false while it is Unplanned; a task in any other
status has no `ready` key.
`lumi_question` is the question Lumi left open on the task with `ask_person`;
null when none waits or the task is finished.

### `read_comments`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `task` | string | no | the run's own task |
| `since` | string (RFC 3339) | no | only comments after this time |

Result: `{"comments": [{"id", "author", "author_type", "body", "pinned", "created_at", "replies_to"}]}`,
every comment on the task, oldest first, each body cut to 4096 bytes.
`replies_to` is the id of the comment this one replies to (an agent's first
words of a turn that comment started), null for any other comment.

### `list_artifacts`

No arguments. Result: `{"artifacts": [{"id", "title", "filename", "mime", "size", "from": "task" | "plan" | "project"}]}`:
the task's files, its plan, and its project's artifacts with their files. A
project artifact is listed as itself only when it has text, as `<title>.md`
(`text/markdown`); otherwise only its files are listed.

### `read_artifact`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `id` | string | yes | an id from `list_artifacts`; any other is refused |

Result: `{"id", "filename", "mime", "text"}` for a document or a text file up to
256 KiB, otherwise `{"id", "filename", "mime", "size", "path"}`, where `path` is
the file in the artifact store, which the sandbox shows read-only.

### `read_pull_request`

No arguments. Result: `{"pull_request": <the same object as `pull_request` in
`input.json`> | null}`: the failing checks and unresolved review comments.
`null` when the task has no repository or no pull request; a GitHub error is
`isError: true`.

### `choose_repository`

Offered only to a run whose task has no repository while its project has two
or more; to any other caller it does not exist ("there is no tool named").

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `repository` | string | yes | the repository's name, or its GitHub `owner/name`, matched case-insensitively |
| `reason` | string | yes | one line: why the work belongs there |
| `others` | list of objects | no | the other repositories the work needs, at most 7; see below |
| `task` | string | no | the run's own task |

Each `others` entry, with no other key:

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `repository` | string | yes | another repository of the task's project, by name or GitHub `owner/name`, case-insensitive |
| `plan` | string | yes | the part of the plan that belongs there, not blank, at most 65536 bytes; the new task's description, unchanged |
| `merge` | `before` or `after` | yes | whether that repository's change merges before or after this task's |
| `title` | string | no | the new task's title, at most 200 characters; `<this task's title> (<repository>)` by default |

Result: `{"recorded": "repository", "repository": <name>, "takes_effect": "when
the turn ends with a verdict"}`. A later call replaces an earlier one. An
unknown name is refused with every valid name. The choice is applied only when
the turn succeeds with a verdict and no question: the task gets the repository,
and every later turn a checkout there. A turn that ends with a verdict and no
choice blocks the task with the repositories listed; a question while choosing
gets the list appended. Moving the task back into the status the choice was
made in, before any turn wrote to a checkout, gives the choice back.

With `others`, the result also carries `"others": [{"repository", "merge"}]` in
the order given, and a later call without `others` clears them (a split
recorded through `propose_split` stays). A call is refused, and records nothing
(not the repository either), for more than 7 entries; a repository outside the
project, the one this call chooses, or one listed twice; a blank or oversized
`plan`; a `title` over 200 characters; a wrong shape; or a task that is already
part of a split ("cannot be split again"; choosing without `others` still
works). On a sub-task the refusal says "<KEY> is a sub-task of <PARENT>; to
split it across repositories call propose_split and name each piece's
repository": its pieces are filed after it, which a `before` repository cannot
be.

A choice with `others` is a split into sub-tasks, and goes the way of
`propose_split`'s: when the turn ends with a verdict and a `plan.md`, a person
is asked to accept it, and nothing is created until they do. The split has one
sub-task per repository, this one included, in merge order: the `before`
entries as given, then the chosen repository, then the `after` entries as
given, each starting after the one before it. Another repository's sub-task
has its entry's plan as its description; the chosen repository's is titled
`<this task's title> (<repository>)` and says that the goal and plan are the
parent's (its runs read them as `part_of`). Once accepted, the task is the
parent and keeps no repository, and a split task's default pull request
description starts with the merge order.

`read_task`'s `repository` is null while the task has none; `chosen_by` and
`reason` are null when the project supplied it.

### `read_checklist`

A task carries two checklists an agent can tick: the items of its **plan**, and
the items in its **description**, such as a "Done when" list. An item is a
Markdown task-list line, `- [ ] text`; a line like that inside a code block is
an example and is not counted.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `list` | `plan` \| `task` | yes | which checklist |
| `task` | string | no | the run's own task |

Result: `{"list", "done": <how many are ticked>, "total", "items": [{"number", "text", "done"}]}`.
`number` counts from 1 in the order the items appear. A task with no plan, or a
document with no items, has `total: 0`.

### `check_item`

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `list` | `plan` \| `task` | yes | which checklist |
| `item` | integer | yes | the item's number, from `read_checklist` |
| `done` | boolean | no | `false` unticks an item; `true` when left out |

Result: `{"recorded": "check", "item", "text", "done", "takes_effect": "when the turn ends with a verdict"}`.

A tick is a turn result, like a verdict. It is recorded at the call and written
into the document, as `- [x]`, when the turn ends with a verdict; a run that
fails, is cancelled or ends with a question ticks nothing. The item is found
again by its text, so a person editing the document meanwhile does not move the
tick to another line; an item whose text is gone by then is skipped. A number
the list does not have is refused with the range it does have.

### `propose_task`

For work a turn found and will not do itself: a bug outside the task, work the
task leaves unfinished, or debt that will cost someone later. Not for polish, a
nicety or a small tidy-up: those are named in the handover.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `title` | string | yes | what changes, in a line a person can read alone; at most 120 characters |
| `body` | string | yes | what to do and how to tell it is done; at most 8 KiB |
| `reason` | string | yes | one line, at most 300 characters: why this is worth a task |
| `seen` | string | no | the `newest` id from the open proposals this tool showed; left out on the first call |

Result: `{"proposed": true, "id": <proposal id>, "takes_effect": "when a person accepts it"}`.

A proposal is not a task. It has no key and is on no board until a person
accepts it with `accept_proposal`, which files it in Backlog; nothing starts
from there until a person moves it. One per run; a second is refused with what
the run already proposed: `this run already proposed "<title>"; a run proposes
one task`.

A proposal with the same title (letters compared without case) that is still
open, or that a person dismissed, is not filed again: the result is
`{"proposed": false, "already": "open" | "dismissed", "id": <that proposal>}`,
and it does not count against the one.

When the task's project has open proposals (a task with no project: the open
proposals with no project), a call whose `seen` is not the id of the newest of
them files nothing and shows them: `{"proposed": false, "open": [{"title",
"from_task"}, …], "newest": <id of open[0]>, "not_shown": <n>, "next": …}`.
`open` is the 30 newest, newest first; `not_shown` counts the older ones left
out. The agent judges whether one of them is the same work in other words; if
none is, it calls again with `seen` set to `newest`. If another proposal was
filed in between, the list is shown again. A shown list does not count against
the one.

### `propose_split`

For work better done as several tasks: parts that can go in parallel, or that
belong in different repositories. Only the turn that writes the task's plan
may propose one.

| Argument | Type | Required | Meaning |
| --- | --- | --- | --- |
| `sub_tasks` | list of objects | yes | the sub-tasks in the order they should start; see below |
| `reason` | string | yes | one line: why this is better as several tasks; the first line is kept, at most 300 characters |
| `task` | string | no | the run's own task |

Each `sub_tasks` entry:

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `title` | string | yes | the sub-task's title, at most 200 characters |
| `plan` | string | yes | its part of the plan, at most 65536 bytes; the sub-task's description |
| `repository` | string | no | the repository it works in, by name or GitHub `owner/name`, case-insensitive; required when the project has several, the project's one repository otherwise |
| `after` | string | no | what it starts after beyond the order, separated by commas: earlier positions in this list (from 1) or keys of this task's started sub-tasks |

Result: `{"recorded": "split", "sub_tasks": <count>, "takes_effect": "when the
turn ends with a verdict and a plan.md; a person then accepts or rejects it"}`.
A later call replaces an earlier one. A call is refused, and records nothing,
for: another task; a task with a pull request or whose run wrote to a
checkout; a task without a project; fewer than 2 entries (1 on a task that has
sub-tasks); more than 8 sub-tasks counting the started ones kept; on a
sub-task, more than its parent has room for ("<PARENT> can have at most 8
unfinished sub-tasks and has <n> besides <KEY>, so propose at most <room>") or
a first entry outside the sub-task's repository ("the first piece is <KEY>
itself, which works in `<repo>`; put the piece for `<repo>` first"); a blank or
oversized title or plan; an unknown, missing or superfluous repository; an
`after` that is not an earlier position or a started sub-task.

When the turn ends with a verdict, left a `plan.md`, changed no files and
judged nothing, the split becomes a proposal: it is posted as the agent's
pinned question, listing the sub-tasks with their repositories and `after`
links (and, on a parent, what is kept and what is replaced), and the task is
blocked. Any other turn's split is dropped with a Server comment saying why,
and the turn hands on as usual. A person accepts with `accept_split` and
rejects with `reject_split` (or the app's buttons, or Lumi), or answers the
question in their own words (see `answer_question`); a rejection's reason
reaches the next planning turn as `blocked_answer`. When the task's newest
proposal was rejected by a person and the new call has the same sub-tasks, the
result carries `"warning"` with the rejection's reason. If the turn ends with
that same split, plans included, no proposal is filed: the agent's pinned
question asks what should be different instead. Accepted, the sub-tasks are created under the task in
order with its project, priority and milestone, linked by their `after`, and
moved to To do, where the usual holds decide which starts; the task becomes
their parent, gets no run, and its status follows from them (`docs/WORKFLOW.md`,
"A parent's status"), so it finishes when the last of them merges. Completing the same run twice files one proposal, and accepting twice
creates each sub-task once.

On a sub-task, an accepted split files siblings, never sub-tasks of the
sub-task. The sub-task is the first piece: it keeps its key, runs, cost and
plan artifact, a Server comment keeps its old title and description and names
every piece, and its title and description narrow to entry 1. Entries 2 and on
are new sub-tasks of the same parent, placed right after it, with the parent's
priority and a comment naming where they were split from; each waits for what
the sub-task waited for, and what waited for the sub-task waits for each of
them. They take the status the sub-task returns to (To do instead of Backlog),
so the sibling hold runs them in order before the sub-tasks after them. The
sub-task's planner is resumed with an answer that tells it to plan the first
piece only. Rejecting changes nothing.

On a parent sent back to planning (`plan_again`), the run's input lists its
`sub_tasks` with their status and whether each has `started`. An accepted
split there cancels the sub-tasks that never started, after creating the new
ones, and leaves the others alone.

### `list_releases`

Arguments: `repository` (optional), the name of one of the task's project's
repositories; the task's own when left out. A task with no repository is told
to name one.

```json
{
  "known": true,
  "releases": [{"tag": "v0.1.3", "revision": "<sha>", "prerelease": false,
                "tagged_at": "<RFC 3339>" | null, "previous_tag": "v0.1.2" | null,
                "tasks": [{task}]}],
  "unreleased": [{task}],
  "suggested_version": "v0.1.4" | null
}
```

A `{task}` is `{"key", "title", "merge_revision", "on_base"}`. What it reads
is the repository's base branch and tags as of the last fetch
(`docs/DATA-MODEL.md`, "A repository's releases"):

- A release is a tag whose commit is on the base branch and whose name is a
  version: any prefix not ending in a digit or `.`, 2 to 4 number groups, an
  optional `-pre` (a pre-release) and `+build`, such as `v0.1.3`,
  `release-1.2.0` or `mypkg@2.0.0-beta.1`. `releases` is newest first.
- A release's `tasks` are the finished tasks (status Done with a merge
  recorded) whose merge is after `previous_tag` and up to the tag, oldest
  merge first, whatever their milestone. A full release counts from the
  previous full release, so it lists what its pre-releases had; a
  pre-release counts from the previous release of either kind.
- `unreleased` holds the finished tasks merged after the last release, and
  last those whose merge is not on the base branch (`on_base` false).
- `suggested_version` is the last full release with its last number raised
  by one; null without a full release.
- `known` is false until a fetch has recorded the base branch: then there
  are no releases and every finished task is unreleased.

### `preview_release`

Arguments: `repository` (optional, as `list_releases`), `commit` (optional; a
commit on the base branch in full or its first 7 or more characters, or the
base branch's name; the newest when left out or named) and `prerelease`
(optional, default false).

`{"revision", "previous_tag", "suggested_version", "tasks": [{task}], "notes"}`: what a
release made at that commit would hold. `revision` is the commit in full;
`previous_tag` is the last release at or before it, a full one unless
`prerelease` is true; `tasks` are the finished tasks merged after it and up to
the commit; `notes` are the release notes a draft of it would start with. The
person tool's answer also has `notes_state` (none, writing, ready or failed)
and `notes_written` (true when `notes` is the written text). A
commit that is not on the base branch, a prefix that names several, and a
repository no fetch has recorded are refused, naming the base branch and
saying "as of the last fetch".

## Person tools

`workspace` (a workspace id) defaults to the server's primary workspace, and the
caller must be a member of it. `task` is a task id or a key such as `HUL-4`
(any case); a task in a workspace the caller is not a member of is "no such
task", and a key that matches tasks in two of the caller's workspaces is refused
with a request for the id.

| Tool | Arguments (required in **bold**) | Result |
| --- | --- | --- |
| `list_projects` | `workspace` | `{"projects": [{"id", "name", "prefix", "repositories": [{"id", "name", "full_name", "base", "empty", "problem"}]}]}`; a repository's `id` is what `list_releases` and `preview_release` take; its `full_name` is `owner/name` on GitHub, else null; `empty` is true while its base has no files; `problem` is why its newest finished fetch failed, else null |
| `list_tasks` | `workspace`, `project` (id), `status`, `include_done` (bool, default false), `ready` (bool) | `{"tasks": [{"id", "key", "title", "status", "priority", "project", "updated_at", "ready", "lumi_asks"}]}`, newest first; `lumi_asks` is true while Lumi's question waits on the task. `ready` is in a task's object only while it is in `backlog`. Given, `ready` keeps only tasks in `backlog` in that state (`true` Ready, `false` Unplanned); `project`, `status` and `include_done` still apply, so `status: todo` with `ready: true` is empty. Left out, every task is listed |
| `read_task` | **`task`** | as the run tool |
| `read_comments` | **`task`**, `since` | as the run tool |
| `list_runs` | **`task`** | `{"runs": [{"id", "agent", "status", "attempt", "started_at", "finished_at", "summary", "error"}]}`, newest first |
| `read_agent_activity` | **`agent`** (id or name), `limit` (default 50, at most 200), `before` (a line's `at`), `workspace` | `{"lines": [{"at", "kind", "text", "task", "run"}], "more"}`, newest first: the lines of the Agents screen's Activity log (`kind` is `picked_up`, `pull_request`, `finished`, `asked`, `failed`, `timed_out` or `stopped`); `more` is true while older lines exist. An agent outside the workspace is "no such agent" |
| `list_artifacts` | `milestone` (id), `project` (id), `task` (id or key), `workspace` | `{"artifacts": [{"id", "title", "kind", "text_size", "updated_at", "files": [{"id", "filename", "mime", "size", "zip"}]}]}`, oldest first, sizes in bytes: what the milestone, the project itself (not its milestones or tasks) or the task keeps. Exactly one of `milestone`, `project` and `task`, else "name one of milestone, project or task". `kind` is the artifact's type; `text_size` is the length of its Markdown text, 0 when none. `workspace`, when given, must be the owner's |
| `read_artifact` | **`artifact`** (id), `file` (a file id from the listing), `entry` (a path inside a zip), `offset` (bytes, default 0) | Always `"artifact"` and `"title"`, and for a file `"file"`, `"filename"`, `"mime"`, `"size"`. Without `file`: the artifact's text when it has any, else its only file, else refused with how many it holds. Text: `{"text", "offset", "next_offset", "remaining"}`, at most 64 KiB cut on a character boundary; `next_offset` is null at the end; an `offset` past the end, inside a character or negative is refused. A zip (by mime or a `.zip` name) without `entry`: `{"entries": [{"path", "size"}], "entries_left_out"}`, at most 500 files, no directories, uncompressed sizes; `offset` is ignored. A file that gives no text: `{"unread": <reason>}`, one of "not text (<mime>)" (an entry's name stands in for its mime), "over the 10 MB limit (<size>)", "not valid UTF-8", "could not be read" |
| `create_task` | **`title`**, `body`, `project` (id), `workspace`, `priority` (`urgent`, `high`, `medium` or `low`; default `medium`) | `{"id", "key", "status": "backlog"}`; without a project, a task with no repository |
| `comment` | **`task`**, **`body`** | `{"id", "created_at"}`; mentions act as in the desktop |
| `comment_and_resume` | **`task`**, **`body`** | `{"key", "comment", "resumed", "status", "run"}` plus `"note"` when the resume could not start; as the app's "Comment and resume" on a Blocked task: the comment is stored, then the task resumes as Resume does (`resumeIssue` with no answer), so the agent Resume starts (the failed agent, after a failed run) reads the comment in its input; the comment's mentions are acted on after the resume. `run` is the live run's id, or `null`. Refused, writing nothing, when blank ("a comment needs words") and wherever the plain Resume is not offered: "{KEY} is {Status}, not Blocked; comment on it instead", a parent its sub-tasks block (the words of `resumeIssue`'s refusal), "answer the agent's question instead" (use `answer_question`), "this task waits on a reading of a turn; answer the agent or pass the turn instead" (use `pass_turn`) and "this task has no status to return to; move it where it should go instead". When the resume cannot start (the run cap, say) the comment is kept, `resumed` is false, and `note` is "the comment was kept, but the task could not be resumed: {reason}", also written on the task as a Server comment. Lumi's call writes Lumi's comment (author `server`, id `lumi`) and resumes as the person it acts for. Cannot be undone |
| `answer_question` | **`task`**, **`answer`**, `send_on` (bool) | `{"key", "status"}`; refused when blank or when the task is not blocked. With `send_on: true` the answer is sent on without a turn (see [WORKFLOW.md](WORKFLOW.md)): the result is `{"key", "status", "sent_on": true}`, the agent that asked gets no run and the task goes where its finished turn would have sent it; refused, writing nothing, with "nothing was asked; resume the task, or use pass_turn for a stopped turn" on anything but an agent's question, "the question proposes a split; accept or reject the split", "{KEY} has no repository yet; answer the question so the task is planned again", "{KEY} sets up a repository; answer the question so the setup goes on" and "the agent that asked is not known; answer the question to resume the task". On a task that waits on a proposed split the result adds `"split": "accepted" \| "rejected" \| "unclear"` and, when the person is told something, `"note"`. An answer to an agent's question that mentions an agent the restored status names gives that agent the next turn before the asker (see [WORKFLOW.md](WORKFLOW.md)); a mention in a plain `comment` on a Blocked task starts nothing. On a split, the answer is read by the decision model: a sure yes accepts (as `accept_split`); a sure no rejects, and the answer is the reason the next planning turn reads; a yes that asks for a different split rejects with that reason; anything else, or no decision model, or one that does not answer, is `unclear`: nothing changes, the text is kept as a comment and the person is told once per proposal. An answer that is exactly `accept_split` or `reject_split` (backticks and quotes aside, any case) accepts, or rejects with no reason, without being read |
| `list_notes` | `workspace`, `scope` (`workspace`, `project`, `repository`, `agent` or `person`), `query`, `include_archived` (bool) | `{"notes": [{"id", "scope", "scope_ref", "kind", "title", "body", "archived", "author", "private", "updated_at"}]}`, newest change first. Your own private notes are included (`private` true); nobody else's ever is |
| `archive_note` | **`id`**, `archived` (bool, default true; false brings it back) | `{"id", "archived"}`; another person's private note is "no such note: <id>" |
| `save_note` | **`scope`** (`person`, `workspace`, `project` or `repository`), `project` (id; needed for `project`), `repository` (id; needed for `repository`), **`kind`** (`decision`, `convention`, `preference`, `fact` or `gotcha`), **`title`**, **`body`**, `replaces` (a note's id), `workspace` | `{"id", "scope", "outcome": "added" \| "replaced" \| "already_saved", "replaced": <id> \| null}`. A `person` note is private: only the caller sees it (its `scope_ref` is their user id). A note is never rewritten: a live note in the same place that nearly repeats it (the agents' similarity rule) is `already_saved` when its body says the same, and `replaced` otherwise; `replaces` names the note to replace, which must be live, in the same scope and place and visible to the caller ("replaces must name a live note in the same place: <id>"). Author `lumi` for Lumi, `human` otherwise. Refused: "a project note needs project", "a repository note needs repository", "Project not found", "Repository not found" (not in the workspace), "a title has 1 to 120 characters", "a body has 1 to 600 characters". Asked-only; Lumi saves at most 3 notes in one answer ("Lumi saves at most 3 notes in one answer."), a person has no cap |
| `forget_note` | **`id`** | `{"id", "forgotten": true}`; deletes the note for good, and a note it had replaced is live again. A note the caller cannot see is "no such note: <id>". Asked-only, no Undo |
| `move_task` | **`task`**, **`status`** (`backlog`, `todo`, `in_progress`, `in_review`, `blocked` or `done`) | `{"key", "status", "started": {"run", "agent"} \| null}`; as dragging the card: only a move the workflow allows from where the task is, with the caller recorded on it. A move to `done` does what Merge does: it reads the pull request from GitHub and records the merge, and is refused while the pull request is open or GitHub cannot be asked. A task whose pull request merged may go to `done` from any status. A move to `done` on a task with no pull request and nothing published closes it with no merge revision, and is refused while a run is queued or running on it ("<KEY> has a run that is queued. Cancel it or let it finish, then move the task."). `started` names the run the move set off, when the new status belongs to an agent. On a parent that has not finished only `todo` and `backlog` are accepted, and they move its sub-tasks: `todo` queues those in Backlog, `backlog` returns those queued that no runner took; the result is `{"key", "status", "started": null, "sub_tasks": [<key>], "note"}`, with the parent's derived status and, when it did not reach the one asked for, a `note` saying why ("<KEY> stays In progress: its sub-tasks that have started were left where they are."). Any other status on such a parent is refused ("<KEY> has sub-tasks, so its status follows from them and it cannot be moved to <Status> by hand. …") |
| `cancel_run` | **`task`**, `run` (id; the task's live run when left out) | `{"key", "cancelled": <run id>, "agent", "status"}`; refused when the task has no queued or running run, or `run` is not one of them. The task stays where it is |
| `retry_run` | **`task`** | `{"key", "run", "agent", "status"}`; starts the task's newest run again with the same agent; a person's start, so a task waiting for another to merge starts anyway. Refused on a parent ("<KEY> has sub-tasks, so no run starts on it. Start one of its sub-tasks."), while a run is live, and unless the newest run `failed`, `timed_out` or was `cancelled`. A failed run blocks its task with the reason pinned; for such a task this resumes it, which starts the same agent again and returns `{"key", "run", "status"}` |
| `set_priority` | **`task`**, **`priority`** (`urgent`, `high`, `medium` or `low`) | `{"key", "priority"}`; on a sub-task it is stored but does not move the queue, which ranks a sub-task by its parent's priority |
| `read_checklist` | **`task`**, **`list`** (`plan` or `task`) | as the run tool: `{"list", "done", "total", "items": [{"number", "text", "done"}]}` |
| `list_proposals` | `state` (`open`, `accepted` or `dismissed`; default `open`), `workspace` | `{"proposals": [{"id", "title", "body", "reason", "state", "proposed_by", "from_task", "task", "created_at"}]}`, newest first. `proposed_by` is the agent's name, `from_task` the key of the task it was working on, `task` the key of the task an accepted proposal became |
| `accept_proposal` | **`proposal`** (id), `priority` (`urgent`, `high`, `medium` or `low`; default `medium`) | `{"id", "state": "accepted", "task": {"id", "key", "status": "backlog"}}`; the task is filed in the project the proposal came from, and its description ends with who proposed it and why. Refused when the proposal is not open. A proposal in a workspace the caller is not a member of is "no such proposal" |
| `dismiss_proposal` | **`proposal`** (id) | `{"id", "state": "dismissed"}`; kept, so the same title is not proposed again. Refused when the proposal is not open |
| `create_sub_task` | **`task`** (the parent), **`title`** | `{"id", "key", "status", "part_of"}`; the sub-task takes the parent's project, priority and milestone and goes last in its order; the queue ranks it by the parent's priority from then on |
| `link_sub_task` | **`task`** (the parent), **`sub_task`** | `{"key", "part_of", "moved_from"}`; the task goes last in the parent's order. A task under another parent moves, and `moved_from` names that parent's key (null otherwise) |
| `detach_sub_task` | **`task`** | `{"key", "was_part_of"}`; refused when the task is not a sub-task |
| `reorder_sub_tasks` | **`task`** (the parent), **`sub_tasks`** (list of `{"task"}`) | `{"key", "sub_tasks": [<key>]}` in the new order; refused unless the list names each sub-task of the parent exactly once |
| `add_after` | **`task`**, **`after`** | `{"key", "comes_after": [<key>]}`; the task comes after the other. Adding a link that is there changes nothing; one that would close a circle is refused |
| `remove_after` | **`task`**, **`after`** | `{"key", "comes_after": [<key>]}`; refused when there is no such link |
| `read_split` | **`task`** | `{"key", "state", "reason", "proposed_by", "dismiss_reason", "sub_tasks": [{"position", "title", "plan", "repository", "after", "task"}]}` for the task's newest split proposal; `state` is `open`, `accepted` or `dismissed`, `after` lists positions and keys, `task` is the sub-task's key once created. "no split was proposed for <KEY>" when there is none |
| `accept_split` | **`task`** | `{"key", "status", "sub_tasks": [{"key", "title", "status"}], "cancelled": [<key>]}`; the sub-tasks in order, and those of a parent that were replaced because they never started. On a sub-task, `sub_tasks` lists every piece in order, the task first, `cancelled` is empty, and `"part_of"` names the parent. Refused when no split is open, when the task is no longer blocked on it (the proposal is dismissed: "plan it again"), or when it was decided already |
| `reject_split` | **`task`**, `reason` | `{"key", "status"}`; rejects the open split and resumes the task, whose next planning turn reads the reason, or "Rejected, with no reason given." when there is none. Refused like `accept_split` when no split is open or the task has moved on |
| `pass_turn` | **`task`** | `{"key", "status"}`; says a turn the decision model stopped was finished: the person's comment "Passed: the turn was finished." answers the stop's note, the task returns to the status it left and goes on to the next agent, as it would have had the reading not stopped it. Refused with "this task is not waiting on a reading of a turn" unless the task is Blocked on the server's note about a succeeded turn a reading stopped; a failed run, an agent's question or any other block is refused. To give the agent another turn instead, use `answer_question` |
| `mark_task` | **`task`**, **`as`** (`ready` or `unplanned`) | `{"key", "ready"}`; marks a task in Backlog Ready (a person's judgement that the description is good enough to work from) or Unplanned. Nothing that starts work reads it, and it is kept when the task leaves Backlog and returns. Marking the state the task has succeeds. A task in any other status is refused: "<KEY> is <Status>; only a task in Backlog is marked Ready or Unplanned." `asked_only`: Lumi calls it only when a person asked in the conversation. It offers no Undo, and is not listed as one that cannot be undone |
| `ask_person` | **`task`**, **`question`** (at most 4096 bytes) | `{"id", "key", "created_at"}`; Lumi only: leaves the question on the task as Lumi's comment, and it waits in the Inbox as "Lumi asks · KEY" until a person answers. The task's status stays and no run starts. Refused for any caller but Lumi ("only Lumi asks through the Inbox; use comment to write on a task"), when blank ("a question needs words") or too long ("a question is at most 4096 bytes"), on a finished task ("<KEY> is finished; Lumi asks only about a task that is still open"), and while another of Lumi's questions is open on the task ("Lumi already has a question open on <KEY>, asked <time>: "<the question>". It waits in the Inbox; read_comments shows the answer once there is one."); a refused question leaves no comment. Not asked-only, so a routine may ask |
| `answer_lumi` | **`task`**, **`answer`** | `{"key", "comment"}`; as the Inbox's Answer box: the answer is stored as written as the caller's comment answering the question (`answers_comment_id`), its mentions act as in any comment, and the question closes. The task's status stays and no run starts. Refused for Lumi ("Lumi does not answer its own question"), when blank ("an answer needs words"), and when no question is open ("Lumi has no open question on <KEY>"). A plain `comment` does not close the question |
| `rerun_failed_checks` | **`task`** | `{"key", "pull_request": {"number", "url", "head", "ci", "behind_by"}}`; below |
| `update_branch` | **`task`** | `{"key", "pull_request": {"number", "url", "head", "ci", "behind_by"}}`; below |
| `list_routines` | `workspace` | `{"time_zone", "time_zone_set", "routines": [<routine>]}`; below |
| `read_routine` | **`routine`**, `workspace` | the routine; below |
| `create_routine` | **`name`**, **`prompt`**, **`every`**, **`at`**, `weekday`, `workspace` | the routine; below |
| `update_routine` | **`routine`**, `name`, `prompt`, `every`, `at`, `weekday`, `workspace` | the routine; below |
| `stop_routine` | **`routine`**, `workspace` | the routine; below |
| `start_routine` | **`routine`**, `workspace` | the routine; below |
| `delete_routine` | **`routine`**, `workspace` | `{"deleted": <name>}`; below |
| `set_time_zone` | **`time_zone`**, `workspace` | `{"time_zone", "routines": [{"name", "next_run"}]}`; below |
| `plan_again` | **`task`** | `{"key", "run", "agent", "status"}`; runs the planning turn again on a parent, by the agent that proposed its split when it is still there. Refused for a task without sub-tasks, a finished one, one with a live run, or one with an open split |
| `updates` | **`since`** (RFC 3339), `workspace` | below |
| `update_task` | **`task`**, `title`, `body` (at least one) | `{"key", "title", "body"}`, read back. As editing the task panel: runs of whitespace in `title` become one space and a blank title is refused ("a task needs a title"); `body` is stored as given |
| `set_milestone` | **`task`**, **`milestone`** (a milestone id, or `none` to clear) | `{"key", "milestone": {"id", "title"} \| null}`; a milestone of another workspace is refused |
| `set_assignee` | **`task`**, **`assignee`** (an agent id, `me` or `none`) | `{"key", "assignee": {"type", "id", "name"} \| null}`; `me` is the app's local person, as in the app's picker, not necessarily the caller. An agent of another workspace, or anything that is not an agent id, is refused |
| `abandon_task` | **`task`**, **`reason`** | `{"key", "status": "cancelled"}`; as the Abandon button: the trimmed reason is kept on the task and said in a comment from the caller, `Abandoned: <reason>`. A blank reason is refused ("say why the task is abandoned") |
| `list_milestones` | `workspace` | `{"milestones": [{"id", "title", "status", "project", "target_date"}]}`, oldest first; `project` is a project id or null |
| `list_agents` | `workspace` | `{"agents": [{"id", "name", "adapter", "model"}]}`, oldest first; never an agent's instructions or connector |
| `read_costs` | **`period`** (`today`, `3d`, `7d`, `30d` or `mtd`), `workspace` | below |
| `read_run` | **`run`** (id) | below; a run in a workspace the caller is not a member of is "no such run", as an unknown id |
| `read_effort` | **`task`** | below; a task elsewhere is refused as `list_runs` refuses it |
| `list_releases` | **`repository`** (id), `drafts` (bool, default false) | as the run tool; a repository outside the caller's workspaces is "no such repository", as an unknown id. With `drafts`, also the stored releases below |
| `read_release` | **`release`** | the release; below |
| `draft_release` | **`milestone`**, **`repository`** (ids), **`version`**, **`target`**, `name`, `notes`, `prerelease`, `left_out` | the release; below |
| `update_release` | **`release`**, `version`, `target`, `name`, `notes`, `prerelease`, `left_out` | the release; below |
| `delete_release` | **`release`** | `{"deleted": true}`; below |
| `preview_release` | **`repository`** (id), `commit`, `prerelease` (bool, default false) | as the run tool, refused as `list_releases` |
| `write_release_notes` | **`repository`** (id), `commit`, `prerelease`, `left_out`, `again` (bool, default false) | `{"state", "written", "reason", "task_count"}`; below |

### `updates`

```json
{
  "now": "<server time; pass it as the next since>",
  "tasks_moved":         [{"key", "id", "title", "from", "to", "actor", "at"}],
  "runs_finished":       [{"id", "task", "agent", "status", "error", "finished_at"}],
  "questions_waiting":   [{"key", "id", "title", "question", "asked_at", "new"}],
  "pull_requests_ready": [{"key", "id", "title", "number", "url", "since", "new"}]
}
```

- `tasks_moved`: status changes after `since`, oldest first; `actor` is the
  person's name, or null for the loop.
- `runs_finished`: runs that ended (`succeeded`, `failed`, `timed_out`,
  `cancelled`) after `since`.
- `questions_waiting`: every task blocked **now**, with its pinned question
  (null when a person blocked it without one). State, not a delta: `new` says
  whether it became blocked after `since`.
- `pull_requests_ready`: every task in review now with a pull request and no
  queued or running run; `since` is when it moved to review.
- Each list holds at most 100 rows.

### `rerun_failed_checks`

As the pull request's "Re-run failed checks" button: asks GitHub Actions to
run the failed jobs of the newest commit again, with the caller's own GitHub
token, one request per failed workflow run, never retried. The task does not
move, no run starts and no comment is written; the cached pull request reads
CI as running at once (`ci` is `running`, `failing`, `passing` or `none`).

- A task without a pull request is refused: "<KEY> has no pull request".
- Refused without a token, on a merged or closed pull request, while CI is
  running ("CI is still running on #N") or not failing ("CI is not failing on
  #N"), and when no failed check was run by GitHub Actions.
- A 403 or 404 from GitHub that is not a rate limit says which permission the
  token needs ("Actions: Read and write", or the `repo` scope) and what GitHub
  said; any other refusal is "GitHub refused to re-run the checks on #N:
  <reason>".
- `asked_only`, and it cannot be undone.

### `update_branch`

As the pull request's "Update from <base>" button: asks GitHub to merge the
base branch into the pull request's branch, pinned to the head it read, with
the caller's own GitHub token. The task does not move, no run starts and no
comment is written. The result has the new head and `behind_by` 0 once GitHub
has moved it; when GitHub takes longer, the row as it was and a sync catches
up.

- A task without a pull request is refused: "<KEY> has no pull request".
- Refused without a token, on a merged or closed pull request, when it is
  already up to date, while an agent works on the task, and while the task
  has work that is not pushed to the pull request yet.
- A refusal from GitHub is "GitHub refused to update #N from <base>:
  <reason>"; a conflict adds that resolving it is an agent's job.
- `asked_only`, and it cannot be undone.

### Routines

A routine is a prompt Lumi is given daily or weekly, in the workspace's time
zone, acting for the person who made it. The tools call the engine methods
the app's GraphQL calls, with the same refusals.

- `routine` is a routine's id, or its exact name in any case, in the
  `workspace` given (the primary workspace when left out). A routine the
  caller may not see, or a deleted one, is "no such routine: <as named>".
- Any member may list, read, make, change, stop, start and delete the
  workspace's routines. Only an owner sets the time zone: "only an owner can
  do that".
- A routine is answered as `{"id", "name", "prompt", "every", "at",
  "weekday", "schedule", "time_zone", "active", "next_run", "for"}`. `every`
  is `daily` or `weekly`; `at` is `HH:MM`, 24-hour, in the workspace's zone;
  `weekday` is `monday` to `sunday`, or null when daily; `schedule` says it in
  a sentence; `time_zone` is the zone's IANA name (`UTC` when none is set);
  `next_run` is RFC 3339 with that zone's offset
  (`2026-12-14T09:00:00+07:00`), or null while it is stopped; `for` is the
  name of the person it acts for, null once that person is gone.
- `list_routines` lists those not deleted, oldest first; `time_zone_set` is
  whether an owner set the zone. Each row also has `last_run`: its newest
  firing, or null when it never fired.
- `read_routine` also answers `runs`: the newest 20 firings, newest first. A
  firing is told as `{"id", "trigger", "status", "reason", "due_at",
  "started_at", "finished_at"}`: `trigger` is `schedule` or `run_now`;
  `status` and `reason` are as under Firing below; the times are RFC 3339
  with the workspace zone's offset, like `next_run`, and `finished_at` is
  null while it runs.
- `run_routine` fires the routine now, whether it is active or stopped, for
  the routine's person, and leaves its next scheduled run where it is. It
  answers `{"routine": <name>, "firing": <firing id>, "status", "reason"}`:
  `running` when Lumi's job was queued, or `failed` with its reason when the
  firing could not start. Both are a successful call.
- `update_routine` changes what is given; the rest stays. A new schedule
  moves the next run of an active routine. Stopping a stopped routine, or
  starting an active one, succeeds and changes nothing.
- `delete_routine`: the routine never runs again and leaves every list.
- `set_time_zone` moves the next run of every active routine into the new
  zone, and lists them with their new times.
- A routine Lumi made records its job, and the reply lists it
  (`LumiMessage.createdRoutines`).
- The seven that change something are `asked_only`. Undo: `create_routine` by
  `delete_routine`; `update_routine` by `update_routine` with everything the
  routine had before; `stop_routine` and `start_routine` by the other, when
  they changed something; `set_time_zone` by the former zone, `UTC` when none
  was set. Each inverse names the routine by id. `delete_routine` and
  `run_routine` cannot be undone.
- The app reads and does the same through GraphQL: `Routine.runs(limit)`
  (newest first, 20 when left out, kept within 1 to 100), `Routine.lastRun`
  and `Mutation.runRoutineNow(id)`, which calls what `run_routine` calls.

Firing:

- The server looks every 30 seconds for active routines whose next run has
  come. A due routine's next run moves to the first schedule time after now
  before it fires, so any number of missed times make one firing.
- A firing is a `lumi` runner job asked as the routine's person, with the
  routine's prompt, the time, and its last 3 reports (each cut to 3000
  characters). Lumi's reply is posted in Lumi's panel as the routine's report
  (`LumiMessage.routineId`), titled `<name> · <day month>` in the workspace's
  time zone.
- Every firing is kept in the run history with its status: `running`,
  `sent`, `failed` or `skipped`. A firing is `skipped` when the previous one
  of the routine is still running, and `failed` when it cannot start (the
  person is gone or no longer a member, Lumi has no harness, the workspace
  has no repository), when the job ends in an error or an empty reply, or
  when no runner picks the job up within 30 minutes. A failed or skipped
  firing posts nothing in the panel; its reason is on the row.
- A stopped or deleted routine does not fire. Deleting one keeps its
  reports, and a firing running at that moment still posts its report.

The refusals (`<...>` is the value as written):

- "a routine needs a name"; "a routine's name is at most 80 characters"
- "a routine needs a prompt: what Lumi should do each time"; "a routine's
  prompt is at most 4000 bytes"
- "a routine runs daily or weekly"
- "<at> is not a time of day; write it as HH:MM, 24-hour, like 18:00"
- "a weekly routine needs its weekday"; "<weekday> is not a weekday; write it
  in full, like monday"
- "there is already a routine named "<name>"; pick another name or change
  that one"
- "a workspace has at most 50 routines"
- "<zone> is not a time zone this server knows; use an IANA name like
  Asia/Jakarta"
- "no such routine: <as named>"
- "<name> is still running; wait for it to finish"

### Releases

A release stored in Hulahoop: one milestone, one repository with a GitHub
remote, and the commit its target meant when it was last saved. The tools
call the engine methods the app's GraphQL calls (`createRelease`,
`updateRelease`, `deleteRelease`, `release`), with the same refusals. No tool
publishes, and none of these writes to GitHub; a save with a `target` reads
the commit from GitHub.

Publishing is a person's action in the app (`publishRelease`), so neither a
person tool nor a run tool reaches it, and Lumi cannot publish. This is the
one exception to "a new action comes with its person tool": a release's tag
and page are public, and a person reviews the notes before they go out.

- `draft_release`, `update_release` and `delete_release` are `asked_only`
  and offer no Undo.
- `left_out` is `[{"task": <id or key>}]` and replaces the whole set. A
  field of `update_release` left out keeps its value; `name: ""` clears the
  name, and blank `notes` bring back the notes worked out from the tasks.
  Notes equal to those are not stored, so they keep following the tasks.
- A release is answered as `{"id", "milestone_id", "repository": {"id",
  "name"}, "version", "name", "target", "target_commit", "notes",
  "notes_edited", "prerelease", "status" (draft or published), "tasks":
  [{"key", "title", "pr", "left_out"}], "tasks_problem", "publish_error",
  "publish_unanswered", "published_at", "github_url", "created_at",
  "updated_at"}`.
- `read_release` also asks GitHub two things now, never stored:
  `"ci": {"state": "passing|failing|running|none", "failed_check",
  "problem"}`, the checks on `target_commit` (`failed_check` names the first
  failing check while the state is failing; when GitHub will not show the
  checks the state is `none` and `problem` says why), and
  `"access": {"can_publish", "missing", "problem"}`, whether the GitHub App
  may publish to the repository. `missing` is the first of `GitHub remote`,
  `GitHub connection`, `Installation on <owner>/<name>` and `Contents write`
  the connection lacks; when GitHub cannot be asked, `can_publish` is false
  and `problem` holds the error. Only `read_release` asks for them:
  `draft_release`, `update_release` and `list_releases` answer without `ci`
  and `access`.
- `list_releases` with `drafts: true` adds `"drafts": [{"id", "version",
  "name", "milestone", "status", "prerelease", "target", "target_commit"}]`,
  newest first, beside `releases`. Without it there is no `drafts` key.
- A release answer also has `notes_state` and `notes_written`, as
  `preview_release`'s. `notes_state` is the writing for its ticked tasks even
  when the notes are edited (`notes_written` is then false), so the edits can
  be replaced with it: `update_release` with blank `notes` clears them.
- `write_release_notes` asks the workspace's Lumi harness to write the notes
  of the release `preview_release` describes, `left_out` aside, as the app's
  `writeReleaseNotes` does. It is `asked_only`. The text is kept for the
  repository and that set of tasks and shows as the notes of every unedited
  release holding them; it never replaces notes a person wrote. Notes for the
  same tasks are answered as they stand unless `again`. With no harness, or
  no task ticked, nothing is written and `state` is none.

Refusals, as sentences:

- "a release is made from a milestone of the repository's project"
- "<repository> has no GitHub remote, so a release cannot be published from it"
- `` `<version>` cannot be a tag name ``
- `` `<version>` is already a tag on <owner>/<name> ``
- "<owner>/<name> already has a release <version>"
- "a release needs a target: a branch or a commit"
- `` GitHub knows no branch or commit `<target>` in <owner>/<name> ``
- "<id> is not a task of this workspace"
- "a published release cannot be changed"
- "the last publish got no answer from GitHub; publish again to find out
  whether it was made"
- "no such release"
- "too many notes were written for this repository in the last hour; try
  again later"

### `read_costs`

Cost control's report for the workspace and period, the same figures the app
shows, split by project as well. A `spend` object is `{"runs", "succeeded",
"failed", "cancelled", "tokens_in", "tokens_out", "cache_read", "cache_write",
"cost_usd", "priced_runs", "unpriced_runs"}`; `failed` counts timed-out runs too.

```json
{
  "period": "7d", "start": "<RFC 3339>", "end": "<RFC 3339>",
  "basis": "api_rates",
  "note": "<what every figure means>",
  "total": {spend},
  "days": [{"day": "2026-12-07", spend}],
  "projects": [{"project": {"id", "name"} | null, spend}],
  "project_days": [{"day", "project": {"id", "name"} | null, spend}]
}
```

- Every `cost_usd` is an estimate: what the runs would cost at API rates,
  whether or not a subscription paid for them (`basis: "api_rates"`). A run
  without a price is counted in `runs` and `unpriced_runs` but adds nothing to
  `cost_usd`.
- Days are UTC, by when a run finished; only days with runs are listed.
- `project` is null for tasks in no project. `projects` rows sum to `total`,
  and a day's `project_days` rows sum to that day.

### `read_run`

```json
{
  "id", "task": "<key>", "agent": "<name> | null", "status", "attempt",
  "started_at", "finished_at", "summary": "<closing message> | null",
  "reason": {"category", "error", "reading"} | null,
  "turns", "tool_calls",
  "tokens": {"in", "out", "cache_read", "cache_write"},
  "model": "<the model that answered, else the one asked for>",
  "cost": {"api_equivalent_usd", "actual_usd", "source", "estimated"}
}
```

- `reason` is set exactly when `status` is `failed`, `timed_out` or
  `cancelled`: `category` is the failure category the server recorded (such
  as `runner` or `auth`), or null, and `error` what the run or the person
  stopping it said (`cancelled by a human`).
- `reason.reading` is the decision model's reading of why the run failed, or
  null when it made none (no model connected, or it was not sure):
  `{"cause", "text", "quote", "quote_from", "action", "model", "probability"}`.
  `cause` is a `stuck_cause` key and `text` its sentence; `quote` the line of
  the run's output it relied on, redacted, and `quote_from` where that line
  was (`error`, `setup_log` or `output`); `action` what a person can do, or
  null when the model was not sure. It is shown only; nothing acts on it.
- `cost.source` is how the cost was found. `estimated` is false for a cost a
  harness `reported` (or `never_started`), true for any other source, and null
  when the run has none.

### `read_effort`

What a task and its sub-tasks took, the figures of the task's Activity. An
`effort` object is `{"runs", "failed_runs", "turns", "tool_calls", "tokens",
"cost_usd"}`.

```json
{
  "key": "HUL-1", "basis": "api_rates",
  "total": {effort},
  "tasks": [{"key", "title", "status", "this_task": true, effort},
            {"key", "title", "status", "this_task": false, effort}]
}
```

- `tasks` holds the task itself first (`this_task: true`), then its sub-tasks
  in their order; a task without sub-tasks has one row. A task with no runs
  has a row of zeros.
- `total` is the sum of the rows. Every run belongs to one task, so Cost
  control counts it once whatever the roll-up shows.
- `failed_runs` counts `failed` runs only, `turns` are model turns, `tokens`
  are in and out together and `cost_usd` an estimate at API rates.

## Turn results

- `record_verdict`, `ask_question`, `return_task` and `name_commit` only
  record. They take effect when the turn ends. Among `record_verdict`,
  `ask_question` and `return_task`, the last call wins.
- A succeeded turn that recorded a return posts `Returned to {To}: {reason}` as
  the agent's comment, publishes its head as a question does, and owes the
  earlier agent a turn, which starts now. The returner is not counted as served,
  so it runs again after that agent; agents between the two that already
  served stay served. No decision reading is made of a returning turn, and a
  split, a repository choice or ticks it recorded are not applied. A failed
  turn's return is not carried out.
- The same agent returns the task to the same agent once per stay in a status
  (`issues.turn_returns`). The second time the return is not carried out: the
  server says so on the task, the reason becomes the returner's pinned question
  and the task is Blocked, so a person answers it; naming the earlier agent in
  the answer gives it the turn. A return whose target has no earlier turn in
  the status any more blocks the task with a pinned note and the reason. A
  task a person moved to Blocked or a terminal status meanwhile gets only the
  `Returned to` comment.
- `ask_for_build_room` changes nothing when the turn ends: its grant takes
  effect while the turn runs.
- `propose_split` (and `choose_repository` with `others`) only records too: the
  split becomes a proposal when the turn ends with a verdict and a `plan.md`,
  and the task then waits for a person instead of being handed on.
- Nothing is read from the final message. It stays prose for people, and a
  reviewer's final message is still the review body.
- A turn that ends without a verdict, a question or a return is reminded once, in the same
  session, to make the call. If it still records none, the task waits for a
  person with the closing message shown.
- A turn that changed files and named no commit, even after the reminder, gets
  the task's title as its commit title.
- Tools that cannot be reached fail the run as a host failure; the run is
  retried once.

## The call record

Every `tools/call` to a tool the caller has leaves one row in `mcp_calls`,
success or not: the caller kind (`run`, `person` or `lumi`), the tool, its
arguments (JSON, cut to 4096 bytes), whether it succeeded and why not, and the
run, task, workspace and user it touched. A call by Lumi names the person who
asked as its user and the question's job in `lumi_job_id`; the Lumi panel
reads what Lumi is reading and an answer's sources from those rows
(`LumiMessage.reading` and `sources`). What Lumi changed, or tried to, is
read from the same rows: `LumiMessage.actions` lists a reply's job's changing
calls, done or refused with the call's error as the reason, and
`Issue.lumiActions` the changes Lumi made on a task (its comments left out),
each with the person it acted for. A `read_artifact` call that returned
text or a zip's file list also names the artifact it read in `artifact_id`;
an answer's `LumiMessage.artifactSources` is read from it, each artifact once
and only those of the answer's own workspace.

A call that worked and can be put back stores its inverse in `undo`, as JSON
`{"tool", "arguments"}` with ids, never cut; `undone_at` is when a person ran
it. `LumiAction.undo` is `none` on a refused row, else `never` for a tool
whose changes are never undone, `undone` once undone, `available` when an
Undo is stored, and `none` otherwise. `Issue.lumiActions` leaves out a change
that was undone. A person reads the calls through GraphQL:

```graphql
mcpCalls(issueId: UUID, runId: UUID, limit: Int = 100): [McpCall!]!
# McpCall: id runId issueId userId caller tool arguments ok error createdAt
```

Newest first; at least one of `issueId` and `runId` is required.

Sub-tasks are one level deep: a sub-task cannot have sub-tasks, and a task with
sub-tasks cannot become one. A task is never part of itself or of a task in
another workspace, and an `after` link never joins two workspaces. A task
with a pull request cannot have sub-tasks ("<KEY> has a pull request; a task
with a pull request cannot have sub-tasks"), nor can one with a live run ("a
run is live on <KEY>; cancel it or let it finish before giving it
sub-tasks"). Linking, detaching, reordering and removing an `after` link
dispatch the tasks they may have freed. A run token
has none of the six link tools; it reads the links through `read_task`.

## What a person token may change

`move_task`, `cancel_run`, `retry_run`, `set_priority`, `update_task`,
`set_milestone`, `set_assignee` and `abandon_task` act only on a task in
a workspace the caller is a member of, the same rule as every other person
tool: a task anywhere else is "no such task". A project has no members of its
own; membership is of the workspace that holds it. A run token has none of
these tools, even for its own task: a run ends its turn through its verdict and
cannot move its task, stop a run or start one.

`move_task` cannot abandon a task (`cancelled` is not a status it accepts);
that needs a reason and is done with `abandon_task`, which calls the same code
as the desktop's Abandon button.

The routine tools act only on a routine of a workspace the caller is a member
of, and `set_time_zone` only for an owner of the workspace.

`list_artifacts` and `read_artifact` only read. A milestone, project, task or
artifact outside the caller's workspaces is "no such milestone", "no such
project", "no such task" or "no such artifact", the same text as one that does
not exist. They are separate from the run tools of the same names, which read
only the run's own task and its project.

## Versioning

This is contract version 1. Later changes add tools or optional arguments
(`move_task`, `cancel_run`, `retry_run`, `set_priority` and the eight tools
from `update_task` to `read_run` were added this way, as were `read_task`'s
`milestone` and `assignee`);
tool names, required arguments and result fields are not renamed or removed.

## Differences from the draft `CONTRACT.md`

- `record_verdict` takes only the verdict. The findings stay in the final
  message, which remains the review body.
- `list_runs` and `list_projects` are added: the task asks to read a task's
  runs, and `create_task` needs a way to name a project.
- `read_task` and `read_comments` exist for both token kinds under the same
  name.
