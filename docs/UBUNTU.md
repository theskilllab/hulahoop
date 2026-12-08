# Installing on Ubuntu without nix

Hulahoop runs on Ubuntu as one systemd service, as you, with no nix. This page
is for Ubuntu 24.04; another Linux with systemd works the same way. On NixOS,
use the module instead (see [NixOS](#nixos) below). On a Mac, the app carries
its own server.

## What you need first

- `bubblewrap`, `git` and `curl`:

  ```sh
  sudo apt-get install -y bubblewrap git curl
  ```

- Unprivileged user namespaces, which the sandbox needs and Ubuntu 23.10 and
  later refuse by default. [SANDBOX.md](SANDBOX.md#known-limits) says why. Allow
  them with `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`, and
  keep that across restarts by putting
  `kernel.apparmor_restrict_unprivileged_userns=0` in
  `/etc/sysctl.d/60-hulahoop-userns.conf` and running `sudo sysctl --system`.
  The setting is machine-wide: it applies to every program, not only to
  Hulahoop.

The install checks all three at the end and says what is missing. It changes
none of them itself.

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

The settings for user namespaces and the `bubblewrap`, `git` and `curl`
packages stay; undo them yourself if nothing else needs them.
