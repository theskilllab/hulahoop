# The agent sandbox

Every command that runs code from a task runs inside one per-run sandbox: the
agent harness, the repository's setup and format commands, the evaluation of
the checkout's environment (a flake's `.envrc`), the runner's own jj and git calls in a checkout, the live
diff, Lumi, and the preflight probe. The runner builds the profile
(`crates/runner/src/sandbox.rs`) and wraps the command:

- **Linux:** bubblewrap. Everything not bound into the new root is absent,
  which includes unix sockets (ssh-agent, gpg-agent, dbus). `--unshare-pid` with
  a fresh `/proc` hides other processes. It needs unprivileged user namespaces.
- **macOS:** Seatbelt, `sandbox-exec -f <artifact dir>/sandbox.sb`. The profile
  allows everything, denies file writes, re-allows the write set, denies reads of
  `/Users`, `/Volumes`, the temp directories and the data dir, then re-allows the
  read set.

It fails closed: a missing tool, or a refused user namespace, fails the run with
a reason a person can act on. The commands start in a session of their own
(`setsid`), so the process group is still the agent's pid and cancel and
timeout still kill the whole tree.

## What a run may touch

| | Turn (repo) | Scratch run | Lumi | Preflight |
|---|---|---|---|---|
| **Write** | checkout; run home `home/runs/<run>` (including `tmp/`); artifact dir `runs/<run>`; `<mirror>/.jj`, `<mirror>/.git`; `cache/<repo id>` | scratch dir; run home; artifact dir | `jobs/<job>`; `home/lumi/<job>` | `home/preflight/<job>` |
| **Read-only** | the above, plus the system set and the harness set, plus `reference/<repo id>` of each repository of the run's project | same, with the project's reference copies | the above, plus the system set and the harness set | same, plus the mirror's working tree |
| **Read-only inside a writable tree** | `<mirror>/.git/config`, `<mirror>/.git/hooks/`, `<mirror>/.jj/repo/config.toml` | — | — | — |

A turn also reads, one file at a time, what it was handed from the artifact
store (`artifacts/<id>/<file>`): the files attached to its task and the files of
its project's artifacts, as `files` and `project_files` list them in the run's
input. The rest of the store stays hidden. Only a path inside the store that
exists is taken; anything else in the list is ignored.

A run of a project with two or more repositories also reads each repository's
**reference copy**, `reference/<repo id>`: a jj workspace of that repository's
mirror kept at its base, refreshed in place after every fetch of the mirror and
at the start of every run of the project, and listed as `project_repos` in the
run's input. Only a directory that is exactly `reference/<uuid>` under the data
directory is taken; anything else the spec names is ignored. The copy's `.jj`
points into the mirror, which stays hidden, so `jj` and `git` do not work in
it. With the sandbox off nothing refuses a write there: the next refresh
abandons whatever jj tracks of it and puts the base back, but an ignored file
stays.

The last row is what the runner's own git and jj read from the shared
repository. An agent that could write them would run code as the runner
(`core.fsmonitor`, a `pre-push` hook), so they are bound read-only over the
writable tree; the runner creates an empty hooks directory and `config.toml`
first when they are missing. The runner's git calls on an agent-written
checkout also pass `core.fsmonitor=false` and `core.hooksPath=/dev/null`.

**System set (Linux):** read-only `/nix`, `/usr`, `/bin`, `/sbin`, `/lib`,
`/lib64`, `/etc`, `/sys`, and where they exist `/run/current-system`,
`/run/wrappers`, `/run/opengl-driver`, `/run/nscd`, `/run/systemd/resolve`; a
fresh `/proc`, `/dev` and `/dev/shm`. The root is remounted read-only last, so a
write outside the set fails instead of vanishing. `/tmp` is the run's `tmp/`
(unless the run's own paths live under `/tmp`, as in tests).

**System set (macOS):** readable `/System`, `/usr`, `/bin`, `/sbin`,
`/Library`, `/private/etc`, `/private/var/db/timezone`, `/dev`, `/nix`,
`/opt/homebrew`, `/Applications/Xcode.app`; writable `/dev/null`, `/dev/tty*`,
`/dev/fd/*`.

**Harness set:** the runner resolves the harness against the sandbox's `PATH`,
canonicalizes it, and shows the outermost `node_modules` ancestor of the file,
or its directory. `HULAHOOP_FAKE_SCRIPT` is shown when set.

**PATH:** every entry is canonicalized (`~/.nix-profile/bin` becomes
`/nix/store/…/bin`); entries the sandbox cannot see are dropped.

**Denied** is everything else, explicitly `secrets/`, `hulahoop.sqlite*`,
`connection.json`, `signin/`, `backups/`, what an environment keeps there
(the flake's `direnv/`), other tasks' `checkouts/`,
`runs/`, `home/` and `jobs/`, `cache/<other repo>`, `mirrors/<other repo>`, the
mirror's own working tree (turns), `/run/user`, and the person's home. A run's folder under
`runs/` keeps its events as `events.jsonl.gz` and its log as `agent.jsonl.gz`
once the run has ended; `backups/` keeps the last five database copies, and
of copies over 256 MB only those among the newest three.

## The environment

`env_clear`, then: `PATH`, `HOME` (the run home), `TMPDIR` (`<run home>/tmp`),
`XDG_DATA_HOME` (`<run home>/.local/share`, where the environment records the
trees it trusts, such as a flake's `direnv allow`, by the runner, before the
first command), the per-repo cache variables
(`CARGO_HOME`, `XDG_CACHE_HOME`, `npm_config_cache`, `npm_config_store_dir`
and `pnpm_config_store_dir`, which is the one pnpm reads, all under
`cache/<repo id>/`), and when set on the runner: `NIX_REMOTE`,
`NIX_SSL_CERT_FILE`, `SSL_CERT_FILE`, `DIRENV_CONFIG`, `HTTP(S)_PROXY`,
`NO_PROXY` and their lowercase forms, `LANG`, `TERM`. The agent also gets its
credential, `GITHUB_TOKEN`, `HULAHOOP_MCP_URL` and `HULAHOOP_MCP_TOKEN` (the
[MCP](MCP.md) address and the run's token, redacted from transcripts) and the
`HULAHOOP_*` task variables; setup, fmt and the dev-shell evaluation get none of
those. A Pi or Claude Code run's home also holds `.hulahoop-tools/`, the MCP
settings and the `hulahoop` skill (see [MCP](MCP.md)); no file there holds a
token.

`HULAHOOP_SANDBOX_READ` is a colon-separated list of absolute paths on the
runner that are shown read-only. There is no write escape hatch.

## A host repository's tool folders and cache variables

A repository in the `host` environment can record **tool folders**: folders on
the runner's machine its turns may read, each with the sub-folders of it that
go on the PATH. Only a folder a person approved reaches a run (an agent asks
with the MCP tool `ask_for_folder`; an owner approves, refuses or adds one in
the Inbox, on the task that asked). The runner shows each one read-only, canonical, and
puts its PATH entries, in recorded order, ahead of its own PATH. A flake
repository is given none of it. Preflight and Lumi jobs are given none either:
they run a harness, not the repository's commands.

Whoever recorded it, the runner refuses a folder that is not a folder on the
machine, the home folder or a folder that holds it, the data directory, a
folder inside it or one that holds it, and a credential place, a folder inside
one, or one that holds one: `~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.azure`,
`~/.kube`, `~/.docker`, `~/.config/gcloud`, `~/.config/gh`,
`~/.password-store`, `~/.local/share/keyrings`, `~/Library/Keychains`,
`~/.pi`, `~/.claude`, `~/.codex`. With no home known, every folder under
`/home`, `/Users` and `/root` is refused. A link is followed before the check.
A refused folder fails the run before setup, naming the folder and why. The
list is not complete (a token can sit anywhere, `~/.cargo/credentials.toml`
for one): a person's approval of each folder is the real gate.

A repository can also record **cache variables**, names only. Each is set to
`cache/<repo id>/recorded/<NAME>`, made by the runner, unless the run already
holds that name; the runner's own variables (`HOME`, `CARGO_HOME` and the
rest) and a run's credential are never replaced.

When the setup command exits 127, the runner asks the run's shell, in the
same sandbox, for the first word of each of its lines; the run's failure then
names the programs it does not find.

The setup command runs on every turn, conflicts or not. When it fails, an
agent can repair only what is in the tree, so:

| Setup ended with | Checkout | Agent |
|---|---|---|
| the time limit | any | not started |
| exit 127, a program it needs not on the PATH | any | not started |
| any other failure | has conflicts, or differs from the landing base | started, and told |
| any other failure | identical to the landing base | not started |

Whether the checkout differs is measured before setup runs, so what setup
writes is not taken for the task's work. An agent that starts is told, after
the conflict note, the command and its output, to resolve conflicts first and
run setup itself afterwards. A run that ends before its agent reports at once,
with the setup's output as its error, and the task's note quotes it.

## The GitHub token

An agent's `GITHUB_TOKEN` is an installation token requested with
`repositories: [<task repo>]` and `contents`, `metadata` and `pull_requests`
read, never the app's own key. If it cannot be minted, or the run is repo-less
or not on GitHub, there is no token. The runner's `clone_token` (clone, fetch,
land push) is scoped to the one repository with `contents: write`.

## Turning it off

`hulahoop up --agent-sandbox off`, `hulahoop serve --agent-sandbox off`,
`HULAHOOP_AGENT_SANDBOX=off`, or `services.hulahoop.agentSandbox = false`. It is
a process-level setting, not a GraphQL one: the owner token is what a breakout
would steal. While it is off, every run card says "Ran without the agent
sandbox". `runs.sandbox` holds `off`, `on`, or the fingerprint the runner
reported (`bwrap:<16 hex>` / `seatbelt:<16 hex>`).

## A light run's allowance

Every run starts light: it holds an allowance (the claim's `memoryBytes`)
until it asks for build room and is granted it. The runner samples the run's
memory every 5 seconds on Linux and macOS; a light run that holds more than
its allowance on two samples in a row is stopped as `over_allowance`, started
again by the server and told to ask first.

- Linux with control groups (`HULAHOOP_CGROUPS=1`): the run's group also gets
  `memory.max` = allowance + 512 MiB while the agent lives, and no soft limit.
  A kernel kill in the group there ends the run the same way.
- Linux without control groups, and macOS: only the samples hold the rule. A
  burst between two samples is the memory guard's to catch.

The rule holds only while the agent lives: setup, format and check commands
keep the ordinary limits. Time spent waiting for build room does not count
toward the wall clock; 240 minutes of it stop the run as `room_wait`.

## Known limits

- File metadata (`stat`) of bound paths only; the network is open.
- Abstract unix sockets (Linux) and mach services such as the Keychain (macOS)
  stay reachable.
- `/etc` is readable, including `/etc/nix/nix.conf`.
- The dev-shell evaluation for Lumi and preflight reads the mirror's merged
  `.envrc` outside the sandbox; only the commands it starts are confined.
- Ubuntu 23.10 and later, GitHub's Ubuntu runners among them, refuse
  unprivileged user namespaces through AppArmor, and bubblewrap needs them.
  The narrow way, which `hulahoop install` offers first and the `without-nix`
  CI job uses, allows them to bubblewrap only: an AppArmor profile,
  `/etc/apparmor.d/hulahoop-bwrap`, for the `bwrap` the runner runs, with
  `flags=(unconfined)` and `userns,`, loaded at every start. Since bubblewrap
  is a general tool, another program could run it to the same effect. The
  wide way, the fallback, switches the protection off for every program:
  `kernel.apparmor_restrict_unprivileged_userns=0`, kept across restarts in
  `/etc/sysctl.d/60-hulahoop-userns.conf`. The commands for both are in
  [UBUNTU.md](UBUNTU.md#by-hand).

## Tools found writing to unexpected places

`HOME`, `TMPDIR`, `XDG_*` and the cache variables cover the known ones. Add
each new one to the profile and to this list.

- none yet beyond the cache variables above.
