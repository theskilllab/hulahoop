# What the decision model is asked, and what follows

The decision model is optional (see `docs/CONNECTORS.md` for connecting one). It
only reads: it answers a closed question with one of Hulahoop's answers and a
probability. What each answer leads to is fixed in code and listed here.

An answer counts only at or above 0.8 (`decision::THRESHOLD`) and only when it
is one of the listed answers. No model connected, an error, a timeout (10 s) or
an unsure answer all mean "no reading": Hulahoop does what it did without one,
nothing waits and nothing fails. Every question asked is kept in `decisions`,
with its answer, its probability, Hulahoop's own reading as `marker`, and
`used` when Hulahoop acted on the model's answer.

## Why a run failed (`failure`)

Asked about every run that fails, whichever way it failed, when a model is
connected (code: `crates/server/src/failures/`):

| Way | Read where |
| --- | --- |
| The runner reports it failed (also a turn that owed a result and gave none) | when the runner's report is completed |
| The repository's setup failed before the agent started | the same |
| The runner reports it timed out | the same |
| The runner stopped heartbeating and the server declared it dead | when the reaper ends it |
| The server could not finish it | read and stored only; what follows does not change |

A cancelled run is never read.

The model is shown what a person would read: the run's error (or "timed out" /
"it left no reason"), then the last 40 lines of the run's output, or, when the
agent left none, the last 60 lines of the run's `setup.log`. Every connector
secret and personal token the server stores is redacted from that text first,
as `[redacted]`, the same way as for the stuck reading; when the stored secrets
cannot be read, the model is not asked.

### Hulahoop's own reading comes first

Hulahoop reads some failures itself, with certainty, and acts on that reading
with no model connected. A model's answer never overrides it, but the model
is still asked, so the two can be compared.

| Own reading | When |
| --- | --- |
| `timeout` | the runner reports the run timed out |
| `auth` | the harness ended with its own expired-session error (`session_expired`) |
| `out_of_memory` | the runner's memory guard stopped the run (stop kind `memory_queued` or `memory_lone`), or the runner stopped a light run over its allowance (`over_allowance`) |
| `timeout` | the runner stopped a run that waited 240 minutes for build room (`room_wait`) |
| `setup` | the repository's setup command failed (stop kind `setup`) |

The category the cost screen shows is not a certain reading: it is stored as
the `marker` and never starts a remedy. It comes from the run's stop kind;
only a run with no kind of its own is read from the error's first line
(`provider` or `model` there gives `provider`).

### Why a run stopped

Every run that stops without succeeding carries a stop kind: the runner sends
it as `stop_kind` in its completion, and the server writes it for the endings
it declares itself. The server decides from the kind and never from the
error's wording, which is for people. A completion with no kind (an older
runner) or one this server does not know is an ordinary failure: it goes to a
person and counts. Code: `crates/server/src/failures/kind.rs`.

| Kind | Set by | Category | In the run cap | Sweep tries once more |
| --- | --- | --- | --- | --- |
| `host_lost` | the server: the runner stopped heartbeating | `runner` | no | yes |
| `tools_unreachable` | the runner: Hulahoop's tools did not answer | `runner` | no | yes |
| `memory_queued` | the runner: stopped for memory beside other runs | `runner` | no | yes |
| `memory_lone` | the runner: the only run, stopped for memory | `out_of_memory` | yes | no |
| `over_allowance` | the runner: a light run held more than its allowance without asking for build room | `out_of_memory` | yes | no |
| `room_wait` | the runner: the run waited 240 minutes for build room | `timeout` | yes | no |
| `report_refused` | the server or the runner: the report of the run's end was refused | `runner` | no | no |
| `server_error` | the server: it could not finish the run | `runner` | no | no |
| `setup` | the runner: the setup command failed and the agent did not start | `setup` | yes | no |
| `timeout` | the runner, or the server for a timed-out run with no kind | `timeout` | yes | no |
| `output_limit` | the runner, or the server for too many artifacts | `artifact_limit` | yes | no |
| `signal` | the runner: the harness was killed by a signal | `killed` | yes | no |
| `quit`, `conflicts`, `disk`, `runner_error`, none | the runner | `provider` or `other` | yes | no |

A run that succeeded, one a person cancelled, and the server's own "the agent
changed no files" failure carry no kind.

### The answers and their remedies

| Answer | Meaning | What Hulahoop does | Bound | When the bound is used up |
| --- | --- | --- | --- | --- |
| `auth` | a login, token or key was missing, expired or refused | runs the turn again now; a run claimed later starts with the current sign-in | 1 | Blocked: "Sign in again in Connectors, then resume." |
| `out_of_memory` | a process ran out of memory | queues the turn again with 1.5 times the larger of what the run used and what was predicted as its memory need; it starts when the host has that much. After `over_allowance` the next try gets no memory floor: it is told to call `ask_for_build_room` first | 1 | Blocked, with the runner's reason |
| `rate_limit` | the provider asked to slow down | runs the turn again after a wait: 2 minutes, then 10 | 2, shared with `network` | Blocked |
| `network` | a connection failed, or a provider answered 5xx or was overloaded | the same | 2, shared with `rate_limit` | Blocked |
| `setup` | the setup command or the checkout's preparation failed | never runs it again by itself: Blocked, with the setup output quoted. Also for a run declared dead, which the sweep would otherwise start again blindly | - | - |
| `conflict` | a merge, rebase or version-control conflict | the same | - | - |
| `task` | the task cannot be done as written | Blocked, the note saying "Read as: the task cannot be done as written" | - | - |
| `quota`, `wrong_model`, `killed`, `timeout`, `test_failure`, `other` | as named | as without a model | - | - |

"As without a model": a run the host cut short (stop kind `host_lost`,
`memory_queued` or `tools_unreachable`) is left to the sweep,
which starts it once more; any other failed run blocks its task with the
reason pinned.

`network`, `setup` and `task` were added to the categories because the remedies
above need them and none of the others says it.

### Bounds, turns and attempts

A run Hulahoop starts again is an ordinary queued run of the same agent on the
same turn, recorded in `run_remedies`. It spends no turn and is not counted
against the task's run cap. Bounds count along the chain of runs Hulahoop
started by itself, so a chain is at most four automatic runs; a run a person
starts (Resume, Run again) or the workflow dispatches starts a new chain. No
remedy starts when the task is not in a status agents work, when the run cap is
reached, or when the run cannot start; then Hulahoop does what it does without
a model.

### What the task shows, and how to stop it

The task gets one line tied to the failed run, for example:
"Ran again by itself: the sign-in had expired (Jev, 98%). Cancel the run to
stop it." The reader is "Hulahoop's own reading" or the model's short name and
probability. When a bound is used up, the note that blocks the task says how
many times Hulahoop ran the turn again. A person stops a remedy by cancelling
the queued run; nothing further starts.

A line that says when the run starts again (a rate limit, a passing fault)
and the queued run's wait reason ("Tries again at …") carry that moment as a
token, `{at:2026-12-21T14:32:00Z}`, never as a clock time: the app words it
in the clock of the device that shows it, so the stored line reads right in
any zone (code: `crates/server/src/moments.rs`).

## How a turn ended (`turn_ending`, `needs_person`)

Asked about every turn that succeeded with a closing message, in one request
with two questions (code: `crates/server/src/decision/turn.rs`). Both answers
are stored with `marker`, what the turn recorded itself: its verdict,
`question` when it filed one, `none` when it recorded nothing.

The `ending` question is also told what the server knows about the turn
(`TurnFacts`): the first paragraph of the agent's instructions, as what the
turn is for (`purpose_of`, cut to 400 characters; left out for a repository's
onboarding turn and when the instructions have no text), whether the turn
changed files or left a plan, and, when the task has no repository, that the
closing message is the turn's result. `needs_person` is told none of this.

`ending`, how the turn ended:

| Answer | Means |
| --- | --- |
| `done` | The agent says its own work is complete; a caveat does not change this. |
| `handing_over` | It did part and passes the rest to the next agent. |
| `asking_a_person` | It puts a question to a person and will not go on until it is answered. |
| `could_not_do` | It did not do the work this turn was for, or cannot go on. What the turn was for is what its instructions say: a turn whose work is a plan, a review or an answer is not this for writing no code or running nothing. Nor is work done with one part left out or passed on. |
| `approved` | It reviewed someone else's work and accepts it. |
| `changes_requested` | It reviewed someone else's work and wants it changed. |

`needs_person`, what the work must wait for a person for:

| Answer | Stops | Means |
| --- | --- | --- |
| `nothing` | no | It reports the work and asks for nothing. |
| `a_warning` | no | It warns of a risk or a limit and the work goes on. |
| `unverified` | no | It could not check or try something and reports it or passes it on. |
| `for_later` | no | Something only a person can look at or do later, which the work does not wait for. |
| `an_answer` | yes | A question or decision the agent cannot go on without. |
| `an_overrule` | yes | A choice the agent made and says the person may want to reject. |
| `a_secret` | yes | A key, password, token or sign-in the work cannot proceed without. |
| `access` | yes | A permission, an account or a system the work cannot proceed without. |

What follows acts only on a work turn recorded as `done` that would go on to
the next agent. It waits for a person instead when, weighed in this order at
0.7 or more (`decision::STOP_THRESHOLD`):

1. `needs_person` is one of the four that stop;
2. else `ending` is `could_not_do`;
3. else `ending` is `asking_a_person`, unless `needs_person` is one of the four
   that go on at 0.7 or more.

The decision that stopped the turn is the one marked `used`, and the pinned
note names the reason: "unable to go on …" or "having made a choice you may
want to overrule". A review, a filed question and a turn that recorded nothing
are read and stored only; on a turn that recorded nothing, a reading at 0.8 or
more is quoted as a suggestion in the note that asks a person to look (see
`docs/CONNECTORS.md`).

Retired answers: before v0.1.4, `needs_person` offered `nothing`, `a_decision`,
`a_secret`, `access` and `something_else`, with `a_secret` and `access` meaning
anything a person must supply rather than what the work cannot proceed
without. Rows stored then keep their answers as they are; `a_decision` and
`something_else` are never offered now and never stop a fresh reading, but a
task still blocked on such a stop keeps its words. Counts of `needs_person`
across the change are not comparable.

How the wording reads on real messages is tried by an ignored test that calls
a real model:

```sh
HULAHOOP_DECISION_LIVE_KEY=… cargo test -p hulahoop-server --test turn_wording_live -- --ignored --nocapture
```

## Which notes Lumi is given (`n1` … `n30`)

Asked once for each question to Lumi and each routine firing, when a decision
model is connected (code: `crates/server/src/lumi/notes/pick.rs`). The asker's
own private notes are always given (at most 12, newest change first); the
model picks only among the workspace's shared notes.

The candidates are at most 30 shared notes (`PICK_CANDIDATES`): live, not
private, scope `workspace`, `project`, `repository` or `person`, kind not
`onboarding`. The notes search's matches for the question come first, best
rank first, then the notes changed last. Each is one `noul` question, keyed
`n1`, `n2`, … in that order:

> A person asked an assistant the question in the text. Would this saved note
> change or inform a good answer? Note (`<kind>`): `<title>`. `<first line>`

where the first line is the body on one line, cut to 160 characters. The state
is the question, followed by `Looking at: …` when the person was looking at
something, cut to its first 4,000 characters; for an `@Lumi` mention it is the
comment's text, not the task's brief, and for a firing the routine's prompt.

A note is given when it reads `yes` at 0.8 or more (`decision::THRESHOLD`),
most probable first, 8 at most; the yes-answers past 8 are counted in
`left_out.shared`. A model that answers at least one question and says yes to
none gives no shared notes. The model has 4 seconds (`PICK_TIMEOUT`, or the
model's own timeout when that is shorter). An error, a timeout or no reading
for any question falls back to the search: its first 8 matches are given and
the rest counted. With no model connected, or no candidate, no request is made
and the search decides.

Giving a note writes nothing: no `use_count`, no `last_used_at`. The request
costs one call per question, about 3,500 input tokens at most. It is recorded
on the Lumi job's payload under `notes.pick` (`model`, `latency_ms`,
`cost_usd`, `error`), not in `decisions`, which needs a run.

Whether a real model answers 30 questions in one request is tried by an
ignored test:

```sh
HULAHOOP_DECISION_LIVE_KEY=… cargo test -p hulahoop-server --test lumi_notes_live -- --ignored --nocapture
```

If it does not hold, lower `PICK_CANDIDATES` in `crates/server/src/lumi/notes.rs`.
