# Hulahoop

> **Early work.** Hulahoop is at version 0.0.x and changes often. Expect bugs,
> missing pieces and changes that break things between versions. The only
> setup it is used in day to day is a NixOS host with the macOS app connected
> to it. Read [Known limits](#known-limits) before you rely on it.

Hulahoop runs coding agents through a task workflow that you write down. You
file a task, agents plan it, build it and review it in the order your workflow
names, and the result reaches you as a pull request. You run it on your own
machine; there is no hosted service.

It has two parts:

- **A host** that does the work. It runs the server (the database, the
  workflow and the API) and the runner (the checkouts and the agent processes).
- **A desktop app** that connects to a host. It holds no state of its own.

Hulahoop is developed with Hulahoop: its own tasks run through it.

## How it works

A task is always in one of six statuses: Backlog, To do, In progress, Blocked,
In review and Done. The statuses are fixed. What happens in each one is yours
to decide: every workspace has a workflow document, `WORKFLOWS.md`, edited in
the app, that says who works in each status and where a task may go next.

```markdown
## In progress

Users: @Developer, @Reviewer
Next: In review - the reviewer approved the work
Next: Blocked - a decision is needed that an agent cannot make
```

`Users` names agents, or `human` for a status where a person acts. The agents
are the ones you created: Hulahoop has no built-in roles, and what an agent
does comes from the instructions you gave it. A task that
enters a status naming agents starts the first of them. Two statuses behave the
same in every document: Blocked waits for a person, and Done is the end.

A new workspace starts with this document, which you can change:

| Status | Who acts | What happens |
| --- | --- | --- |
| Backlog | a person | Nothing starts. |
| To do | an agent | The agent picks the task up. |
| In progress | two agents | One builds and one reviews, in turns. |
| Blocked | a person | An agent asked a question. The answer goes back to the agent that asked. |
| In review | a person | The pull request is open. A person reviews and merges it. |
| Done | nobody | The pull request merged. |

The order of the names is the order of turns. An agent ends its turn by
calling a tool: a verdict (`done`, `approved`, `changes_requested`) or a
question for a person. Hulahoop does not read results out of an agent's prose.
A turn that ends without a call is reminded once, and then the task waits for
a person.

[docs/WORKFLOW.md](docs/WORKFLOW.md) describes the document in full.

## What is built

- **Tasks and a board**, grouped by project, with milestones, comments,
  attached files and a plan that every later turn receives.
- **Agents** that you define: a name, a harness (Pi or Claude Code), a model,
  instructions and skills. Model lists come from the harness or its provider.
- **One checkout per task**, kept across its turns and removed when the task
  closes. Hulahoop clones the repository itself and never works in a checkout
  you are using.
- **A sandbox around every run** (bubblewrap on Linux, Seatbelt on macOS) that
  hides the server's data and your home directory from the agent. See
  [docs/SANDBOX.md](docs/SANDBOX.md).
- **GitHub through a GitHub App**: commits pushed as a bot user, pull requests
  opened, and their checks and review comments handed to the next turn.
- **Pull requests in the app**: read the diff and the checks, review, merge.
- **Notes that outlive a task**: agents save short lessons, and later runs
  search them.
- **Cost per run**, from the tokens it used, priced at API rates.
- **Sign-in and members**: passwords, invites, sessions and personal API
  tokens. See [docs/AUTH.md](docs/AUTH.md).
- **An MCP server**, described below.

## Tools for agents and for you

The server speaks the Model Context Protocol at `POST <server>/mcp`.

- **A run** gets a token for its own task. It uses the tools to end its turn,
  ask a question, name its commit and save or search notes.
- **A person** uses a personal API token from any MCP client to ask what
  changed, read tasks, create and comment on them, answer questions, move a
  task, and cancel or retry a run.

[docs/MCP.md](docs/MCP.md) is the contract. Settings and a skill for Pi,
Claude Code and Maki are in
[hulahoop-extensions](https://github.com/theskilllab/hulahoop-extensions).

## Requirements

**The host**

- Linux or macOS, with `jj`.
- At least one agent CLI: `pi` or `claude`.
- On Linux, unprivileged user namespaces, which the sandbox needs.
- `nix` and `direnv`, when a repository uses a nix flake for its tools.
  `hulahoop doctor` asks for them only then.

**Each repository Hulahoop works on**

A repository records two things: its **environment**, how a run gets its
tools (a nix flake, entered through direnv, or the host's own tools), and two
**commands**, a setup command the runner runs before the agent starts and a
format command it runs after. Either command can be empty. A repository with a
`flake.nix` and a `justfile` is one kind among others: until repositories are
onboarded, one whose justfile has `setup` or `fmt` recipes gets those recorded
on its first run. An owner can correct the environment and the
commands in the project's settings, and a run keeps what a person set.

A repository needs no line in its `.gitignore` for Hulahoop. The runner keeps
its own folder, `.hulahoop/`, out of every commit, and for a flake the `.envrc`
it writes when the repository has none and direnv's `.direnv/` folder, by
listing them in the mirror's private exclude list (`info/exclude` of its git
repository), which is never committed.

**The desktop app**

- macOS 14 or newer on Apple silicon. There is no Linux or Windows build.

## Install and run

On the host, from a release tarball:

```sh
tar -xzf hulahoop-x86_64-unknown-linux-gnu.tar.gz
./hulahoop doctor                  # checks the tools listed above
./hulahoop up                      # server and runner on 127.0.0.1
```

On NixOS, use the flake's module:

```nix
inputs.hulahoop.url = "github:theskilllab/hulahoop/stable";

# in the system's modules
hulahoop.nixosModules.default
{ services.hulahoop.enable = true; }
```

Then open the app and enter the server's address and the token from
`connection.json` in its data directory. The first start prints a single-use
link for creating the owner account.

[docs/INSTALL.md](docs/INSTALL.md) covers the module's options, running the
host and the app on different machines, and opening an older, unsigned
macOS app.

## Known limits

- **No TLS.** The server speaks plain HTTP. Keep it on loopback or a private
  network such as Tailscale, or put a TLS proxy in front of it. Do not expose
  the port to the internet.
- **The server token is a root password.** Anyone who holds it can act as the
  owner.
- **Access checks between workspaces are incomplete.** On a server with more
  than one workspace, the API does not yet check every request against the
  caller's membership. Run one server per group of people who trust each
  other.
- **The sandbox does not limit the network.** An agent can reach any address
  the host can.
- **No password reset**, and no rate limit on the sign-in routes.
- **A task works in one repository.** Work that needs changes in several is
  split into linked tasks, one per repository, and a person starts each one.

## Roadmap

| Version | Goal | State |
| --- | --- | --- |
| v0.1.0 | The app's screens built to the design prototype, and the groundwork under them: the MCP server, the sandbox, multiple repositories per project. | in progress |
| v0.2.0 | Projects that do not use nix: no required `flake.nix` or `justfile`, runs that use the host's own tools, and an install that needs no nix. | not started; the approach is not decided |
| v0.3.0 | A code audit. | not started |
| v0.4.0 | Wider distribution: app stores, other Linux distributions, Homebrew. | not started |

The roadmap is a plan, and it will change.

## Development

```sh
direnv allow            # or: nix develop
just setup              # fetches dependencies; the only recipe that needs the network
just test               # the Rust suite
just lint               # clippy, warnings are errors
just ci                 # what CI runs: format, lint, tests, desktop tests, API check
just dev                # server, runner and desktop app against .hulahoop-dev
tests/e2e/loop.sh       # a whole task through the workflow with a scripted agent
```

| Path | What it is |
| --- | --- |
| `crates/core` | The workflow parser, the repository contract and the run input. No I/O. |
| `crates/server` | SQLite, the workflow engine, the GraphQL API, the MCP server and the API the runner uses. |
| `crates/runner` | Claims work, prepares the checkout, runs the agent in its sandbox and reports back. |
| `crates/cli` | The `hulahoop` binary: `up`, `serve`, `runner`, `user`, `seed`, `doctor`. |
| `apps/desktop` | The desktop app, Tauri 2 and React. |
| `nix/` | The package, the NixOS module and its VM test. |

## Documentation

| Document | What it covers |
| --- | --- |
| [docs/INSTALL.md](docs/INSTALL.md) | Installing, the NixOS module, connecting the app, network safety |
| [docs/WORKFLOW.md](docs/WORKFLOW.md) | The workflow document and how turns are ordered |
| [docs/MCP.md](docs/MCP.md) | The MCP server: tools, tokens, errors |
| [docs/SANDBOX.md](docs/SANDBOX.md) | What a run can read and write |
| [docs/AUTH.md](docs/AUTH.md) | Users, sign-in and tokens |
| [docs/CONNECTORS.md](docs/CONNECTORS.md) | GitHub, agent logins and the decision model |
| [docs/DECISION-INVENTORY.md](docs/DECISION-INVENTORY.md) | Every decision made by keyword, marker or fixed rule, and which ones go to the decision model |
| [docs/DATA-MODEL.md](docs/DATA-MODEL.md) | Workspaces, projects, repositories and where a run works |
| [AGENTS.md](AGENTS.md) and [docs/CODE-STANDARDS.md](docs/CODE-STANDARDS.md) | The rules for changing this code, and the reason for each |

## Licence

MIT. See [LICENSE](LICENSE).
