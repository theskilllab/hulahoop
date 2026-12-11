# Connectors

The loop acts on your behalf in two different ways, and both are connectors: a GitHub
app pushes commits and opens pull requests as a bot user, and an agent CLI logs in as
your subscription.

| provider | kind | what is stored | what a run gets |
| --- | --- | --- | --- |
| `github` | `github_app` | app id + private key | `GITHUB_TOKEN` and `GH_TOKEN` (an installation token for the run's repository only, read-only: metadata, contents, pull requests, checks, statuses, issues, code scanning, actions), the bot commit identity, the pull request |
| `claude_code` | `subscription` or `api_key` | `.claude/.credentials.json` or `ANTHROPIC_API_KEY` | a copy of that file in the run's scratch home, or the variable; a Pi run on a Claude model gets the same login as `.pi/agent/auth.json` |
| `openai_codex` | `subscription` | a sign-in | `.pi/agent/auth.json` holding that provider's login |
| `opencode_go` | `api_key` | the key | `.pi/agent/auth.json` holding that provider's key |
| `decision` | `api_key` | an OpenRouter key, and the model chosen (Jev or Clef); not needed when OpenCode Go serves the model | nothing: the server asks the model itself |

The decision model is optional. When one is connected, the server asks it about every
turn that succeeded with a closing message, and about why a run failed.

A turn's closing message gets one request with two questions. `ending`: `done`,
`handing_over`, `asking_a_person`, `could_not_do`, `approved` or `changes_requested`.
`needs_person`, what the work must wait for a person for: `nothing`, `a_warning`,
`unverified` or `for_later`, which let the work go on, or `an_answer`, `an_overrule`,
`a_secret` or `access`, which stop it. Both answers are stored beside what the turn recorded itself (`marker`: the verdict, `question`
when it filed one, `none` when it recorded nothing). A verdict or question still comes
only from the turn's own tool calls, and no reading ever moves a task forward.

The reading acts in one place: a work turn recorded as `done` that would go on to the
next agent. It waits for a person instead only for one of two reasons: the agent cannot go
on without the person, or it made a choice it says the person may want to overrule. Weighed
in order, at 0.7 or more: `needs_person` is one of the four answers that stop; else the
ending is `could_not_do`; else the ending is `asking_a_person`, unless `needs_person` is
surely one of the four that go on. A caveat (a warning, something the agent could not
verify, something left for a person to do later) does not stop the work; it stays in the
closing message for the next agent, the Reviewer and the person. A stop Blocks the task
with a pinned note naming the model, which of the two reasons it read ("unable to go on …"
or "having made a choice you may want to overrule") and how surely. The bar is 0.7 because
the one right stop observed was read at 0.78; what keeps a caveat from stopping is which
answers stop, not the bar, and a false stop is not cheap: resuming it gives the agent an
empty turn that tends to interrupt the person again. Sending an answer gives the same agent another
turn from the stopped turn's head; passing the turn (the card's "Continue to {next agent}",
or `pass_turn`) sends the task on as if nothing had stopped it. The turn an answer starts
is never stopped by a reading, so one answer leads to at most one stop. Reviews, filed
questions and turns that recorded nothing are read and stored only; on a turn that
recorded nothing, a reading at 0.8 or more is quoted in the note as a suggestion.

A failure's reading is acted on at or above 0.8, by a fixed remedy (running the turn
again, waiting, or asking a person); [DECISIONS.md](DECISIONS.md) lists every answer and
what it leads to. Every answer is kept in `decisions` with its probability, used or not.
Without a connector, or when the model is slow (10 s), wrong or unsure, turns end and
failures are read exactly as they were without one, and Hulahoop still acts on its own
certain readings (the harness's expired sign-in, the runner's out-of-memory report).
When a failed run is handed to a person, the model is also asked why, in three closed
questions (the cause, the line of the output that shows it, and what to do; see
[DECISION-INVENTORY.md](DECISION-INVENTORY.md)). That reading is shown on top of the
failure note and in the Inbox, and nothing acts on it.

The model is served from one of two places, chosen on its card. A connected OpenCode Go
key can serve it with no key of its own: Hulahoop offers the models OpenCode Go's listing
marks as decision models, asks one test question before keeping the choice, and the
calls count against the Go plan. Connecting OpenCode Go for agents does not turn this on.
An OpenRouter key serves Jev or Clef, billed to that account. Choosing one keeps the
other's key and model, and Hulahoop never falls back from one to the other.

Pi has no login of its own. The server builds each Pi run's `auth.json` from the
connector that serves the run's model, never from the host's own Pi files. A Pi run
whose model no connected connector serves fails before it starts, and its message names
the connector to add.

Codex is not a harness of its own: pi runs those providers with its own sign-in, so the `codex` connector was removed rather than maintained twice.

Every payload is sealed with the vault key before it touches the database, field by
field: reading the app id never requires opening the private key. Settings shows one row
per provider with its state — *connected*, *stored, unusable*, *not stored* — and never
echoes a secret back. *Connected* means the stored secret can still act: a GitHub key
that does not parse is reported as exactly that, because a key that cannot sign is not
the app it claims to be.

A run gets the connector for **its own adapter**, in the spec, over the authenticated
internal channel. The desktop never sees a secret; the agent sees only what its own CLI
needs, in a scratch home it does not share with the next run.

The order is deliberate: a GitHub app first, because attribution and pull requests are
how the loop's work reaches a human for review; agent subscriptions second, because a
CLI that cannot log in produces nothing at all.

## How a refreshed sign-in travels

A subscription sign-in is an access token and a refresh token, and a refresh cancels
the old refresh token. Every run (and Lumi job) on one stored sign-in holds its own copy,
so a refresh in one run must reach the others before their access token runs out.

- The harness does the refresh, never Hulahoop. While it runs, the runner syncs the
  home's login file with the server every `LOGIN_SYNC_SECS` (2 s):
  `POST /internal/{runs|jobs}/{id}/credential/sync`. It hands over what the harness
  wrote and takes what another run stored since. The row's `login_version`, bumped
  with every stored refresh, tells a poll whether anything changed without opening
  the vault.
- The sign-in that expires later wins, on the server and in each home. The runner
  writes a home's file through a temporary file and a rename, so a harness never reads
  half of one. A run claimed later starts with the current sign-in.
- Pi reads `auth.json` again when it changes. A harness that reads its sign-in only at
  start, and so ends with its expired-session error, is started once more in the same
  session after a sync. Ending that way again fails the run with the `auth` category,
  read from the harness's own output with no decision model. Hulahoop then runs the
  turn once more by itself, with the current sign-in; failing again blocks the task:
  sign in again in Connectors (`docs/DECISIONS.md`).
- Every token the runner learns this way is redacted from the run's output. The sync's
  body and reply are never logged.
