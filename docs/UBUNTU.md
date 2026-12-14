# Installing on Ubuntu without nix

Hulahoop runs on Ubuntu as one systemd service, as you, with no nix. This page
is for Ubuntu 24.04; another Linux with systemd works the same way. On NixOS,
use the module instead (see [NixOS](#nixos) below). On a Mac, the app carries
its own server.

## What the install asks, and why

You need `curl` to fetch the install script, and nothing else first. Before
it changes anything, `hulahoop install` checks for three things a run needs.
For each one missing it says what is missing, why Hulahoop needs it and the
exact command it would run, then asks `[y/N]`. On a yes it prints the command
and runs it with `sudo`; on a no it runs nothing, prints the command again for
later and says what will not work until then. A machine that has everything is
asked nothing.

- **`git`.** Hulahoop fetches your repositories and pushes each task's branch
  with git.
- **`bubblewrap`.** Every agent run happens inside a sandbox, so an agent can
  touch only the files of its own task. bubblewrap (the bwrap program) is what
  builds that sandbox.

  Both are one question and one command,
  `sudo apt-get install -y bubblewrap git`, naming only what is missing.
- **A sandbox that starts.** The sandbox is built from a Linux feature called
  user namespaces, which lets an ordinary program give what it starts a
  private view of the machine. Ubuntu 23.10 and later refuse that to any
  program without an AppArmor profile that allows it.

  This is asked on its own, and only when bubblewrap cannot start a sandbox
  (older Ubuntu and Debian are asked nothing). There are two ways, and the
  narrow one is offered first:

  1. **Allow bubblewrap only (recommended).** A small AppArmor profile,
     `/etc/apparmor.d/hulahoop-bwrap`, lets the `bwrap` program the service
     runs create user namespaces; it is loaded now and at every start.
     Ubuntu's protection stays on for every other program. What it opens:
     bubblewrap is a general tool, so another program on this machine could
     run it to the same effect.
  2. **Switch the protection off for the whole machine.** Offered when the
     narrow way is declined, cannot be applied or does not make the sandbox
     start. It writes `/etc/sysctl.d/60-hulahoop-userns.conf` with
     `kernel.apparmor_restrict_unprivileged_userns=0`. What it opens: every
     program on this machine may create user namespaces, as on Ubuntu before
     23.10 and on Debian.

  After either, the install starts a real sandbox to prove it works. If the
  narrow way does not help, it takes the profile back before offering the
  wide one.

The questions are read from the terminal, so they work with `curl … | bash`.
To answer ahead, or where there is no terminal, pass:

- `--install-packages`: yes to the package question;
- `--sandbox narrow` or `--sandbox wide`: the way to let the sandbox start
  (`narrow` never falls back to `wide` by itself);
- `--prerequisites-by-hand`: change none of it; the install still explains
  and prints the commands, so you can run them yourself (see
  [By hand](#by-hand)).

Without a terminal and without these flags, the install changes none of it,
says what is missing, sets up the service and ends with an error. On a
distribution without `apt-get`, it says what is missing and why, gives no
package command, and leaves the packages to you.

Nothing has to be added to the repository you work on, not even a line in its
`.gitignore`: the runner keeps its own files out of commits by itself.

## Install

Run this as yourself, not as root:

```sh
curl -fsSL https://raw.githubusercontent.com/theskilllab/hulahoop/stable/scripts/install.sh | bash
```

The script downloads the release for your machine (x86_64 or arm64), checks it
against the release's `SHA256SUMS`, and runs `hulahoop install` from it. The
script runs no `sudo` itself. `hulahoop install` asks `sudo` for each command
that needs root, and prints the command before it runs it. On a new machine
those are:

```sh
sudo install -D -m 0755 <download>/hulahoop /usr/local/lib/hulahoop/hulahoop
sudo install -D -m 0755 <download>/tools/jj /usr/local/lib/hulahoop/tools/jj
sudo install -D -m 0644 <download>/tools/jj.LICENSE /usr/local/lib/hulahoop/tools/jj.LICENSE
sudo ln -sfn /usr/local/lib/hulahoop/hulahoop /usr/local/bin/hulahoop
sudo install -D -m 0644 ~/.local/share/hulahoop/install/hulahoop.service /etc/systemd/system/hulahoop.service
sudo systemctl daemon-reload
sudo systemctl enable hulahoop.service
sudo systemctl start hulahoop.service
```

What goes where:

- `/usr/local/lib/hulahoop/hulahoop`: the one binary, the server, the runner
  and the CLI.
- `/usr/local/lib/hulahoop/tools/jj`: the `jj` every run needs, the version the
  release was tested with. Hulahoop finds it there; your own `jj`, if you have
  one, is left alone.
- `/usr/local/bin/hulahoop`: a link, so `hulahoop` is on your PATH. No shell
  start-up file is touched.
- `/etc/systemd/system/hulahoop.service`: the service. It runs as you, starts
  at boot and restarts when it stops.
- `~/.local/share/hulahoop`: your tasks, the database and the token.

To pin a version, set `HULAHOOP_VERSION` (for example `v0.3.0`) for `bash`:
`curl -fsSL <address> | HULAHOOP_VERSION=v0.3.0 bash`.

## By hand

What the install does, for a person who wants to run it themselves
(`--prerequisites-by-hand`):

```sh
sudo apt-get install -y bubblewrap git
```

The narrow way, for the `bwrap` the service runs:

```sh
bwrap="$(readlink -f "$(command -v bwrap)")"
printf 'abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile hulahoop-bwrap %s flags=(unconfined) {\n  userns,\n}\n' "$bwrap" \
  | sudo tee /etc/apparmor.d/hulahoop-bwrap
sudo apparmor_parser -r /etc/apparmor.d/hulahoop-bwrap
```

Or the wide way:

```sh
echo kernel.apparmor_restrict_unprivileged_userns=0 | sudo tee /etc/sysctl.d/60-hulahoop-userns.conf
sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
```

`bwrap --ro-bind / / --unshare-pid true` succeeds once a sandbox can start.

## The address and the first owner

The install ends by printing the address to open, `http://127.0.0.1:9000` by
default. Make the first owner with:

```sh
hulahoop user setup-link
```

and open the link it prints. The token the desktop app asks for is in
`~/.local/share/hulahoop/connection.json` (`jq -r .token` on that file). Then
`hulahoop doctor` checks the machine.

## Agent CLIs and `service.env`

The service runs with the PATH of the shell that first ran the install, so it
finds the agent CLIs (`claude`, `pi`) that shell finds. A run's sandbox shows
the agent CLI it runs, wherever it is installed
([SANDBOX.md](SANDBOX.md)).

Other settings go in `~/.config/hulahoop/service.env`, one `NAME=value` per
line, such as `HULAHOOP_MAX_RUNS=2` or `HULAHOOP_PI_BIN=/usr/local/bin/pi`. The
install never creates this file; after changing it, run
`sudo systemctl restart hulahoop.service`. Do not edit the unit itself: the
next install writes it again.

## Running it again

Running `hulahoop install` again changes only what differs and says
`nothing to change` when nothing does. It keeps the recorded PATH, address and
port unless you name them:

- `--refresh-path` records the PATH of the shell you run it from, for example
  after installing an agent CLI somewhere new;
- `--listen ADDR` sets the address, such as `0.0.0.0` or a Tailscale address
  (keep the port off the internet: see [INSTALL.md](INSTALL.md));
- `--port N` sets the port.

The download script passes these on: `curl -fsSL <address> | bash -s -- --port 9100`.

To move to a newer release, use `hulahoop update` (see [Updating](#updating)).

## Updating

`hulahoop update --check` prints the installed release and the latest one,
and changes nothing.

`hulahoop update` installs the latest release:

- it checks the release's signature against the key built into this binary,
  and the downloaded asset's checksum against the signed `SHA256SUMS`; a
  download that does not verify is never installed;
- it never starts while a run is active: it names the task and stops. With
  `hulahoop update --wait` it waits until nothing is active instead, and holds
  the queue only while it swaps;
- it asks for `sudo` once, before it holds the queue, and runs the new
  release's `hulahoop install`, which restarts the service;
- it keeps the version it replaced in `~/.local/share/hulahoop/install/previous`
  and, when the new version does not answer within a minute, puts that one
  back and fails, pointing to `journalctl -u hulahoop.service`.

Run it as yourself, not as root.

## Adding a flake repository later

None of this needs nix. A repository that uses a nix flake for its tools does:
install nix and direnv, then run `hulahoop doctor`, which says what is still
missing.

## NixOS

`hulahoop install` refuses to run on NixOS. Use the module,
`services.hulahoop`, as [INSTALL.md](INSTALL.md#installing-with-nix) describes.

## Remove

These commands stop the service and remove everything the install put in
place. The last one also removes your tasks, the database and the token.

<!-- removal:start -->
```sh
sudo systemctl disable --now hulahoop.service
sudo rm -f /etc/systemd/system/hulahoop.service
sudo systemctl daemon-reload
sudo rm -rf /usr/local/lib/hulahoop /usr/local/bin/hulahoop
# Your tasks, the database and the token. Leave this line out to keep them.
rm -rf ~/.local/share/hulahoop ~/.config/hulahoop
```
<!-- removal:end -->

The `bubblewrap` and `git` packages and the way the sandbox was let start
stay; undo them yourself if nothing else needs them. The narrow way:
`sudo apparmor_parser -R /etc/apparmor.d/hulahoop-bwrap` then
`sudo rm /etc/apparmor.d/hulahoop-bwrap`. The wide way:
`sudo rm /etc/sysctl.d/60-hulahoop-userns.conf` then
`sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=1`.
