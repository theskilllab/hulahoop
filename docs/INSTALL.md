# Installing and running

Hulahoop runs as two processes on one host, the server and the runner, and a
desktop app that connects to them. The host needs `jj` and the CLI of each harness
an agent or Lumi uses (`pi`, `claude`), plus `nix` and `direnv` when a repository
uses a nix flake for its tools; `hulahoop doctor` checks for them, and asks for an
agent CLI only once an agent or Lumi uses it. The desktop app needs none of these.

## One host, and an app that connects to it

The desktop is a client in the strict sense: it holds no state. One machine does the
work — the one with `jj` and the agent CLIs, and `nix` and `direnv` when a
repository uses a flake — and it runs two processes there. The server owns the
database, the state machine, and the artifacts; the runner owns the mirrors, the
checkouts, and the agent processes. They stay separate so a crashed agent cannot
take the server with it, and so each run is killed by process group. The laptop
only needs the app.

One command starts both:

```sh
# on the workstation that holds the repo and the toolchain
hulahoop up --listen 0.0.0.0 --port 9000
#   listening listen=0.0.0.0 port=9000 url=http://192.168.1.19:9000
#   server and runner are up server=http://192.168.1.19:9000 …

jq -r .token ~/.local/share/hulahoop/connection.json   # the token, from another shell
```

One executable covers both halves: `up` runs `serve`, waits for the connection file,
then runs `runner` with `--server` and `--token`, and stops the other when either exits.
Running one half by hand (`hulahoop serve --listen 0.0.0.0`, `hulahoop runner --server
http://host:9000 --token <token>`) is what you do when they live on different machines.

Where the binaries come from:

- **In the app.** `Hulahoop.app/Contents/MacOS/hulahoop` is the same binary; the app
  runs it as `hulahoop serve` and `hulahoop runner` in local mode.
- **A release asset.** Each release publishes three tarballs, each holding one
  `hulahoop` binary: `hulahoop-aarch64-apple-darwin.tar.gz`,
  `hulahoop-x86_64-unknown-linux-gnu.tar.gz`, and
  `hulahoop-aarch64-unknown-linux-gnu.tar.gz`, and their checksums in `SHA256SUMS`,
  which also lists `VERSION` (the release's version, one line) and is signed with
  the updater's key in `SHA256SUMS.sig`.
  The two Linux tarballs also carry `jj` in `tools/jj`, which the binary puts first
  on its own PATH. Unpack the one that matches the host and
  run `./hulahoop up`; no checkout, no nix. The Linux builds come from plain `cargo`
  on Ubuntu runners rather than the nix shell, because the nix linker records
  `/nix/store` paths for glibc — the same trap the macOS bundle had. The glibc floor
  is 2.35 on x86_64 (Ubuntu 22.04) and 2.39 on arm64 (the oldest hosted arm image).
  The desktop app ships for Apple silicon only; there is no desktop build for Linux.

  To update an unpacked asset, run `./hulahoop update` beside it (`--check` only
  says whether a newer release exists; `--wait` waits for the runs in flight
  instead of refusing). It downloads and checks the release, puts the new
  `hulahoop` (and `tools/`) beside the old by rename, and keeps the old ones as
  `hulahoop.previous` and `tools.previous`. A running `./hulahoop up` restarts
  itself as the new version in its own terminal, with the same process id; when
  the new version does not answer within 60 s, the old files are put back and
  `up` restarts onto them. With nothing running, the files are replaced and
  `./hulahoop up` starts the new version. The directory must be writable by the
  person who runs the command. `update` finds the server through the default
  data directory, so an `up` started with `--data-dir DIR` needs
  `HULAHOOP_DATA=DIR` set for `update` too. A server that `hulahoop up` did not
  start (a plain `hulahoop serve`) is refused: stop it first.
- **Nix.** The flake builds the same binary and ships a NixOS module; see
  [Installing with Nix](#installing-with-nix) below.
- **From source.** `nix develop --command cargo build --release -p hulahoop-cli`
  writes `target/release/hulahoop`.

Then paste `http://workstation:9000` and the token into the app's connect screen. The
app remembers the address, and the server keeps its token in its database, so a restart
or a rebuild of the host keeps the same token. "Use this machine" switches
back to the bundled local server. The runner takes `--server`/`--token`, or `HULAHOOP_SERVER` and
`HULAHOOP_TOKEN`; without them it reads the `connection.json` a local server wrote,
which is what `just dev` relies on. `tests/e2e/loop.sh` starts its runner the remote
way for exactly that reason, so the path is exercised on every CI run.

Two limits worth knowing. The token is one bearer secret over plain HTTP: keep the port
on a private network (Tailscale) or behind `ssh -L 9000:localhost:9000 workstation`.
Repositories are attached by url and cloned into the runner's data directory, so the
runner needs to reach that url; a local path only works when it exists on the runner's
host.

`--listen` defaults to `127.0.0.1`. With `--listen 0.0.0.0` the connection file
advertises the first outside address the host has, which is the address to give the
Mac; opening a port is a decision, never a default.

`--push-relay <url>` (or `HULAHOOP_PUSH_RELAY`) names the relay that sends
notifications to signed-in phones. It is empty by default, and then nothing is sent
and nothing is read for it. `hulahoop up` has no option for it: `serve` takes the
address from the environment it inherits. The server registers with the relay once,
keeps the key it is given sealed in its vault, and stops sending until the relay's
daily limit lifts when it is reached.

The app reaches that address over plain HTTP. Its content-security policy permits
`http://` and `ws://` to any host, and macOS asks for Local Network permission the
first time an app really opens a socket to the LAN — an entry can only appear after
that first attempt, so a request that never shows up means the app is running from a
translocated path such as `~/Downloads`, or a VPN is handling the traffic first.

## Ubuntu without nix

A host needs no nix when none of its repositories uses a flake, and on Ubuntu
one command installs Hulahoop as a service that runs as you. [UBUNTU.md](UBUNTU.md)
says what the install asks, what it puts where, and how to remove it again.

## Installing with Nix

The flake exports `packages.<system>.hulahoop` (also `default`) for `x86_64-linux`,
`aarch64-linux` and `aarch64-darwin`: the headless binary, wrapped so
`jj`, `git` and `direnv` are on its `PATH`. It also exports
`nixosModules.default`, which provides `services.hulahoop`. Try it with
`nix run github:theskilllab/hulahoop -- --help`.

Two channels, as two flake inputs:

- **Follow `main`:** `github:theskilllab/hulahoop`
- **Follow releases:** `github:theskilllab/hulahoop/stable`; the release workflow moves
  the `stable` branch to each `v*` tag.

A nix build is updated through its flake input: there `hulahoop update --check` prints
the latest release and says to run `nix flake update hulahoop`, and `hulahoop update`
replaces nothing.

However it is installed, the server brings its database up to date itself when
it starts: it copies the database to `backups/` and applies every waiting
migration. Nothing is run by hand.

```nix
{
  inputs.hulahoop.url = "github:theskilllab/hulahoop/stable"; # or "github:theskilllab/hulahoop"
  inputs.hulahoop.inputs.nixpkgs.follows = "nixpkgs";

  outputs = { nixpkgs, hulahoop, ... }: {
    nixosConfigurations.vps = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        hulahoop.nixosModules.default
        {
          services.hulahoop = {
            enable = true;
            listen = "127.0.0.1";   # default; use a Tailscale address to reach it
            port = 9000;
            harnesses = [ /* agent CLIs for the runner's PATH */ ];
            # piPackage = pkgs.pi;   # sets HULAHOOP_PI_BIN
            # environment.FOO = "bar";
          };
        }
      ];
    };
  };
}
```

Options: `enable`, `package`, `user` / `group` (default `hulahoop`, created unless
set), `dataDir` (`/var/lib/hulahoop`), `listen` (`127.0.0.1`), `port` (`9000`),
`openFirewall` (`false`), `maxRuns` (`HULAHOOP_MAX_RUNS`), `harnesses`,
`agentSandbox` (`true`; `HULAHOOP_AGENT_SANDBOX`), `piPackage` (`HULAHOOP_PI_BIN`)
and `environment`. The service runs `hulahoop up`, restarts on
failure, can reach the Nix daemon (agents run `direnv allow` and enter each
repository's dev shell), and keeps its data in `dataDir`, owned by the service user,
across restarts and rebuilds. Connectors, agents, skills and `WORKFLOWS.md` live in the
database and are edited in the app; they are not declarative. `harnesses` are on the
runner's `PATH`, but inside a repository's dev shell that shell's `PATH` comes first,
so a CLI the dev shell also provides wins. Add to `harnesses` any program your
repositories' setup and format commands name and do not provide themselves (such as
`pkgs.just`). The module enables `programs.direnv` with `nix-direnv` and
points the service at it (`DIRENV_CONFIG=/etc/direnv`) so dev shells are cached; the bare
package cannot wire nix-direnv, so this holds only through the module. The flake follows
`nixos-unstable`, so a rebuild can move nixpkgs under you. `dataDir` is mode `0700`; whoever holds the service user's
access holds the server token and vault key. `x86_64-darwin` is not packaged:
nixpkgs 26.11 dropped it, so on an Intel Mac use the release tarball.

**Connect the desktop app.** Read the token on the server
(`sudo jq -r .token /var/lib/hulahoop/connection.json`) and paste the server URL
(for example `http://vps.tailnet:9000`) and the token into the app's connect screen.

**Security.**

- Do not expose the port to the internet. The app sends connector credentials over
  plain HTTP, guarded by one bearer token. Reach the server over Tailscale, or put a TLS
  reverse proxy (Caddy or nginx) in front and keep `listen` on loopback.
  `openFirewall` is off by default for that reason.
- A Cloudflare Tunnel also works and keeps `listen = "127.0.0.1"`. Run
  `cloudflared tunnel run --token …` as its own systemd unit and route a public
  hostname to `http://127.0.0.1:<port>`. Cloudflare proxies websockets, so
  `/graphql/ws` and the long-lived sign-in terminal stream pass through the tunnel. The
  free plan caps a request body at 100 MB, which limits artifact uploads.
  The hostname is public, so the bearer token is the only gate; add Cloudflare Access
  if you want a second one.
- Agents run as the service user, inside the runner's sandbox, which hides
  `dataDir` (the vault key, the database, the connection file) from them; see
  `docs/SANDBOX.md`. The sandbox needs unprivileged user namespaces.

## The macOS app

The app needs macOS 14 (Sonoma) or newer. The Rust toolchain in the flake builds its
standard library with a 14.0 deployment target, so linking against 12.0 prints
`was built for newer macOS version (14.0) than being linked (12.0)` and would promise
APIs macOS 12 does not have; `tauri.conf.json` pins `minimumSystemVersion` to the same
value rather than shipping that mismatch.

Releases after v0.0.51 are signed with an Apple Developer ID and notarized, so
macOS opens the app like any other. v0.0.51 and older are not: macOS refuses to
open those the first time. Right-click the app and choose Open, or run
`xattr -dr com.apple.quarantine /Applications/Hulahoop.app`.

A build you make yourself with `just bundle` is signed ad hoc, which is enough
to run it on the Mac that built it.

### Updates

The app looks for a newer release when it starts and every four hours after.
When it finds one, a line along the bottom of the window says "Version x is
available" with "Restart to update"; the app never restarts by itself, and
"Dismiss" hides the offer until the next launch. Before offering, it checks
that the server it is connected to offers what the new version needs; when it
does not, the line says "Version x needs a newer server" and the person decides.
An update waits while a run is active on the app's own server: the update
replaces that server too. The offer comes back by itself when the run ends.
When the app's own server does not answer, the line says so, since the app
could not check for an active run, and offers "Install anyway". Pre-releases
are never offered.

When the release has notes, the line also offers "What's new", which shows
them in a dialog with the same restart button. The first time the app starts
on the new version, the line says "Updated to x." once, with "What's new" and
"Dismiss". Later, "What's New" in the app's menu, under About, shows the
installed version's notes, or opens its release page when none were saved.

The first version with the updater is installed by hand once; it updates itself
from then on. A build without the updater's public key (`just bundle`,
`tauri dev`, a fork) never looks for updates.

For the maintainer: the updater signs each release with its own key pair,
separate from Apple's. Make one with
`pnpm --prefix apps/desktop tauri signer generate -w <file>`, which writes the
private key to `<file>` and the public key to `<file>.pub`, each as one base64
line. Then add to the repository the secrets `UPDATER_PRIVATE_KEY` (the whole
content of `<file>`) and `UPDATER_PRIVATE_KEY_PASSWORD` (the password given to
that command), and the variable `UPDATER_PUBLIC_KEY` (the whole content of
`<file>.pub`, copied as it is). That line decodes to
`untrusted comment: minisign public key …` followed by the key line; the
variable takes the encoded line, not that two-line text and not the key line
alone. A value in another form fails the release, which then publishes no
`latest.json`, rather than shipping an app that cannot update. Set both halves
or neither: the release fails when only one is set. Keep the private key safe:
if it is lost, installed apps can no longer update, and every one of them needs
a manual reinstall. The releases must be public, since the app reads
`latest.json` from the latest release without a token. To stop offering a
release, delete `latest.json` from it.

The release workflow runs on every pushed `v*` tag. When the release's page
already exists (a release made in Hulahoop), it adds its files to that page and
keeps the notes as they are, appending a Downloads part once; a tag pushed by
hand gets a page with a one-line text. It builds nothing when CI on the tagged
commit has not passed on a push: the run says why and leaves the page without
downloads. Rerun it once CI is green, or delete the page and the tag. When a
job is cancelled (the Mac job sometimes gets no machine), use "Re-run failed
jobs": the files already on the page are kept, and `latest.json`, GitHub's
"latest" and the `stable` branch only move once every file is there. A complete
release (one with `SHA256SUMS`) is not rebuilt; delete `SHA256SUMS` from its
page first.
