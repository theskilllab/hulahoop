# Working on Hulahoop

These rules apply to every change in this repository, by a person or an agent.
[docs/CODE-STANDARDS.md](docs/CODE-STANDARDS.md) gives the reason for each one
and an example. The aim behind all of them: a person can read the code and
audit it.

The rules apply to code a change adds or edits. Code that already breaks them
is being moved over step by step; do not fix it in passing.

## Checks

Run these before handing work over, and quote their result:

- `just ci-rust`, when the change touches `crates/`, `apps/desktop/src-tauri`,
  `Cargo.toml`, `Cargo.lock` or anything else Rust is built from
- `just ci-desktop`, when the change touches `apps/desktop` outside `src-tauri`
- both, when it touches both; neither, when it changes documentation only

Run only the half the change touches: CI runs both on every pull request, and a
Rust build for a change that has no Rust in it holds memory other work is
waiting for. When unsure which half a file belongs to, run both.

## A failed check on a pull request

Find out which test failed, and with what message, before changing anything.

- **Read the test report when the failed job stored one.** A job that runs
  `just test` stores `.hulahoop/junit.xml` as an artifact of its run, named
  after the job (`junit-ubuntu-latest`, `junit-macos-latest`), on a red run
  too. Fetch it into a new folder with
  `gh run download <run id> --name <artifact> --dir <folder>`; each failed
  test is a `<testcase>` holding a `<failure>`, with its message.
- **Not every job stores one.** A job that runs no tests has none, and an
  upload can fail. Then read the job's failed step:
  `gh run view <run id> --log-failed`.
- **A test still running after 3 minutes is ended.** nextest's `ci` profile
  marks it `SLOW` at 60 s and 120 s, then ends it: the log shows it as
  `TIMEOUT` and counts it as `timed out`, and `junit.xml` holds it as a
  `<testcase>` with `<failure type="test timeout"/>`. It means the test hung,
  usually on a wait that never came, not that it is slow.
- **Say what you found.** Name the failed test and quote its message in the
  hand-over. A test that failed in the check and passes locally at the same
  commit is reported as that; do not change code to make it pass by guessing.

## Changes

- **One purpose per change.** A change that moves or restructures code changes
  no behaviour. A change that adds behaviour does not move code around.
- **Keep files small.** Aim for a source file under 300 lines and never take
  one past 500, tests not counted. If your change would do that, or the file
  is already past 500, put the new code in a new module. Split by subject,
  never only to meet the number. `just lint` fails on a Rust file past 500
  lines of code; blank lines and comment lines are not counted. Files already
  past it are listed in `crates/source-check/known.txt`, where a number may
  only go down.
- **Keep functions short.** A function stays under 100 lines; `just lint`
  fails on a longer one.

## Backend (Rust)

- **Database access lives in services.** All SQL belongs in
  `crates/server/src/services/`, one module per domain (tasks, runs, workflow,
  pull requests and so on). GraphQL resolvers, the runner API, the MCP tools
  and the workflow engine call a service; they contain no SQL.
- **An entity and its service.** The entity is the row type the generator
  writes in `hulahoop-entity` (`crates/entity`): `comments::Model`. Nothing
  hand-written goes in that crate. The service (`CommentService`) holds the
  database, does every read and write, and converts rows into the server's
  types beside it (`services/comments/rows.rs`):
  `CommentService::new(&db).get(id)`.
- **Queries use SeaORM** in services, through `db.orm`, with its query builder
  for joins, sub-queries and SQL functions. A statement stays raw only where
  SeaORM cannot express it or would change what it does, through SeaORM's raw
  interface with one line saying why, never a new `sqlx::query`. A
  transaction belongs to the side that opens it. [docs/DATABASE.md](docs/DATABASE.md)
  has the rules and what stays on sqlx.
- **After a migration, run `just entity`** to regenerate `crates/entity/src`
  and commit it with the migration; `just ci` fails when the crate differs.
  Never edit that folder by hand.
- **A migration is a SeaORM migration** in `crates/migration/src`, one file
  per change, in its DSL; raw SQL only where the DSL cannot say it, with one
  line saying why. `crates/server/migrations` is closed: its SQL files run
  first and no file is added. Never edit a migration that has been merged.
  An id column is declared with `.uuid()` (`uuid_text`) and holds 16 bytes;
  never `text` or `blob`. [docs/DATABASE.md](docs/DATABASE.md), "Adding a
  migration", has the steps.
- **A module is a directory once it has parts.** Split by what the code is
  about, not by kind. Nested modules are fine.
- **Tests sit in a `tests/` folder inside the module they test**, not at the
  bottom of the source file. Tests that go through a crate's public interface
  stay in the crate's own `tests/` directory. `just lint` fails on a
  `#[cfg(test)] mod … { … }` in a source file; `#[cfg(test)] mod tests;` is the
  form.
- **A test's database comes from `Db::open` or `TestDb`.** Both start from
  one migrated copy, so opening is quick. Do not run the migrations by hand
  in a test; a test that is about migrating is the exception, and says so.
- **Import names; do not spell out paths in code.** This holds for our own
  modules, the standard library and other crates. Write
  `use crate::services::comments::Said;` at the top of the file and `Said` in
  the code, never `crate::services::comments::Said` inline. A path in code
  has at most two parts, such as `fs::read` or `sqlx::query`; `just lint`
  fails on a longer one, in tests too. Call a function through its module
  (`fs::read`) and name a type bare (`Duration`). When two names clash,
  rename one in its import (`use a::Error as AError`).
- **Model lists are never written into the code.** They come from the harness
  or its provider when they are needed.
- **A sentence a person reads holds no clock time.** Write the moment with
  `moments::moment`; the app words it in the device's clock with `localTimes`.
  Routines (the workspace's zone) and cost (UTC days) are the exceptions.

## Person tools

- **A new action in the app comes with its person tool.** A change that lets a
  person do or read something new in the app adds the MCP person tool for it in
  the same change: a row in the tool table, its effect in
  `crates/server/src/mcp/effects.rs`, its handler under
  `crates/server/src/mcp/`, its section in `docs/MCP.md` and a test. Lumi works
  only through these tools, so an action without one is an action Lumi cannot
  take.
- **The tool calls what the app calls.** It goes through the same service or
  engine method as the GraphQL resolver, with the same refusals. When the logic
  sits in a resolver, move it into the engine or a service and call it from
  both.

## Comments

- **Say why, not what.** Write a comment when the code cannot show the reason:
  a business rule, a constraint from outside, a trap for the next reader.
- **No history.** What the code used to do, the task that asked for it and the
  bug it fixed belong in the commit message.
- **No narration.** Do not describe each step. If a block needs a heading, make
  it a function with a name.
- Every public item has a doc comment saying what it is for.

## Frontend (`apps/desktop`)

- **A screen composes components.** Files in `src/screens/` arrange components
  and load data. Anything used twice, or likely to be, is a component in
  `src/components/`.
- **A component owns its styles**, in a file beside it. A screen adds no CSS of
  its own.
- **Use the tokens.** Sizes, spacing and colours come from the variables in
  `styles.css` (`--fs-sm`, `--s2` and the rest), never from literal values.
- **Do not repeat a selector.** Before adding a rule, look for one that already
  does it.
- **`just lint-ui` checks what a tool can**: a colour, font size or spacing value
  that is not a token, a screen importing CSS, a file past 500 lines, a misused hook, an effect that leaves out a value it reads and a
  fixed look written as an inline `style=` fail it. An inline style is for a
  value only known when the app runs (a project's colour, a bar's width). A
  repeated selector is a warning for now; do not add new ones.
