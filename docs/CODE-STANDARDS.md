# Code standards

The rules in [AGENTS.md](../AGENTS.md), each with its reason and an example.
`AGENTS.md` is what an agent is given on every run, so it is kept short. This
page is the longer form, for a person deciding whether a rule still makes
sense.

One aim sits behind all of them: **a person can read the code and audit it.**
Hulahoop's code is mostly written by agents. That makes it cheap to write and
easy to let sprawl, and a codebase nobody can read cannot be audited.

## Where the code stands

These rules describe the target. Measured on `main` on 2026-12-01:

| | |
| --- | --- |
| `crates/runner/src/exec.rs` | 374 lines; it was 8,532 before its tests and subjects moved out |
| `crates/server/src/engine.rs` | 678 lines; it was 7,529 |
| SQL call sites in the server | about 750, across 20 files |
| `apps/desktop/src/styles.css` | 5,124 lines |
| `crates/server/src/services/` | two services so far: `CommentService`, `MilestoneService` |

So the rules bind new and edited code now. Existing code moves over in this
order, one small change at a time:

1. Tests move out of the large source files.
2. The large files are split into modules.
3. Services are introduced, one domain at a time, and the SQL moves into them.
4. SeaORM replaces hand-written queries inside a service, where it fits.
5. The frontend's shared styles and components are separated from its screens.
   This does not depend on the steps above.

## Changes

### One purpose per change

A change that moves code must be reviewable as "nothing changed". That is only
possible when it contains nothing else. A reviewer can check a 3,000-line move
in minutes if every line is a move, and cannot check a 300-line move that hides
one changed condition.

- Moving, renaming and splitting: no behaviour change, and the tests pass
  unedited apart from their own location.
- New behaviour: touches only what it needs, and moves nothing.

### File size

Aim for a source file under 300 lines, and never take one past 500, tests not
counted. The numbers are a signal, not a goal: a file past them is usually
doing several jobs. New code that would push a file past 500 goes in a new
module. Files already past it are exceptions until they are split, and they
should not grow. `just lint` checks this for Rust, counting every line that is
neither blank nor a comment, outside test modules; the files already past 500
are listed in `crates/source-check/known.txt` with a number that may only go
down.

The range is deliberate. Rust is tall: a struct with its doc comments, an
`impl`, an error type and a query with its bindings use lines quickly, and a
hard limit of 300 would push authors to split a file by line count. Five small
files that share one idea are harder to read than one file of 450 lines. So
split by subject, and let the number tell you when to look.

This rule is checked by the reviewer, not by CI.

### Function length

A function stays under 100 lines. This matters more to a reader than file
size: a long file of short functions can be read one piece at a time, and a
function of 300 lines cannot. Clippy's `too_many_lines` check enforces it in
`just lint`. The functions that were already longer when the rule arrived are
marked as expected, one by one, and the mark comes off when each is split.

## Backend

### Database access lives in services

All SQL belongs in `crates/server/src/services/`, one module per domain.
Everything else calls a service.

Why: today a question such as "what can change a task's status?" means
searching 20 files. With services there is one place to read, one place to
check that a query is scoped to the caller's workspace, and one place to change
when the schema does.

Each domain has two pieces:

| Piece | Example | What it is |
| --- | --- | --- |
| Entity | `Milestone` | The row, as plain data. Its methods need no database. |
| Service | `MilestoneService` | Holds the database. Every read and write of the entity. |

```rust
let milestone = MilestoneService::new(&db).get(id).await?;   // needs the database: the service
let status = issue.status_enum();                             // needs only the row: the entity
```

The split is what makes the move to SeaORM cheap. The row becomes the
generated SeaORM model in `hulahoop-entity`, converted to the server's type
inside the service, and the bodies of the service's methods change from SQL to
SeaORM calls; nothing that calls the service changes. The service is also the one
place that can later carry who is asking, so access to a workspace is checked
once and not in every resolver.

`services/milestones.rs` is the reference. A new service follows its shape:

- **A struct that holds the database,** named for its entity in the singular:
  `MilestoneService`, `CommentService`. Callers make one where they need it.
- **Methods named for what they do in the domain:** `create`, not
  `insert_milestone`. The service's name already says what it is about.
- **`find` and `get`.** `find` returns `None` when the row is missing; `get`
  returns an error. A caller picks the one that matches what a missing row
  means to it.
- **The rules live with the write.** "A milestone is open or closed" is
  checked in `update`, so every caller gets it.
- **Nothing about the caller.** A method takes plain arguments and returns
  entities or plain values. It does not know whether GraphQL or MCP called it.
- **Inside a caller's transaction,** an associated function takes the
  connection: `CommentService::add_in(connection, new)`. With SeaORM a
  transaction and a connection share one trait, and this special case goes.
- **Its tests sit beside it,** in `services/milestones/tests/`, and use a
  database of their own.

A write that touches another domain's table belongs to that domain's service.
Putting a task under a milestone changes the task, so it will live in the task
service and call `MilestoneService::get` for its check.

### GraphQL

`gql.rs` holds every query and every mutation in two types. It will be split
by entity, with queries and mutations in separate files, and the types merged
into the schema:

```
crates/server/src/gql/
    milestones/
        query.rs       # MilestoneQuery
        mutation.rs    # MilestoneMutation
    tasks/
        query.rs
        mutation.rs
```

A resolver checks who is asking, calls a service, and shapes the answer. It
contains no SQL and no business rule.

### Person tools follow the app

Lumi, and anyone working from their own Claude or Pi session, acts on
Hulahoop only through the MCP person tools. An action the app has and the
tools lack is an action they cannot take, and they fall behind the app without
anyone noticing. So a change that lets a person do or read something new in
the app adds its person tool in the same change: a row in the tool table, a
handler under `crates/server/src/mcp/`, a section in `docs/MCP.md` and a test.

The tool calls the same service or engine method as the GraphQL resolver, so
it refuses what the app refuses and leaves the same record. When the logic is
written inside a resolver, it moves into the engine or a service first and
both callers use it: `Engine::abandon_issue_as` serves the Abandon button and
`abandon_task`.

### Queries use SeaORM

Areas move from sqlx to SeaORM one at a time, and both run on one pool until
the move ends. A query a change adds is written with SeaORM over the generated
entities; a statement stays raw only where SeaORM cannot express it, with a
line saying why. [DATABASE.md](DATABASE.md) has the rules, the transaction
rule and the list of what stays on sqlx.

### Migrations

A new change is a SeaORM migration in `crates/migration/src`, written in its
DSL, with raw SQL only where the DSL cannot say it and a line saying why. A
migration is never edited after merging: it has already run on real
databases. The SQL files in `crates/server/migrations` are that history and
run first; the folder takes no new file. [DATABASE.md](DATABASE.md),
"Adding a migration", has the steps and the table-rebuild pattern.

### Modules

A module becomes a directory when it has parts. Split by subject, such as
`runs/dispatch.rs` and `runs/completion.rs`, not by kind, such as `helpers.rs`
or `types.rs`: a reader looks for what the code is about.

### Tests

Unit tests live in a `tests/` folder inside the module they test:

```
crates/server/src/services/tasks/
    mod.rs          # ends with: #[cfg(test)] mod tests;
    tests/
        mod.rs
        priority.rs
```

They are still part of the module, so they can reach private functions. The
source file then holds only the code. `just lint` fails on a
`#[cfg(test)] mod … { … }` written in a source file. Tests that use a crate's public interface
alone stay in the crate's top-level `tests/` directory.

### A test's database

A test gets its database from `Db::open` on a new folder, or from `TestDb`,
which does that and removes the folder afterwards. Under the test runner a
new database starts as a copy of one that already has every migration
applied (`crates/server/src/db/template.rs`), so opening takes a few
milliseconds. Running the migrations for each test took most of the suite's
time, and that cost grew with every migration added.

The copy is kept in `target/test-databases`, named after the migrations it
holds, so a checkout with a new migration makes its own. Only a debug build
contains this, and only the test runner switches it on.

Do not run the migrations by hand in a test (`sqlx::migrate!(...).run`), and
do not build a schema of your own. A test that is about migrating, such as
one that starts from an old database, is the exception: it says so in its
doc comment.

### Imports

Names are imported at the top of the file and used bare in the code. This
holds for every name: our own modules, the standard library and other crates.

```rust
// Not this
let rows: Vec<crate::services::comments::Said> =
    crate::services::CommentService::new(&db).since(issue, None).await?;

// This
use crate::services::comments::Said;
use crate::services::CommentService;

let rows: Vec<Said> = CommentService::new(&db).since(issue, None).await?;
```

The same for the standard library and other crates: `use std::time::Duration;`
and then `Duration::from_secs(60)`, not `std::time::Duration::from_secs(60)`.

Why: a long path repeated through a function hides what the line does, and
the list of imports at the top of a file is the quickest way to see what the
file depends on.

- A path in code has at most two parts: `Said`, `fs::read`, `sqlx::query`.
  Calling a function through its module is ordinary Rust and stays.
- When two names clash, rename one where it is imported:
  `use a::Error as AError`.
- A name that says nothing alone gets a better name, not a longer path. The
  comment service's input was `comments::New`; it is `NewComment`.

`just lint` enforces this: a path with three or more parts in code fails
(`clippy::absolute_paths`). It covers tests as well as source files. The
message names the place and says to bring the path into scope with `use`.

Two things the lint cannot decide, so the convention does:

- **A function is called through its module**: `fs::read(path)`,
  `db::now_rfc3339()`. The call still says where the function comes from.
- **A type is named bare**: `Duration`, `PathBuf`, `Said`. `Result` and `Error`
  are the exception, because every crate has one: write `io::Result` and
  `fmt::Error`.

An import that only some builds use says which. One used only by test-only
items in a source file carries `#[cfg(test)]`; one used only by code for one
system carries that system's `#[cfg(target_os = "linux")]`. Without it the
other build fails on an unused import, and that build may be the macOS job in
CI, which a Linux machine cannot run.

The lint is narrower than the rule in one place: it passes a type reached
through its crate and then a function on it, such as `chrono::Utc::now()` or
`uuid::Uuid::now_v7()`. The rule still asks for `Utc::now()`; a reviewer has
to catch that one.

### Model lists

The models a harness offers change without notice. A list written into the
code is wrong within weeks. Ask the harness or its provider when the list is
needed.

### Times in sentences

A sentence a person reads never holds a clock time. The server knows no
person's zone, and stored text (a comment, a run's wait reason, a sync
problem) is read later on another device, in another zone. Write the moment
with `moments::moment`, which gives a token such as
`{at:2026-12-21T14:32:00Z}`; the app words it in the device's clock with
`localTimes` (`apps/desktop/src/moments.ts`) wherever it shows such text.
Agents and Lumi read the token as it is, an exact UTC instant.

```rust
format!("Tries again at {}", moment(at)) // not at.format("%H:%M") and " UTC"
```

Two parts of the app keep their own zone and are the named exceptions:
routines, in the workspace's zone, and cost, whose days are UTC.
`crates/server/tests/person_text_times.rs` fails on `%H`, `%I` or `UTC` in a
string in server, runner or core code outside its allow-list. It cannot see a
`DateTime` printed with `{}`; a reviewer has to catch that one.

## Comments

A comment costs the reader time, so it has to tell them something the code
cannot.

Write one for:

- a business rule: why a task cannot be abandoned through MCP;
- a constraint from outside: a GitHub limit, a quirk of `jj`;
- a trap: something that looks wrong and is right.

Do not write one for:

- what the next line does;
- what the code used to do, or the task or bug behind it. That is history, and
  it belongs in the commit message, where it stays attached to the change;
- a heading over a block of steps. Name a function instead.

```rust
// Not this: it retells history and the code.
// HUL-83: previously the answer went to the developer first, so now we rotate
// the queue to put the asker at the front.
queue.rotate_left(place);

// This: the rule, which the code alone does not state.
// The agent that asked takes the next turn; the rest keep the document's order.
queue.rotate_left(place);
```

Every public item has a doc comment saying what it is for.

## Frontend

### Screens and components

A file in `src/screens/` arranges components and loads data. It does not define
its own buttons, dialogs, tables or layout pieces. Anything used twice, or
likely to be, is a component in `src/components/`.

Why: the largest screens are around 1,000 lines each because they carry their
own markup for things other screens also draw. A fix to one then has to be made
in several places, and they drift apart.

### Styles

- A component owns its styles, in a file beside it. A screen adds none.
- Sizes, spacing and colours come from the variables at the top of
  `styles.css`. A literal `12px` or a hex colour in a rule is a mistake.
- Before adding a rule, look for one that already does the job. Repeated
  selectors are how `styles.css` reached its present size.

## Who enforces this

- **The author**, by reading `AGENTS.md`.
- **The reviewer:** a breach in code the change adds or edits is a blocking
  finding. A breach that was already there is not.
- **CI**, for what a machine can check: function length and long paths in
  code, through `just lint`. Both lints are switched on in the workspace
  `Cargo.toml`, so a plain `cargo clippy` and an editor enforce them too.
- **CI, for the desktop app**, through `just lint-ui`: stylelint
  (`apps/desktop/stylelint.config.mjs`) and ESLint
  (`apps/desktop/eslint.config.mjs`). Each rule's comment there says which
  rule of this document it checks. An error fails; a warning marks a rule that
  is still being brought in, and becomes an error once the places that already
  break it are fixed. What no tool can judge, whether something belongs in a
  component, is left to the reviewer.
  File size in Rust is left to the reviewer.

## Security scanning

CodeQL scans every pull request and `main`, through GitHub's default setup;
there is no workflow file for it. A serious alert in code a pull request
changes fails its `CodeQL` check; the severity that counts is set under the
repository's code scanning settings.

Test code is not scanned. `.github/codeql/codeql-config.yml` lists the paths
that are left out and says why: a test's made-up password is not a leaked
credential, and each such alert had to be dismissed by hand.

That file only takes effect because the repository has the custom property
`github-codeql-config-file` set to `./.github/codeql/codeql-config.yml`
(organization settings, Repository, Custom properties). If the scan starts
reporting test files again, check that the property is still set.

An alert in code that ships is never dismissed to make a check pass. Fix it,
or say in the dismissal why it is not a risk.
