#!/usr/bin/env bash
# Installs Hulahoop on a Linux machine with systemd: downloads the release for
# this machine, checks it against the release's SHA256SUMS, and runs the
# `hulahoop install` inside it, which sets up the service. This script runs no
# sudo; `hulahoop install` prints each command it runs with sudo first.
#
#   curl -fsSL https://raw.githubusercontent.com/theskilllab/hulahoop/stable/scripts/install.sh | bash
#
# HULAHOOP_VERSION picks a release (v0.3.0), else the latest one is taken.
# HULAHOOP_RELEASE_URL names a directory holding the release assets instead,
# such as file:///tmp/dist for a build under test. Arguments are passed to
# `hulahoop install` (--listen ADDR, --port N, --refresh-path,
# --install-packages, --sandbox narrow|wide, --prerequisites-by-hand).
#
# The whole body is in `main`, called on the last line, so a download cut off
# half way runs nothing.
set -euo pipefail

RELEASES="https://github.com/theskilllab/hulahoop/releases"

fail() {
  echo "hulahoop install: $*" >&2
  exit 1
}

# The release triple for this machine.
triple() {
  local system machine
  system="$(uname -s)"
  machine="$(uname -m)"
  [ "$system" = Linux ] || fail "this script is for Linux, and this machine is $system; on a Mac the app carries its own server"
  case "$machine" in
    x86_64) echo x86_64-unknown-linux-gnu ;;
    aarch64 | arm64) echo aarch64-unknown-linux-gnu ;;
    *) fail "no release is built for $machine; docs/UBUNTU.md lists the machines there are" ;;
  esac
}

base_url() {
  if [ -n "${HULAHOOP_RELEASE_URL:-}" ]; then
    echo "${HULAHOOP_RELEASE_URL%/}"
  elif [ -n "${HULAHOOP_VERSION:-}" ]; then
    echo "$RELEASES/download/$HULAHOOP_VERSION"
  else
    echo "$RELEASES/latest/download"
  fi
}

main() {
  echo "This script runs no sudo; hulahoop install prints each sudo command before it runs it."
  local asset base work line status=0
  asset="hulahoop-$(triple).tar.gz"
  base="$(base_url)"
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # the directory is known now and must be removed whatever happens later
  trap "rm -rf '$work'" EXIT

  echo "downloading $base/$asset"
  curl -fsSL -o "$work/$asset" "$base/$asset"
  curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS"
  line="$(awk -v name="$asset" '$2 == name || $2 == "*" name' "$work/SHA256SUMS")"
  [ -n "$line" ] || fail "SHA256SUMS has no line for $asset"
  (cd "$work" && sha256sum -c --quiet - <<<"$line") || fail "$asset does not match its checksum in SHA256SUMS"

  mkdir -p "$work/release"
  tar -xzf "$work/$asset" -C "$work/release"
  "$work/release/hulahoop" install "$@" || status=$?
  exit "$status"
}

main "$@"
