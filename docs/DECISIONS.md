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
agent left none, the last 60 lines of the run's `setup.log`.

### Hulahoop's own reading comes first

Hulahoop reads some failures itself, with certainty, and acts on that reading
with no model connected. A model's answer never overrides it, but the model
is still asked, so the two can be compared.

| Own reading | When |
| --- | --- |
| `timeout` | the runner reports the run timed out |
| `auth` | the harness ended with its own expired-session error (`session_expired`) |
| `out_of_memory` | the runner's memory guard stopped the run (its error opens with "the host ran out of memory" or "this run was stopped because the host ran out of memory") |
| `setup` | the repository's setup command failed (the error opens with "The repository's setup command") |

A keyword match on the error (the category the cost screen shows) is not a
certain reading: it is stored as the `marker` and never starts a remedy.

### The answers and their remedies

| Answer | Meaning | What Hulahoop does | Bound | When the bound is used up |
| --- | --- | --- | --- | --- |
| `auth` | a login, token or key was missing, expired or refused | runs the turn again now; a run claimed later starts with the current sign-in | 1 | Blocked: "Sign in again in Connectors, then resume." |
| `out_of_memory` | a process ran out of memory | queues the turn again with 1.5 times the larger of what the run used and what was predicted as its memory need; it starts when the host has that much | 1 | Blocked, with the runner's reason |
| `rate_limit` | the provider asked to slow down | runs the turn again after a wait: 2 minutes, then 10 | 2, shared with `network` | Blocked |
| `network` | a connection failed, or a provider answered 5xx or was overloaded | the same | 2, shared with `rate_limit` | Blocked |
| `setup` | the setup command or the checkout's preparation failed | never runs it again by itself: Blocked, with the setup output quoted. Also for a run declared dead, which the sweep would otherwise start again blindly | - | - |
| `conflict` | a merge, rebase or version-control conflict | the same | - | - |
| `task` | the task cannot be done as written | Blocked, the note saying "Read as: the task cannot be done as written" | - | - |
| `quota`, `wrong_model`, `killed`, `timeout`, `test_failure`, `other` | as named | as without a model | - | - |

"As without a model": a run the host cut short (lost heartbeat, the memory
guard's stop of one run among others, unreachable tools) is left to the sweep,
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

## How a turn ended (`turn_ending`, `needs_person`)

Asked when a turn recorded no verdict or question. The reading is only a
suggestion quoted in the note that asks a person to look (see
`docs/CONNECTORS.md`).
