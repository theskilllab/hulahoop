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
| Blocked | person | the agent asked a question; answer it and the task resumes |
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
agents need them.

What a run leaves behind: a workspace of the repository at the current base, a
transcript in `agent.jsonl`, the diff, the token count, and a pull request. A task
reaches Done when that pull request merges, or when a person moves it there
through a `Next:` the document declares. Ten minutes after a run ends, its
events leave the database for `events.jsonl.gz` in the run's folder and its
`agent.jsonl` is compressed to `agent.jsonl.gz`; opening the run reads them
from there.

What the loop keeps from its original design: the house
rules (`just fmt-check`, `just lint`) checked at the same revision as the suite,
the pull-request check gate, and the transcripts. What it dropped: the separate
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
reads next time. Due date and assignee are for people: an agent becomes the
assignee when it starts a turn, and neither field decides who works.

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
