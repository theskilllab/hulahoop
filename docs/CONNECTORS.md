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

The decision model is optional. When one is connected, the server asks it two things:
how a turn ended, when the turn recorded no verdict or question, and why a run failed.
For a turn its reading is only a suggestion: it is quoted in the note that asks a
person to look, and the task waits for that person whatever the model says. A verdict
or question comes only from the turn's own tool calls. A failure's reading is acted on
at or above 0.8. Every answer is kept in `decisions` with its probability, used or not.
Without a connector, or when the model is slow (10 s), wrong or unsure, Hulahoop reads
failures as it always has.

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
