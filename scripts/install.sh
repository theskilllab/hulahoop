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
# HULAHOOP_INSTALL_STEP runs one step of the install instead, for
# `hulahoop update`, in the existing directory HULAHOOP_INSTALL_DIR:
#   check   downloads SHA256SUMS, VERSION and SHA256SUMS.sig, and checks VERSION
#   fetch   does what check does, then downloads the asset and checks it
#   unpack  unpacks the fetched asset into HULAHOOP_INSTALL_DIR/release
# A step prints nothing when it succeeds, removes nothing and runs no
# `hulahoop install`; it runs on a Mac too, and on bash 3.2.
#
# The whole body is in `main`, called on the last line, so a download cut off
# half way runs nothing.
set -euo pipefail

RELEASES="https://github.com/theskilllab/hulahoop/releases"
STEPS="check, fetch, unpack"

fail() {
  if [ -n "${HULAHOOP_INSTALL_STEP:-}" ]; then
    echo "hulahoop update: $*" >&2
  else
    echo "hulahoop install: $*" >&2
  fi
  exit 1
}

# The release triple for this machine. Only a step takes a Mac: there the
# server is updated in place, while a fresh install on a Mac comes with the app.
triple() {
  local system machine
  system="$(uname -s)"
  machine="$(uname -m)"
  if [ "$system" = Darwin ] && [ -n "${HULAHOOP_INSTALL_STEP:-}" ]; then
    case "$machine" in
      arm64 | aarch64) echo aarch64-apple-darwin ;;
      *) fail "no release is built for a Mac on $machine" ;;
    esac
    return
  fi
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

# download BASE DIR NAME
download() {
  curl -fsSL -o "$2/$3" "$1/$3"
}

# A Mac has shasum and no sha256sum.
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$@"
  else
    shasum -a 256 "$@"
  fi
}

# checked DIR NAME: NAME in DIR matches its line in DIR/SHA256SUMS.
checked() {
  local line
  line="$(awk -v name="$2" '$2 == name || $2 == "*" name' "$1/SHA256SUMS")"
  [ -n "$line" ] || fail "SHA256SUMS has no line for $2"
  (cd "$1" && sha256 -c --quiet - <<<"$line") || fail "$2 does not match its checksum in SHA256SUMS"
}

# unpack DIR ASSET
unpack() {
  mkdir -p "$1/release"
  tar -xzf "$1/$2" -C "$1/release"
}

# check BASE DIR
check_release() {
  download "$1" "$2" SHA256SUMS || fail "could not download SHA256SUMS from $1"
  download "$1" "$2" VERSION || fail "$1 has no VERSION; this release is older than hulahoop update"
  download "$1" "$2" SHA256SUMS.sig || fail "this release is not signed: $1 has no SHA256SUMS.sig"
  checked "$2" VERSION
}

# step NAME [ARGS]
step() {
  local name="$1" dir="${HULAHOOP_INSTALL_DIR:-}" base asset
  shift
  [ -d "$dir" ] || fail "HULAHOOP_INSTALL_DIR is not a directory: $dir"
  [ "$#" -eq 0 ] || fail "a step takes no arguments"
  base="$(base_url)"
  case "$name" in
    check)
      check_release "$base" "$dir"
      ;;
    fetch)
      asset="hulahoop-$(triple).tar.gz"
      check_release "$base" "$dir"
      download "$base" "$dir" "$asset" || fail "could not download $asset from $base"
      checked "$dir" "$asset"
      ;;
    unpack)
      asset="hulahoop-$(triple).tar.gz"
      [ -f "$dir/$asset" ] || fail "$asset is not in $dir; run the fetch step first"
      unpack "$dir" "$asset"
      ;;
    *) fail "unknown step $name; one of $STEPS" ;;
  esac
}

main() {
  if [ -n "${HULAHOOP_INSTALL_STEP:-}" ]; then
    step "$HULAHOOP_INSTALL_STEP" "$@"
    return
  fi
  echo "This script runs no sudo; hulahoop install prints each sudo command before it runs it."
  local asset base work status=0
  asset="hulahoop-$(triple).tar.gz"
  base="$(base_url)"
  work="$(mktemp -d)"
  # shellcheck disable=SC2064 # the directory is known now and must be removed whatever happens later
  trap "rm -rf '$work'" EXIT

  echo "downloading $base/$asset"
  download "$base" "$work" "$asset"
  download "$base" "$work" SHA256SUMS
  checked "$work" "$asset"

  unpack "$work" "$asset"
  "$work/release/hulahoop" install "$@" || status=$?
  exit "$status"
}

main "$@"
