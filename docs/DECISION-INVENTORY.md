# Decisions made by keyword, marker or fixed rule

This page lists every place where the server, the runner, the core library or
the CLI reads text, or picks a next step, by matching words, reading a marker
or following a fixed rule. For each one it says whether the decision model
([CONNECTORS.md](CONNECTORS.md)) should be asked as well, or whether the rule
stays as it is and why. It is the yardstick for "offload as much of the
decision as possible" (HUL-177).

It was written against `main` at `c7c953a` (2026-12-09) and is corrected when
the code it names moves. Section A's failure entries (A1 to A3) were checked
again on 2026-12-16, after HUL-177 sub-task 1. Places are named by file and
function, not by line, so they can be found after the code moves.

## The rules every ruling follows

- **Hulahoop works fully with no decision model.** The model is asked *in
  addition*. With no model, an unsure answer (below 0.8), an error or a
  timeout, today's rule stands.
- **The model reads; fixed code acts.** It answers a closed question from a
  short list, and what each answer leads to is written in code.
- **What the model may trigger:** running a turn again, waiting, choosing the
  next agent within the workflow, writing a reason, asking a person. **Never:**
  a merge, a cancellation, a deletion, anything sent outside (GitHub, a push),
  spending without a bound, or starting an agent on a task no person put in
  To do.
- **Every automatic action has a bound**, and every reading is stored and shown.

## How a ruling is made

1. **Never the model's:** anything that merges, cancels, deletes, pushes or
   writes outside, spends without a bound, or starts an agent on a task no
   person put in To do.
2. **Keep** when the input is structured (a tool call, an exit status, a GitHub
   state field, a number), when the text is Hulahoop's own fixed wording passed
   between runner and server, when it parses a document format a person wrote
   (`WORKFLOWS.md`, a checklist), or when it matches a name.
3. **Decision model** when the input is free text written by a person, an
   agent or a tool, the question is closed, the action it leads to is one the
   model may trigger, and it is bounded. Always in addition to today's rule.
4. A keyword rule kept as the no-model fallback is ruled **Decision model**
   (the model is asked on top), not Keep.

A ruling is one of: `Decision model` (with the task that follows, M1 to M7),
`Decision model, already planned` (with the HUL-177 sub-task; "done" once it
has landed), `Keep` (with the reason) or `Keep, with a defect` (with the
defect, F3 to F8, listed at the end).

**How often a reading is wrong** can only be told where both readings are
stored. A failure's reading (`read_failed_run`, `failures/read.rs`) and a
turn's reading store Hulahoop's own reading beside the model's
(`decisions.marker`); for every other entry the answer is "not recorded:
nothing stores this reading". The parent's measured figures (2026-12-08,
before sub-task 1, when only `complete_run` read a failure): the model was
asked 10 times in 10 days, all of kind `failure`, all ten right; 28 runs
failed in that time, so 18 were not read. Since sub-task 1 every failed run is
read, except a cancelled one. The kinds `turn_ending`
and `needs_person` are recorded since every succeeded turn is read
(2026-12-09); see B4 for their figures.

## A. Why a run failed

### A1. The keyword category of a failure

- **Place:** `crates/server/src/engine.rs`, `persist_run_metrics`; called from
  `complete_run` (`engine/runner_api.rs`), the reaper (`engine/housekeeping.rs`),
  `finish_server_error` (`engine/issues.rs`) and a cancel (`engine/runs.rs`).
- **Today:** the run's stop kind, through `failures/kind.rs` `category`:
  `host_lost`, `tools_unreachable`, `memory_queued`, `report_refused` and
  `server_error` → `runner`; `memory_lone` → `out_of_memory`; `setup` →
  `setup`; `timeout` → `timeout`; `output_limit` → `artifact_limit`;
  `signal` → `killed`. Only a run with no such kind (`quit`, `conflicts`,
  `disk`, `runner_error`, none) is read from its words: the error's first
  line `contains` `provider` or `model` → `provider`, else `other`.
- **Wrong how often:** before sub-task 1 (2026-12-08), 18 of 28 failures were
  not read, so their keyword category was not checked. Every failure is read
  now, so the query at the end of this page compares the two readings for all
  of them.
- **A wrong answer costs:** the keyword category no longer decides what
  follows: it is the decision's `marker` and the cost screen's line, and it
  never starts a remedy ([DECISIONS.md](DECISIONS.md#the-answers-and-their-remedies)).
  `runner` still keeps a run out of the 12-run cap and keeps the reading from
  replacing the category; the model is still asked. A person cannot change it.
- **Ruling:** Decision model (sub-task 1, done). The keywords stay as the
  fallback.

### A2. The model's reading of a failure

- **Place:** `crates/server/src/failures/read.rs`, `read_failed_run`;
  `own_reading`, `remedy_for` and `bound` in `failures.rs`; `settle_failure`
  and `act_on_failure` in `failures/act.rs`. Called from `complete_run`
  (`engine/runner_api.rs`), `reap_dead_runs` (`engine/housekeeping.rs`) and
  `finish_server_error` (`engine/issues.rs`, read and stored only).
- **Today:** the model picks one of the 13 `FAILURES` (`decision.rs`).
  Hulahoop's own certain reading (`own_reading`: `timeout`, `auth`,
  `out_of_memory`, `setup`) comes first and wins. The model is asked about
  every failed run, also when the own reading is certain, so the two can be
  compared; it is not asked when the stored secrets cannot be read. Its answer
  is acted on only when there is no own reading and it is at 0.8 or more. The
  reading replaces `runs.failure_category` unless the stored category is
  `runner`. A cancelled run is never read. Each answer leads to a fixed remedy
  within a bound, recorded in `run_remedies`. The answers, remedies and bounds
  are the table in [DECISIONS.md](DECISIONS.md#the-answers-and-their-remedies).
- **Wrong how often:** before sub-task 1 (2026-12-08), 10 readings in 10 days,
  all right, and 18 of 28 failures not read. Every failure is read since; the
  query at the end of this page compares the two readings.
- **A wrong answer costs:** a wrong `auth`, `out_of_memory`, `rate_limit` or
  `network` costs at most the bounded automatic runs (a chain is at most four);
  a wrong `setup`, `conflict` or `task` blocks a task that could have run
  again, with "Read as" in the note. A person stops a remedy by cancelling the
  queued run.
- **Ruling:** Decision model (sub-task 1, done).

### A3. Advice on a failure note

- **Place:** `crates/server/src/engine/failed_turn.rs`, `advice`, used by
  `failure_note`.
- **Today:** an advice sentence only for the categories `auth`, `quota`,
  `rate_limit` and `wrong_model`, or for an expired session; an `auth`
  reading that failed again after Hulahoop ran the turn again gets the "sign
  in again" sentence. `failure_note` adds `Read as: …` for a model's `setup`,
  `conflict` or `task`, and how many times Hulahoop ran the turn again. With
  no model, the category is the own reading or the keyword one, so only an
  expired sign-in gets advice. What each category leads to is in
  [DECISIONS.md](DECISIONS.md#the-answers-and-their-remedies).
  A reading's suggested action is left out where this advice, the setup
  sentence or the closing Resume sentence already says it (`says_already`).
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a person reads a failure note with no hint of what
  to do.
- **Ruling:** Decision model (sub-task 1, done).

### A4. An expired sign-in

- **Place:** `crates/core/src/credential.rs`, `session_expired`; used by
  `spawn_and_stream` in `crates/runner/src/exec/turn.rs`.
- **Today:** one of the last 15 output lines contains `OAuth session expired
  and could not be refreshed`, or both `Authentication failed for "` and
  `Credentials may have expired`. It forces the category `auth` and gives the
  turn one extra try after a sign-in sync.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a missed one leaves a task Blocked; a false one
  costs one extra try.
- **Ruling:** Keep: it is the harness's own error wording and certain when it
  matches. What it misses is read by the model through A2.

### A5. A run the host lost

- **Place:** `crates/server/src/resume.rs`, `resume_one`; the query
  `newest_two_with_loss` in `services/runs.rs`; `failures/kind.rs`,
  `host_lost` and `HOST_LOST`.
- **Today:** the run's `stop_kind` is `host_lost`, `tools_unreachable` or
  `memory_queued`. One such failure is run again by itself; two in a row go
  to a person.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a real failure read as a lost host costs one more
  run; the reverse leaves a task Blocked that only needed to run again.
- **Ruling:** Keep: a field of the completion (`stop_kind`) or one the
  server writes itself; the sentences beside it are for people (F3, fixed).

### A6. A failed setup command's output

- **Place:** `crates/server/src/engine/failed_turn.rs`, `setup_output`.
- **Today:** the run's `stop_kind` is `setup`; the note then quotes the last
  20 lines of the error.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** wording only: the note quotes the output or not.
- **Ruling:** Keep: a field of the completion (F3, fixed). What caused the
  setup failure, inside its log, is A2's question (the HUL-150 case).

### A7. A provider refusal the harness recorded

- **Place:** `crates/server/src/engine.rs`, `adapter_failure`; used in
  `complete_run`.
- **Today:** the last `"finalError":"…"` in the transcript. A turn that
  recorded no result and carries such an error is failed, not parked for a
  person.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** the task is Failed rather than Blocked, for the
  same person; one resume.
- **Ruling:** Keep: it is the harness's own error field. The failure it
  produces is then read by the model through A2.

### A8. A run's status from its exit

- **Place:** `crates/runner/src/exec/transcript.rs`, `run_status`.
- **Today:** `timed_out` → `timed_out`; exit 0 and no error → `succeeded`;
  anything else → `failed`. `is_error`, `subtype: error_*` and
  `stopReason: error` in the transcript are not read, so a harness that exits 0
  after a model error has succeeded.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** the turn then owes a result, is reminded once
  (B5), and is parked or failed by A7.
- **Ruling:** Keep: an exit status. The parked case is sub-task 3's.

### A9. One more try when the harness quits

- **Place:** `crates/runner/src/exec/turn.rs`, `spawn_and_stream`;
  `crates/runner/src/exec/turn/again.rs`, `try_again_if_cut_off`.
- **Today:** a non-zero exit, or an end by a signal, with no error the runner
  set is `quit` (reported as kind `quit` or `signal`, with "the agent exited
  with status N." or "the agent was killed by signal N."): the turn is started once more in the same session
  after 20 s, and once more besides when the session expired (A4). A run the
  runner or the server stopped (its wall clock `timeout_minutes`, memory,
  disk, the artifact limit, a person) is never tried again.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** one extra turn's tokens.
- **Ruling:** Keep: an exit status, bounded at one try of each kind. A
  signal is reported as a signal (F3, fixed).

### A10. Whether a failed setup lets the agent start

- **Place:** `crates/runner/src/exec/commands.rs`, `InTree::setup` and
  `missing_programs`; `crates/runner/src/exec/turn/setup.rs`, `agent_starts`
  and `holds_work`.
- **Today:** exit 127 and a first word that `command -v` cannot find → "needs
  `x`, which is not on this run's PATH", not repairable; past 20 minutes → not
  repairable; any other failure → repairable. The agent starts on a repairable
  failure only when there are conflicts or the checkout holds work.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** an agent started on a broken setup wastes a turn;
  one not started leaves the task to a person.
- **Ruling:** Keep: an exit status and a shell lookup, not text.

### A11. Why a Lumi job failed

- **Place:** `crates/runner/src/exec/lumi.rs`, `lumi_failure_category`.
- **Today:** stderr and everything the harness said, lowercased, `contains`,
  in order: `unauthorized`, `authentication`, `login`, `invalid api key`,
  `api key`, `oauth`, `credentials` → authentication; `rate limit`,
  `too many requests`, `429` → rate limit; `insufficient quota`, `billing`,
  `credit balance` → quota; `model not found`, `unknown model`,
  `invalid model`, `model is not available` → model; anything else → a general
  line.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a misleading message to a person; "login" or "429"
  anywhere in Lumi's answer is enough to mislead it.
- **Ruling:** Decision model (M6). The keywords stay as the fallback.

### A12. Which GitHub permission is missing

- **Place:** `crates/server/src/github.rs`, `missing_permission`; used through
  `missing_permission_note` (`engine.rs`) by `failed_github_job_comment` and
  `landed` (`engine/runner_api.rs`).
- **Today:** a backticked permission name; or GitHub's `Resource not
  accessible by integration` with the runner's own `github refused the pull
  request`, `… the review`, `… the verdict comment` or `… the check runs`
  prefix; or `Permission to ` with ` denied to `.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a comment names the wrong permission, or none.
- **Ruling:** Keep: GitHub's fixed error wording, and it only writes a comment.

### A13. A review on Hulahoop's own pull request

- **Place:** `crates/runner/src/exec/github.rs`, `job_review_pr`.
- **Today:** GitHub's refusal contains `your own pull request` → the verdict
  is posted as a comment instead of a review.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** the verdict appears on GitHub in the other form.
- **Ruling:** Keep: GitHub's fixed wording, and the action writes outside.

## B. How a turn ended

### B1. Verdict and question come from tool calls

- **Place:** `crates/server/src/engine/runner_api.rs`, `complete_run`;
  `crates/server/src/services/runs/turn.rs`, `turn_result`.
- **Today:** only the `record_verdict` and `ask_question` tool calls count; a
  question beats a verdict. The server reads nothing out of the closing
  message.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing: it is the agent's own statement.
- **Ruling:** Keep: a tool call.

### B2. Text markers from an old runner

- **Place:** `crates/server/src/engine/runner_api.rs`, `legacy_marker_run`
  and `record_marker_cutover`.
- **Today:** a question or verdict an old runner read from the closing text is
  honoured only for a run created before the `marker_cutover_at` setting.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing today; no such run is still going.
- **Ruling:** Keep, with a defect (F7): the code is dead after the cutover and
  should be removed.

### B3. A turn that recorded nothing

- **Place:** `crates/server/src/engine/runner_api.rs`, `complete_run` (`owed`,
  `silent`, `parked`).
- **Today:** a succeeded turn with no verdict and no question: if it changed
  nothing, said nothing and left no plan, it failed; otherwise it is parked
  with a pinned `waiting_note` and the task goes Blocked.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** every such turn waits for a person, also when its
  message plainly says "done" or asks a question.
- **Ruling:** Decision model, already planned (sub-task 3).

### B4. The model's reading of a closing message

- **Place:** `crates/server/src/decisions.rs`, `read_turn`,
  `TurnReading::asks` and `TurnReading::finished`;
  `crates/server/src/engine.rs`, `waiting_note`.
- **Today:** every succeeded turn with a closing message is read for `ending`
  (6 options) and `needs_person` (8 options: `nothing`, `a_warning`,
  `unverified`, `for_later` go on; `an_answer`, `an_overrule`, `a_secret`,
  `access` stop). A work turn recorded as done waits for a person when, at
  0.7 or more, the need is one that stops; else the ending is `could_not_do`;
  else the ending is `asking_a_person` and the need is not surely one that
  goes on. On a parked turn the reading only adds a sentence to the pinned
  note; `asks()` and `finished()` count only the needs that stop. The
  `ending` question is told the first paragraph of the agent's instructions,
  as what its turn is for, and whether the turn changed files or left a plan.
- **Wrong how often:** 2026-12-10, under the old question (five needs, the
  ending weighed first): about 21 turns read, 5 stopped: 1 rightly, 2 for
  something worth knowing but not worth stopping for, 2 wrongly. The question
  was changed for v0.1.4 so that a caveat has answers that do not stop.
- **A wrong answer costs:** a wrong stop costs a person a resume and the agent
  an empty turn, which on HUL-193 turned a caveat into a second
  interruption; a missed stop costs the next agent a turn built on a choice
  the person would have rejected.
- **Ruling:** Decision model, already planned (sub-task 3). A limit for that
  task: `approved` is never taken from the model (it opens a pull request and
  pushes), and no ending read by the model may publish; it may run the
  reminder again once, word the pin as the agent's question, or advance within
  the workflow.

### B5. The reminder for an owed result

- **Place:** `crates/runner/src/exec/turn.rs`, `may_remind` and
  `remind_if_owed`.
- **Today:** exit 0, no error, and the server's turn result lacks a verdict or
  question, or a commit title for a turn that changed files → one reminder
  pass of at most `TOOL_REMINDER_MINUTES` (10).
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** one short turn.
- **Ruling:** Keep: structured, and bounded at one.

### B6. Whether a verdict is a review

- **Place:** `crates/server/src/engine/runner_api.rs`, `complete_run`
  (`judged`).
- **Today:** `approved` or `changes_requested` count as a judgement only when
  there is earlier work under review (`run_under_review`) and the task is not
  onboarding a repository; otherwise the verdict is treated as work and the
  task advances.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a reviewer's verdict on a first turn is not stored
  as a review.
- **Ruling:** Keep: structural.

### B7. What a reviewer's verdict does

- **Place:** `crates/server/src/engine/runner_api.rs`, `record_review`, then
  `complete_run`.
- **Today:** the verdict is the tool call only (a missing one counts as
  `changes_requested`). It is posted to the pull request as a `review_pr` job.
  `approved` → the pull request is ensured, the split and repository choice
  are settled, and the task advances. Anything else → a comment, the
  `RequestChanges` transition and `hand_back_for_rework`.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing from reading: the agent said it.
- **Ruling:** Keep: a tool call, and `approved` writes outside.

### B8. Which message is the closing message

- **Place:** `crates/runner/src/exec/transcript.rs`, `Transcript::feed`,
  `keep`, `is_work_tool` and `final_text`.
- **Today:** the closing message is the longest message after the last tool
  call that did work; echoes of the prompt are dropped. A tool whose name
  `ends_with` `record_verdict`, `ask_question`, `name_commit` or `save_note`
  is a result tool, not work.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** the wrong message is shown and handed over; Lumi's
  answer is parsed from it (G2).
- **Ruling:** Keep: it only chooses what is shown; nothing is decided from it.

### B9. Whether a turn was planning

- **Place:** `crates/server/src/split_proposals/hold.rs`, `Turn::of_work`.
- **Today:** changed files → not planning; no `plan.md` → not planning;
  `plan.md` and no changes → planning. Only a planning turn may file a split.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a dropped split, said in a comment.
- **Ruling:** Keep: structural.

### B10. Onboarding and the repository choice

- **Place:** `crates/server/src/engine/onboarding.rs`, `finish_onboarding`;
  `crates/server/src/repo_choice.rs`, `settle_repository`.
- **Today:** no `record_repository` call or no onboarding note, or no chosen
  repository among the project's → a pinned note and the task goes Blocked.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a person is asked.
- **Ruling:** Keep: tool calls.

## C. What a person wrote

### C1. An answer to a split question

- **Place:** `crates/server/src/split_proposals/answer.rs`, `command`,
  `answer_split` and `read_split_answer`.
- **Today:** `accept_split` or `reject_split` (any case, quotes trimmed) are
  commands. Otherwise the model reads `accept`, `accept_with_change`, `reject`
  or `unclear` at 0.8: `accept` files the sub-tasks; `accept_with_change` and
  `reject` reject the split with the answer as the reason; unsure or no model →
  the answer stays a comment, and the person is told once.
- **Wrong how often:** not recorded: the reading is stored (`split_answer`)
  but with no keyword reading beside it.
- **A wrong answer costs:** a wrong `accept` files sub-tasks (each can be
  cancelled by hand; there is no un-accept).
- **Ruling:** Keep: it is already the decision model, built in HUL-151.

### C2. Where an answer sends a Blocked task

- **Place:** `crates/server/src/engine/gate.rs`, `resume_answered`.
- **Today:** decided by who pinned the note, not by the answer: pinned by an
  agent → an answer is required and the asking agent is owed the next turn;
  pinned by the server on a failed run → that agent runs again; anything else
  → the status starts afresh.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing from reading: the person pressed Answer.
- **Ruling:** Keep: a person's explicit action.

### C3. Every answer becomes a decision note

- **Place:** `crates/server/src/engine/gate.rs`, `resume_answered`, calling
  `crates/server/src/services/memories.rs`, `remember_answer`.
- **Today:** every answer to an agent's question is saved as a project note of
  kind `decision`.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** "ok", "see above" or a question back become lasting
  "decisions" that later turns are told to follow.
- **Ruling:** Decision model (M5): the note is saved only when the answer
  reads as a decision; with no model, today's rule.

### C4. A comment on a Blocked task

- **Place:** `crates/server/src/mentions.rs`, `human_comment`;
  `crates/server/src/api.rs`, `run_comments`.
- **Today:** a person's ordinary comment is never read. It is passed to the
  next run; on a Blocked task it is not an answer, and the task stays Blocked
  until someone uses Answer.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a task waits although its question was answered in
  a comment.
- **Ruling:** Decision model (M1).

### C5. Mentions

- **Place:** `crates/server/src/mentions.rs`, `mention_candidates`,
  `normalize` and `mention_agent`; `crates/server/src/engine/issues.rs`,
  `agent_for_name`; `crates/server/src/services/agents.rs`, `find_by_name`.
- **Today:** `@` and up to 3 words, longest first, compared lowercased without
  spaces; `lumi` is Lumi. A mention never unblocks a task, and starts an agent
  only when the status owes it a turn.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a mention that starts nobody says so in a note.
- **Ruling:** Keep: a name is matched, not read.

### C6. A change request in the app

- **Place:** `crates/server/src/pulls.rs`, `review_pull_request`.
- **Today:** a person's "Request changes" on Hulahoop's own screen moves a
  task in In review back to In progress with the note and line comments.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing: it is a button.
- **Ruling:** Keep: a person's action.

### C7. Which shared notes Lumi is given

- **Place:** `crates/server/src/lumi/notes/pick.rs`, `pick`; the search in
  `crates/server/src/services/memories/lumi.rs`, `shared_matching`.
- **Today:** with a decision model, one `noul` question per candidate (at
  most 30: the search's matches, then the notes changed last); the yes-answers
  at 0.8 are given, 8 at most. With no model, or when it errors, times out
  after 4 seconds or answers nothing, the notes search's first 8 matches.
- **Wrong how often:** not recorded beyond `notes.pick` on the Lumi job's
  payload.
- **A wrong answer costs:** a note missing from one answer, which
  `list_notes` still finds, or an unneeded note in the prompt.
- **Ruling:** Keep: it is the decision model, with the search as its
  fallback.

## D. Which agent goes next

### D1. Who reworks after a change request

- **Place:** `crates/server/src/engine/runner_api.rs`, `hand_back_for_rework`;
  `crates/server/src/services/issues/workflow.rs`, `clear_turn_served`.
- **Today:** everyone in the status is owed a turn again, in the document's
  order; the first in the queue reworks, whatever the review said.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** in a status with several agents, a turn spent by
  an agent the review did not address.
- **Ruling:** Decision model (M2).

### D2. The next agent in the queue

- **Place:** `crates/server/src/engine/issues.rs`, `next_turn_agent`;
  `crates/server/src/engine/next_agent.rs`, `turn_agent_id`.
- **Today:** the first name in `turn_queue` not yet served; `any` → the agent
  that has waited longest.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing: order and numbers.
- **Ruling:** Keep: the fixed order is what the workflow document means.

### D3. Where a status hands over

- **Place:** `crates/server/src/engine/runner_api.rs`, `advance_after_turn`;
  `crates/server/src/workflows.rs`, `workflow_handoff`.
- **Today:** someone still owed a turn → dispatch; otherwise the first `Next:`
  that leaves the status, else In review.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a task with two ways out always takes the first.
- **Ruling:** Keep: `Next:` reasons are free text, but no workflow in use has
  two exits that differ by meaning. Named as a candidate (M8), last in the
  order.

### D4. Caps, rounds and stalls

- **Place:** `crates/server/src/engine/issues.rs`, `dispatch_if_agent_owns`
  and `notice_rounds`; `crates/server/src/engine/runner_api.rs`,
  `block_if_stalled`.
- **Today:** a head already judged is not judged again by the same agent;
  `turns_used >= Turns:` → Blocked; a rounds notice when `turns_used` is
  `rounds * 2`; a next agent named but nothing started → Blocked with a note.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a person is asked.
- **Ruling:** Keep: numbers. The wording of each note is sub-task 4's.

### D5. Reading `WORKFLOWS.md`

- **Place:** `crates/core/src/workflow.rs`, `names_in`, `is_person`, `is_any`,
  `is_nobody` and `strip_reason`; `crates/core/src/workflow/first_turn.rs`,
  `in_users_line`.
- **Today:** `Users:` is split on `,` and `;`; the person words are `human`,
  `you`, `me`, `i`, `person`, `people`, `user`, `us`; the nobody words are
  `none`, `noone`, `no one`, `nobody`; `any…` is matched by prefix; a reason is
  cut at ` - `, ` — `, ` – `, ` (` or ` when `.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** the wrong owner for a status.
- **Ruling:** Keep, with a defect (F4): a document a person wrote must be read
  the same way every time, model or none; the defect is that `is_any` is a
  prefix match, so an agent named "Anya" reads as "any agent".

### D6. Parents, holds, ranking and capacity

- **Place:** `crates/server/src/parents/derive.rs`, `derive`;
  `crates/server/src/waits.rs`; `crates/server/src/rank.rs`;
  `crates/server/src/capacity.rs`.
- **Today:** a parent's status from its sub-tasks; holds; queue order;
  capacity. No text is read.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** nothing from reading: these are structure and
  numbers.
- **Ruling:** Keep: structure and numbers, no text.

## E. Pull requests

### E1. The merge gate

- **Place:** `crates/server/src/pulls.rs`, `review`, `latest_reviews`, `gate`,
  `ci_state` and `task_merge_block`.
- **Today:** GitHub's review `state` and check `conclusion` fields; a merge is
  refused on a draft, a conflict, changes requested, no approval (except on
  one's own pull request), failing or running checks. After a merge moves a
  base branch, the other open pull requests read as "checking" and Approve
  and Merge are refused with "Checking for conflicts with {base}…" until
  GitHub's `mergeable` answers again; `pulls/conflict_check.rs` asks at most
  five more times (3, 5, 10, 20, 30 s apart), and after that or 90 s the check
  reads as unconfirmed, which blocks nothing: GitHub refuses the merge if it
  must.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a merge refused or allowed wrongly.
- **Ruling:** Keep: structured fields, and it guards a merge.

### E2. Review comments on GitHub

- **Place:** `crates/server/src/pulls.rs`, `thread_comments` and
  `pull_request_feedback`; the run input in `crates/server/src/api.rs`.
- **Today:** every unresolved review comment (bots included) and every failing
  check is put in the next run's input. Nothing reads whether a comment asks
  for a change, and nothing on GitHub starts a rework: there is no webhook,
  and `watch_checks` is queued only when a person asks for it.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a change asked for on GitHub waits until a person
  hands the task back; remarks and bot noise cost the agent attention.
- **Ruling:** Decision model (M7), as new behaviour a person must agree to
  first.

### E3. The runner's check watch

- **Place:** `crates/runner/src/exec/github.rs`, `job_watch_checks` and
  `open_change_requests`; `failing_checks` in
  `crates/runner/src/exec/github/checks.rs`.
- **Today:** failing = `failure`, `cancelled`, `timed_out`,
  `action_required`, `startup_failure`, `stale`: the one list in
  `crates/core/src/checks.rs` (`FAILING_CONCLUSIONS`) that the server's merge
  gate (E1) reads too. It polls every 20 s for at most 45 minutes. A refused
  reviews request fails the job.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** "success" reported for a pull request with a
  failing check, or a failure reported for one that passed.
- **Ruling:** Keep: a structured field, and one list shared with the server
  (F5, fixed).

### E4. Whom to ask for a review again

- **Place:** `crates/server/src/pulls.rs`, `reviewers_to_ask_again`.
- **Today:** reviewers whose latest word is `CHANGES_REQUESTED` on an older
  commit; the author and `Bot` users are dropped.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a review request sent to the wrong person, or none.
- **Ruling:** Keep: GitHub's fields.

## F. Duplicates and repeats

### F-1. A proposed task with a title already proposed

- **Place:** `crates/server/src/mcp/proposal_tools.rs`, `propose`;
  `crates/server/src/services/task_proposals.rs`, `standing`.
- **Today:** the same title, compared with `lower()`, among the workspace's
  open and dismissed proposals. Existing tasks are not compared. Before one
  is filed, the agent is shown the 30 newest open proposals of the task's
  project and judges a repeat in other words itself.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a reworded duplicate is filed for a person to
  dismiss; a dismissed title is refused for good (F6).
- **Ruling:** Decision model (M4): the proposal is still filed, with "may
  repeat HUL-n" on it. The model never suppresses one.

### F-2. A repeat of a rejected split

- **Place:** `crates/server/src/split_proposals/repeat.rs`, `same_sub_tasks`
  and `same_split`.
- **Today:** titles equal after folding whitespace and case, plans equal after
  folding whitespace, and the same repositories and `after` links, position by
  position: a repeat of a rejected split becomes a question instead.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a reworded repeat is put before the person again.
- **Ruling:** Decision model (M3): its only effect is asking a person.

### F-3. Notes that say the same thing

- **Place:** `crates/server/src/services/memories.rs`, `MemoryService::save`;
  `crates/core/src/memory.rs`, `similarity`.
- **Today:** word overlap (Jaccard, 24 stop words) of `MEMORY_DEDUPE_MIN`
  (0.6) on the title, or on title and body → the note is updated in place or
  replaced (`replaced_by`); a live `decision` is never overwritten by another
  kind.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** two notes for one fact, or a note updated by an
  unrelated one.
- **Ruling:** Keep: replaced notes are kept and a person can edit them. Named
  as a candidate (M8).

## G. Lumi

### G1. Applying Lumi's proposal

Gone: Lumi acts through the person tools, so nothing applies a proposal.

### G2. Reading Lumi's answer

- **Place:** `crates/core/src/lumi_reply.rs`, `read_lumi_answer`;
  `crates/server/src/lumi/answer.rs`, `answer_body`.
- **Today:** the last JSON object with `reply` or `proposal`, unwrapped up to
  two levels, a cut-off one salvaged; otherwise the text as it is.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a proposal shown as plain text.
- **Ruling:** Keep: parsing, not judging.

### G3. The project Lumi files a task in

Gone: Lumi files a task with the person tool `create_task`.

### G4. Task keys in a Lumi request

- **Place:** `crates/server/src/lumi/named_tasks.rs`, `task_keys`.
- **Today:** words shaped like `AB-123` are looked up and added as context.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** context only.
- **Ruling:** Keep: a name is matched.

## H. Host guards and deletions (runner)

### H1. The memory guard

- **Place:** `crates/runner/src/shares.rs`, `memory_guard`;
  `crates/runner/src/exec/capacity.rs`, `guard_memory`;
  `crates/runner/src/exec/memory_stop.rs`.
- **Today:** numbers (512 MiB, a reserve, a 20 % stall share, 10 minutes
  paused): pause, resume, or stop the newest run. A stopped run beside others
  reports kind `memory_queued` and is queued again; the only run reports
  `memory_lone`, counts toward the run cap and goes to a person (after the
  one larger-memory try of `out_of_memory`).
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a run paused or stopped that could have gone on.
- **Ruling:** Keep: numbers, and the server decides from the stop kind
  (F3, fixed).

### H2. The disk guard and clean-up

- **Place:** `crates/runner/src/exec/capacity.rs`, `disk_guard`,
  `guard_disk` and `prune_workspace`; `crates/runner/src/reclaim.rs`,
  `sweep_orphans`; `crates/runner/src/exec/home.rs`, `prune_run_homes`.
- **Today:** numbers; it deletes ignored directories, never `.jj`, `.git`,
  `.hulahoop` or `.env*`.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a rebuild, or a run stopped for disk.
- **Ruling:** Keep: a deletion is never the model's.

### H3. Out-of-memory kills

- **Place:** `crates/runner/src/resources.rs`, `Meter::attach`.
- **Today:** the `oom_kill` count from the run's cgroup.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a wrong figure in the run's report.
- **Ruling:** Keep: a counter.

## I. Version control (runner)

### I1. Conflicts left by a turn

- **Place:** `crates/runner/src/vcs.rs`, `conflicted_paths`;
  `crates/runner/src/exec/turn.rs`, the end of a turn.
- **Today:** `jj resolve --list` failing with stderr containing `No
  conflicts` → none. Any other jj error fails the turn with jj's message;
  nothing is published and the work stays in its commit.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a turn failed over a transient jj error; its
  commit stays in the mirror for a person.
- **Ruling:** Keep.

### I2. Whether a turn changed anything

- **Place:** `crates/runner/src/exec/turn.rs`, the calls of
  `changed_paths`; `crates/runner/src/exec/turn/ending.rs`.
- **Today:** a jj error at the end of a turn fails the turn with jj's
  message; the working-copy commit is neither abandoned nor published. Before
  the reminder for a commit title an error only skips the reminder.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a turn failed over a transient jj error; its
  commit stays in the mirror for a person.
- **Ruling:** Keep.

### I3. Bases, ancestry and jobs

- **Place:** `crates/runner/src/vcs.rs`, `newest_base`, `is_ancestor` and
  `reuse_workspace`; `crates/runner/src/vcs/unfinished.rs`;
  `crates/runner/src/exec/jobs.rs`, `job_land` and `job_fetch`.
- **Today:** a revset's output empty or not, and exit statuses. No push or
  fetch stderr is read.
- **Wrong how often:** not recorded: nothing stores this reading.
- **A wrong answer costs:** a job reported as failed.
- **Ruling:** Keep: structured.

## J. Display and set-up only

Ruling **Keep** for all: nothing follows from a wrong reading beyond what a
person sees, or the input is a fixed format. Wrong how often: not recorded.

| Place | What it reads | Why nothing more follows |
|---|---|---|
| `crates/server/src/signin.rs` | The CLI's own prompts `Paste the code` and `enter code:` | It only decides whether the sign-in screen asks for a code. |
| `crates/server/src/decision.rs`, `short_name` | A model id's prefix (`jev`, `clef-flash`, `clef`) | Display name only; anything else is "the decision model". |
| `crates/core/src/transcript.rs`, `Parser` | Error entries in a transcript | Shown in the run log. |
| `crates/core/src/usage.rs` | Token and cost fields | Numbers for the cost screen. |
| `crates/server/src/checklists.rs`, `task_line` | `- [ ]` lines in the whole body, no "Done when" heading needed | A document format a person wrote. |
| `crates/server/src/branches.rs`, `default_name` | The task key and title | A branch name a person can change. |
| `crates/core/src/diff.rs`, `classify` | Paths in a diff | Flags are stored; nothing enforces them. |
| `crates/server/src/repo_choice.rs`, `crates/server/src/splits.rs` | Repository and task names | Names are matched, not read. |
| `crates/core/src/redact.rs` | Variable names with `KEY` or `TOKEN` | Hides values in logs; a miss shows a secret, never decides a step. |
| `crates/runner/src/tools.rs`, `parse_claude_mcp_list` | `Connected` on the `hulahoop:` line of `claude mcp list` | The harness's own fixed output; a miss stops the run before the agent starts, with the reason (A1 files it `runner`). |
| The runner's preflight and sandbox probes | Exit statuses | Structured. |
| `crates/cli/src/prerequisites/machine.rs` | `y` or `yes` | A person's own answer at a prompt. |
| `crates/server/src/services/skills.rs` | SQLite's `UNIQUE constraint failed` | The database's fixed wording, turned into "already exists". |

## K. Looked for and not found

So nobody has to look again, these do not exist on `main`:

- no parsing of a closing message by the server;
- no reviewer verdict read from text;
- no match on `rate limit`, `authentication_failed`, `429`, `is_error` or
  `stopReason` in the turn path (only Lumi's, A11);
- no webhook, and no GitHub event that starts a rework;
- no keyword match on a Lumi request;
- no regular expression in the runner, the core library or the CLI;
- no way for a person to change a run's `failure_category` or a decision's
  `used`.

## Tasks that follow

In this order. Already in HUL-177, with no new task: **sub-task 1** (A1 to A3,
every failure is read and acted on; done, see
[DECISIONS.md](DECISIONS.md#the-answers-and-their-remedies)), **sub-task 3**
(B3 and B4, how a turn ended and whether a person is needed), **sub-task 4**
(the wording of D4's notes, why a task is stuck).

New, for the decision model. Each one: a closed question, the 0.8 threshold,
today's rule when there is no model, one stored reading shown on the task, and
tests with and without a model.

| # | Title | The question and what follows | Bound and undo |
|---|---|---|---|
| M1 | A comment that answers a Blocked task's question resumes it | "Does this comment answer the pinned question?" `answers` / `does_not` / `unclear`. `answers` → the same path as Answer. Agent questions only, never a split (C1) or a failure note. | Once per comment; a person can stop the run. |
| M2 | After a change request, the agent the review addresses goes first | Options: the names in the status's queue, and `unclear`. A name → that agent goes first; the others stay owed. | Only in a status with two or more agents; one reading per hand-back. |
| M3 | A reworded repeat of a rejected split is caught | "Is this the split that was rejected?" `same` / `changed` / `unclear`, asked only when `same_split` says no. `same` → the existing question instead of a new proposal. | One reading per proposal; the person answers either way. |
| M4 | A proposed task that may repeat one says so | Options: up to 10 open proposals and open tasks nearest by title, and `none`. A match → the proposal is filed with "may repeat HUL-n". | Nothing suppressed; a person accepts or dismisses. |
| M5 | An answer is kept as a decision note only when it is one | "Does this answer settle something lasting?" `decision` / `not_a_decision` / `unclear`. `not_a_decision` → no note. | A person can add the note by hand. |
| M6 | A failed Lumi job is read like a failed run | The same question and answers as `read_failed_run` asks: `decision::failure_questions` and `FAILURES`; the runner's keyword line stays as the fallback. | A message only. |
| M7 | A change asked for on GitHub hands the task back | Needs a person's yes first: new behaviour. Per unresolved comment on the head: `asks_change` / `remark` / `unclear`. A `CHANGES_REQUESTED` review on the head, or an `asks_change` → In review to In progress and one rework. Needs something that looks at GitHub without a person; today nothing does. | Once per head commit; nothing is written to GitHub. |
| M8 | Candidates, not yet tasks | Which `Next:` to take when a status has several (D3); whether two notes are the same fact (F-3). File one only when a real case shows the fixed rule wrong. | — |

## Why a task is stuck (sub-task 4)

When a failed run is handed to a person (`hand_failure_to_person`, the one
place a failure note is pinned), the server asks the connected model three
choice questions in one request about the run's error, the last lines of its
setup log and of its output (`crates/server/src/stuck/`). The model cannot
write text, so it only chooses; the sentences are Hulahoop's.

| Question (decision kind) | Answers | What follows |
|---|---|---|
| `stuck_cause` | `conflict`, `setup`, `missing_program`, `auth`, `rate_limit`, `quota`, `wrong_model`, `out_of_memory`, `timeout`, `test_failure`, `network`, `disk_full`, `other` | The cause's fixed sentence is shown. |
| `stuck_line` | One key per line it was shown (`e`, `s01`…, `o01`…) and `none` | The chosen line is quoted verbatim. |
| `stuck_action` | `resume`, `sign_in_again`, `fix_setup`, `edit_task`, `wait` | The action's sentence is shown, only when it is at or above 0.8. |

- **Shown only.** A reading exists when the cause and the line are each at or
  above 0.8, the line is not `none` and was offered. It goes on top of the
  failure note, in the Inbox row (`Issue.stuckReason`) and in `read_run`'s
  `reason.reading`, and is kept in `run_readings`. Nothing in the engine reads
  it; the three decisions are never marked `used`.
- **No secret is sent.** Every line passes through the runner's redactor,
  built from every connector secret and personal token the server stores.
- **With no model,** or an unsure, failing or slow one, the note is today's.
- A run is read once; handing it over again reuses its reading.

## Defects found on the way

Fixed code, none of them for the model.

| # | Defect | Why it matters |
|---|---|---|
| F3 | The runner tells the server why a run stopped in sentences the server matches (`host_lost`, `persist_run_metrics`, `setup_output`): the lone-run memory stop is filed `runner`; the runner's "the server refused this run's report" never matches the server's `refused the runner's report`; a signal reads "the agent exited with None" (A5, A9, H1). | The kind of failure should be a field of the completion; a reworded sentence silently changes retries and the run cap. Fixed: the completion carries `stop_kind`, stored in `runs.stop_kind`, and `failures/kind.rs` decides from it. |
| F4 | `is_any` is a prefix match (D5). | An agent named "Anya" makes a status "any agent". |
| F5 | `stale` and `startup_failure` failed a check on the server and passed in the runner (E3). | Two answers for one pull request. Fixed: both read `FAILING_CONCLUSIONS` in `crates/core/src/checks.rs`. |
| F6 | A dismissed proposal refuses the same title for good (F-1). | A silent loss. |
| F7 | `legacy_marker_run` is dead after the cutover (B2). | Remove it. |
| F8 | `hulahoop-extensions`' `CONTRACT.md` still says Hulahoop reads its text markers. | Out of date; to be fixed in that repository. |

## Comparing the two readings of a failure

Both readings of a failure are stored in `decisions`. Run against the
server's database:

```sql
select marker, answer, count(*) from decisions where kind = 'failure' group by 1, 2
```

`marker` is Hulahoop's own reading when it has a certain one, else its
keyword category; `answer` is the model's. What each answer leads to is in
[DECISIONS.md](DECISIONS.md#the-answers-and-their-remedies), and what was done
is in `run_remedies`.
