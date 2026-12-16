# The workflow

A task moves through six statuses. Which agent works in which status, and
where a task may go next, is written in one document per workspace,
`WORKFLOWS.md`, edited on the Workflow screen.

## Statuses and the document

Six statuses, and nothing else:

| status | owner | what happens |
| --- | --- | --- |
| Backlog | person | ideas you have not committed to. Nothing is dispatched |
| To do | agent | entering this column **is** the dispatch: an agent starts |
| In progress | agent | the agent works, opens a pull request, and hands over |
| Blocked | person | the agent asked a question; answer it and the task resumes, or answer without a turn, which keeps the answer on the task and sends the task where the agent's finished turn would have. An answer that mentions an agent the status the task returns to names (`@Architect`) gives that agent the next turn, and the agent that asked follows. A turn recorded as done that the decision model read as unable to go on without you, or as having made a choice you may want to overrule, also waits here: send the agent an answer to give it another turn, or continue to send the task on. A plain comment on a Blocked task starts nothing, and the comment box says so; where Resume is offered, **Comment and resume** sends the comment and resumes the task, so the agent that starts reads it |
| In review | person | the pull request is open and its checks have run |
| Done | person | the pull request merged |

The workflow is a document. `WORKFLOWS.md` in the workspace, one `## Status`
heading per column, and two kinds of line under each:

```markdown
## To do

Users: @TestAuthor
Next: In progress - when the tests are written
Next: Blocked - when a decision is needed, and the agent cannot make it

Ready for the team. Anything here is body text.
```

`Users` is the only line about people: `human` (or `you`) for a column a person
works, an agent's name for a column an agent works, `any` for the agent whose last
run is oldest, and a mix when both may act. One line, comma separated, `@`
optional. A column with no `Users` line belongs to a person, so a half-written
document never dispatches an agent nobody named. A blocked column and a finished
one start nothing whatever they name: the first waits for a person, and the second
is over.

Each `Next:` is one move and its reason, written `Next: <status> - <when>`. The
reason may contain commas; only the part before the dash is a status. A column may
have as many moves as the team needs, including back to itself, and a column with
no `Next:` is final. The parser refuses a document that names an unknown status,
omits a column, or leaves a `Next` pointing nowhere, because a board that silently
drops a column lies about where work can go.

A repository's onboarding task is filed by its first fetch that finds files on
the base. An empty repository (its base has no files yet) has nothing to read:
its tasks start without waiting, and the fetch after the first files land files
the onboarding task, from when the repository's other tasks wait for it.

A repository's onboarding run borrows the harness, model and login of the agent
the document names first: the first turn of the first status that names an agent.
When that turn says `any`, it is the longest-waiting of the agents the document
names, never one it leaves out. The run carries the onboarding instructions only,
not that agent's own, and the task says whose model it borrowed. When the document
names no agent, or names one first that no agent answers to, the onboarding task
stops for a person with a note saying why.

An agent is its own knowledge: an instructions text, its `AGENTS.md`, and the
skills attached to it. Skills are workspace knowledge — a convention, a checklist,
a house rule with the story behind it — written once and carried by whichever
agents need them. The first paragraph of the instructions is what a connected
decision model is told the agent's turn is for, so it should say what the agent
produces.

What a run leaves behind: a workspace of the repository at the current base, a
transcript in `agent.jsonl`, the diff, the token count, and a pull request. A task
reaches Done when that pull request merges, or when a person moves it there
through a `Next:` the document declares. Ten minutes after a run ends, its
events leave the database for `events.jsonl.gz` in the run's folder and its
`agent.jsonl` is compressed to `agent.jsonl.gz`; opening the run reads them
from there.

What the loop keeps from its original design: the house
rules (a turn that changed files runs the repository's whole suite and the
checks its own instructions declare), the pull-request check gate, and the transcripts. What it dropped: the separate
Test Author, frozen test files, replays, the diff-hash approval, and the per-project
agent bindings — a run says what it did by what it left behind, so nothing has to
record what kind of turn it was.

Acceptance criteria went the same way: a task is its title and body, and
migration 0022 folded every existing criterion into its task's body as a
`## Acceptance criteria` checklist. What a turn reads instead is the task, the
files attached to it, and what people and Lumi said since the previous turn
started. A comment can mention `@Agent` or `@Lumi`; an agent mention never goes
around `WORKFLOWS.md` — it starts a turn only when the current status already
owes that agent one and nothing is in flight, and otherwise it is a note the agent
reads next time. On a Blocked task a comment's mention starts nothing: a task can
be blocked for reasons a comment must not override, and the comment box says so
before the comment is sent. Where the plain Resume is offered (not on an agent's
question, a turn a reading stopped, or a parent waiting on its sub-tasks) the box
also offers **Comment and resume**: the comment is stored, then the task does
what Resume does, so the agent Resume starts (after a failed run, the agent that
failed) reads the comment in its input. When the resume cannot start, the
comment is kept and a note on the task says why. A mention in a person's
**answer** to an agent's question is different: it names who continues. The
first agent it mentions that the status the task returns to names takes the
next turn, and the agent that asked follows in the document's order; both are
handed the question and the answer. An answer that mentions only the agent that
asked, or no agent, resumes the asker. An agent the status does not name gets a
note saying it has no turn there, and the asker resumes. An agent named that has
already judged the task's current work does not run again; the asker continues.
The order an answer sets lasts one round: a request for changes starts the
status from its first agent again. Answers the server words itself (a tool
folder's paths, a split it filed) are not read for mentions. Due date and assignee are for people: an agent becomes the
assignee when it starts a turn, and neither field decides who works.

**Answer without a turn** is for a question whose answer leaves the agent that
asked nothing to do. The answer is kept on the task, the asker's turn counts as
taken and it gets no run, and the task goes where that turn, had it finished,
would have sent it: to the next agent the status still owes a turn, or on to the
status the document hands over to. A server comment says the asker did not run.
The next run built reads the question and the answer as `blocked_answer`, then
the question is unpinned. Mentions in such an answer are kept on the comment and
start nobody. It is offered only on an agent's question, and refused on a
server's note, on a question that proposes a split (accept or reject the split),
on a task whose repository is still to choose, on a parent waiting on its
sub-tasks and on a task that sets up a repository.

## How a status runs its team

A status names its team on one line, and the order is the order of turns:

```markdown
## To do

Users: @Architect, @Test Author
Next: In progress - the plan and the criteria are agreed.
```

`@Architect` works first. When its run succeeds, `@Test Author` picks the same
status up with the plan in its prompt; the task only moves when nobody is owed a
turn. A move that stays inside the status ("the reviewer asks for changes")
restarts the queue, and the agents share context through comments on the task.

An agent whose turn cannot go on because an earlier agent's output is out of
date (the plan, the tests) ends its turn with `return_task`, naming that agent
and the reason. Only an agent before it in the status's `Users:` order can be
named; the task never leaves the status. When the turn ends the earlier agent is
owed a turn again and starts with the reason in its input; the returner runs
again after it. Agents between the two that already had their turn are not run
again, and every turn still counts toward `Turns:`. The same agent returns the
task to the same agent once per stay in a status: the second time the task goes
to `Blocked` with the returner's reason as its question and a comment saying
why. A person answers it as any question; naming the earlier agent in the answer
(`@Architect`) gives that agent the turn, otherwise the returner goes on. A
decision only a person can make is a question from the start, not a return.

`Turns:` fences a status that keeps passing the topic around. It lives in the same
document, defaults to six, may be overridden per section, and reaching it moves
the task to `Blocked` with a comment naming who kept handing back.

`Rounds:` is the earlier warning. One round is two turns between a pair of agents;
when a status has passed that many, the server comments on the task, naming both
agents and the count, and the task keeps going. It defaults to two and follows the
same rules as `Turns:`.

```markdown
# Workflows

Turns: 6
Rounds: 2
```

Nothing else is needed: no handoff marker, no assignment screen. Edit the
document and the execution changes with it.

## A parent's status

A task with sub-tasks is a parent. It never runs (except the planning turn
`plan_again` starts), and nobody sets its status: the server works it out from
its sub-tasks and stores it after every change that can alter it (a sub-task
moved, its run claimed by a runner, a sub-task added, linked, detached or
cancelled, a split accepted) and once at every start. Cancelled sub-tasks are
left out. A sub-task is *finished* when it is Done, and has *started* when a
runner claimed one of its runs or its status is In progress, In review,
Blocked or Done. "Every" counts the sub-tasks that are not finished. The first
rule that fits:

| The sub-tasks | The parent |
| --- | --- |
| None left once the cancelled are put aside | stays where it is |
| Every one finished | **Done** (with `merged_at`, as a merge) |
| Every unfinished one Blocked | **Blocked** |
| Every unfinished one In review | **In review** |
| At least one has started | **In progress** |
| At least one in To do | **To do** |
| All in Backlog | **Backlog** |

So three Done and one In review is In review, one In review and one running is
In progress, and some Done with the rest in Backlog is In progress. A parent
with a blocked sub-task carries a red marker naming it, on its card and in its
panel, whatever its own status, Blocked included.

A parent whose Blocked is derived waits on its sub-tasks: its panel names each
blocked sub-task, with a link to it, and offers no Resume; it is not listed in
the Inbox, where its blocked sub-tasks already are. Resume or an answer sent
for it is refused, saying its status follows from its sub-tasks, and changes
nothing.

A parent blocked on its own account (an open split, its planning turn's
question, a failed planning run, the turn cap) keeps that block until it is
answered; its Blocked remembers the status it left, where a derived Blocked
remembers none and is not resumed by an answer on the parent. A parent a
person cancelled stays cancelled.

Moving a parent by hand moves its sub-tasks, through every way in (the board,
the list, the panel, the Inbox, `move_task` and Lumi):

- **To do** moves every sub-task in Backlog to To do, in order; the usual holds
  still start them one after another. The pieces of a sub-task's accepted split
  sit in its place and take the status it returns to, so the same holds run them
  before the sub-tasks after it.
- **Backlog** returns every sub-task in To do that no runner took, cancelling
  its queued run, and leaves the others where they are, so the parent may stay
  In progress, and the person is told so.
- **In progress, In review, Blocked or Done** are refused: they follow from the
  sub-tasks. A Done parent is reopened through a sub-task, and Cancel takes its
  unstarted sub-tasks with it, as before.

## Which queued run goes first

> Queued runs stand in one line: by piece of work (earliest milestone date,
> then priority, then when the piece entered the line), and inside a piece by
> the sub-task furthest along, then the earliest. Runs are tried in that
> order; once one waits for room, only light turns start past it.

A **piece of work** is a parent with its sub-tasks, or a task with no parent.
Sub-tasks are one level deep, so every task belongs to exactly one piece.

**The order of pieces**: the earliest milestone date, a piece without one last;
then the priority (urgent, high, medium, low); then when the piece entered the
line. A sub-task takes all three from its parent: its own priority and
milestone do not move the queue, as reading them would split the piece. The
place in the line (`issues.line_entered_at`, see
[DATA-MODEL.md](DATA-MODEL.md)) is written by the piece's first run and kept
through every later turn, through Blocked and an answer, and through a review
that sends the work back. A task's next agent therefore stands where the task
stood, ahead of pieces that entered later, however long ago their runs were
queued. Moving the task (or the parent) to Backlog takes it out of the line:
next time it enters at the back.

**Inside a piece**: the task closest to done (In review, then In progress,
then To do), then the sub-task's position under the parent, a parent's own
run before its sub-tasks, then the run queued first.

**The hold.** The runs are tried in that order. The first run refused for room
holds the line at once, whatever its age: every later run that is not light
waits "Behind KEY". So the first piece gets every opening it can use, and a
later piece gets a heavy opening only when no run ahead of it waits for room.
A run that needs more than the runner has when idle holds the line too: the
runner drains, and once it is idle it takes that run whatever its need. A
piece with nothing queued (it waits for a person, CI or a merge) holds nothing
back; neither does a run whose task has a run going, nor a run held until
later.

When the waiting run waits for memory, a **light turn**, one predicted from the
same history to need 1 GB or less, may still start beside it, if it fits what
is spare now. No more light turns run at once than
`(the runner's memory when idle - the waiting run's need) / 1 GB`, worked out
at every claim, so the waiting run's room is there once the heavy runs end. A
light turn stopped by that limit says "The room left is kept for KEY". Nothing
passes a run that waits for disk or cores: a light turn takes disk too, and
disk does not come back when a run ends.

The parent's priority and date are the dials for a family: raise them to have
the family finished before other work, lower them to let it yield. A change
takes effect on runs already queued, at the next ranking.

**No ageing.** A run does not jump the line for having waited long. Inside a
priority the line is first come, first served, so nothing there starves. A
lower priority waits for a heavy opening only while a higher one has a heavy
run waiting; its light turns still run.

The runner orders its live runs by the milestone date, the priority, the
piece's place in the line, then the tier and whether the family is underway;
when the host is short, the run last in the line gives way first.
