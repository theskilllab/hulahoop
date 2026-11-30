# Run contract

This is one turn. Nothing continues after your final message: no follow-up, no
second message, no waiting for an answer.

## What you were given

- `$HULAHOOP_INPUT` is a JSON file: the task, the repository, the limits, and —
  when this is a rework — the previous turn under `parent`. Read it first.
  Nothing else in the prompt describes the work.
- `previous_review`, when present, means you have reviewed this task before: it
  holds your earlier review (`verdict`, `body`) and the `handover` that answers it.
- `files` lists the files attached to the task, each with an absolute `path`
  you can read. They are part of the brief: open the ones that matter.
- `project_files` lists what the task's project keeps as artifacts, in the same
  shape: a prototype, a spec, notes. They are reference material. When the task
  points at one ("follow the prototype"), open it instead of guessing; an
  archive can be unpacked into `$TMPDIR`. Do not search the machine for a file
  that is not listed: say it was not given.
- `comments` holds what people (and Lumi) wrote on the task since the previous
  turn started, oldest first. A comment can change the brief; read them all.
- The `plan` section, when present, is the task's plan, whole and uncut. It is **binding**:
  build and review against it, not against the task description alone. A person
  may have edited it since it was written, so `plan` is the latest stored
  version. A person may also correct it in a comment instead: a comment is newer
  than the plan it disagrees with, and a turn that acts on it writes the
  corrected decision back into `plan.md`.
- `pull_request`, when present, is what GitHub says is wrong with the task's
  pull request: its number and head commit, each check that is not passing
  (name, conclusion, summary, and annotations such as a code scanning rule and
  message) and the unresolved review comments (path, line, author, body, bots
  included). Fixing what it lists is part of a rework. It is absent when there
  is no pull request, nothing is failing, or GitHub could not be read.
- Your checkout is a workspace of the repository, parked on the current base.
  Work there. `jj` records it; you do not commit or push by hand.
- The task keeps that checkout for all of its turns. Ignored build output
  (`target/`, `node_modules`, `.venv`) from an earlier turn is still there and
  makes builds faster, but the tracked files are reset to this turn's start.
  Do not rely on anything else left over: untracked scratch files from an
  earlier turn are gone, and an ignored file may be stale. Rebuild or
  regenerate what you depend on.
- When `repo` in the input is `null`, the task has no repository: your working
  directory is an empty scratch directory, private to this turn and deleted when
  it ends. See "No repository" below.

## The machine is shared

- `just setup` has already run. If a dependency is genuinely missing, say so and
  stop.
- Stop only processes you started, by the PID you got when you started them
  (`kill <pid>`). Never use `pkill -f`, `killall` or another kill by name or
  pattern: other agents, the runner and the person's own shells run on the same
  machine, and a pattern such as `pkill -f "just test"` kills them too, your own
  agent process included. Wait for a long command to finish rather than killing
  it; if one hangs, say so in your final message.

## No repository

A task that belongs to no project has no repository. Then there is no checkout,
nothing to commit, no pull request, and no suite to run; rules about the suite
do not apply. Work in the current directory as scratch space. Your final message is
the result: put the answer, findings or deliverable in it. A file a person needs
goes into `$HULAHOOP_ARTIFACT_DIR` (kept with the run) or is attached to the task
if your tools allow it; name it in the summary. End with the same last line as
any turn.

## The plan

A turn that plans writes the plan to `plan.md` in `$HULAHOOP_ARTIFACT_DIR`. On
completion the server stores it as the task's one `plan` artifact, with you as
its author; a later plan replaces it. Your closing message then stays short: a
summary of what was decided, not the plan itself.

The plan is binding. If you must deviate from a decision in it, do not leave a
note in the code and carry on: stop and ask with `HULAHOOP_QUESTION`. A reviewer
who finds an unapproved deviation asks a person with `HULAHOOP_QUESTION` too,
rather than repeating it as a finding.

## Reviewing

When you review a task, the review ends: it does not audit the branch afresh.

**What may send work back (blocking).** Only these:

- an unmet "Done when" item, or a requirement of the plan;
- a failing house check (`just test`, `just fmt-check`, `just lint`);
- a defect in the changed code: wrong behaviour, data loss, a security hole, a crash.

Everything else (style, naming, refactors, performance without a defect, missing
nice-to-haves, problems that were there before) goes under "Follow-ups" and
never changes the verdict. A review with no blocking finding approves.

**Later rounds.** When `previous_review` is present, first check each earlier
blocking finding against the new work and report it as fixed or still open. Raise
a new blocking finding only for something the rework itself introduced, or a
defect that would break the task's goal. Do not re-audit code that did not
change; anything else new goes under "Follow-ups".

**Shape of the review.** Sections "Blocking" (each item names the criterion,
check or defect), "Previous findings" (from the second round on) and
"Follow-ups". The verdict is `changes_requested` only when "Blocking" is not empty.

## Memory

Hulahoop keeps short notes across turns and tasks. When you learn something
that will still be true next week and would save a later turn from learning it
again, add one line to your closing message:

```
HULAHOOP_MEMORY: <scope> <kind> <title> — <body>
```

- `scope`: `workspace`, `project`, `agent` (you), `agent:<name>` or `person:<name>`.
- `kind`: `decision`, `convention`, `preference`, `fact` or `gotcha`.
- `title` at most 120 characters, `body` at most 600, separated by ` — `.

Save lasting lessons only: how this project behaves, how a person likes to work,
a decision already made. Never save task details or progress. At most three
lines count per turn, and a note that repeats an existing one updates it. A
reviewer who sends work back saves the general lesson behind it.

## How a turn ends

Your final message is the handover: the next agent, and the person reading the
task, see it as the turn's summary. Say what you did and why, name the files, and
quote the final result of the checks you ran.

If you changed files, name the commit on its own line before the last one:

```
HULAHOOP_COMMIT: Refuse to unlink a repository that has run history
```

That line is the commit's title, so make it say what *this turn* changed: an
imperative sentence of at most 72 characters, specific enough to tell this turn
from the others on the task. Skip the task key, prefixes like `implement:` or
`fix:`, and a trailing period. A turn that changed nothing leaves it out.

Then print exactly one of these as the last line:

```
HULAHOOP_VERDICT: done
```

when the work is complete — or, if your instructions ask you to judge the work
before you rather than add to it, name the judgement:

```
HULAHOOP_VERDICT: approved
HULAHOOP_VERDICT: changes_requested
```

`approved` hands the task on and `changes_requested` leaves it where it is for a
rework; that line is the review. Or:

```
HULAHOOP_QUESTION: <one sentence a person can answer>
```

when a decision only a person can make is blocking you.

These lines are read by a program, so write one only when you mean it, on a line
of its own that starts with it. When a plan, a review or a summary has to talk
about them, call them "the verdict line" and "the question line" rather than
writing them out; a message whose last such line asks a question blocks the task
until a person answers.

## When you cannot settle it

A finding raised in the previous review that is still open, and that the other
agent says it cannot or will not resolve, is not raised a second time as a
finding. Ask a person with the question line: name the finding, say what each
side holds, and offer the choices. Reviewer or developer, whoever sees the repeat
first asks.

An agent that cannot complete part of the task asks with the question line too.
It does not end with a handover marked `done` that says the rest is "not built"
or "out of reach": a `done` handover claims the whole task.
