#!/usr/bin/env bash
# Packs the hulahoop binary for one target triple. One executable covers the
# server, the runner, and the CLI: a host runs `hulahoop up`, the desktop bundles
# the same file as its sidecar. A Linux tarball also carries `tools/jj`, which
# every run needs and most machines do not have; the binary puts that `tools`
# directory first on its own PATH.
set -euo pipefail

cd "$(dirname "$0")/.."

# The jj a Linux release ships, and the sha256 of each upstream archive.
JJ_VERSION=0.47.1
declare -A JJ_SHA256=(
  [x86_64]=d4b657f622ee50929c8916466dfa3d6a6c17a0a32b50e7b2c793707ec9ebcad7
  [aarch64]=0f300e1576de8dabe0a9dedf0b87ae44f8accea5cf54d9a342a51061c1fb1bcd
)

# No argument means "this machine's triple", which is the only case a release leg
# builds: the dev shell carries the host's standard library, not a cross one.
HOST=$(rustc -vV | awk '/^host:/ {print $2}')
TARGET="${1:-$HOST}"

# Fetches the pinned jj for `arch` into target/, once, and unpacks its binary
# and licence into `into`. A download whose checksum differs stops the build.
fetch_jj() {
  local arch="$1" into="$2"
  local name="jj-v$JJ_VERSION-$arch-unknown-linux-musl.tar.gz"
  local archive="target/jj/$name"
  mkdir -p target/jj
  if ! echo "${JJ_SHA256[$arch]}  $archive" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL -o "$archive.part" "https://github.com/jj-vcs/jj/releases/download/v$JJ_VERSION/$name"
    mv "$archive.part" "$archive"
  fi
  echo "${JJ_SHA256[$arch]}  $archive" | sha256sum -c - >&2 || {
    echo "the jj download $archive does not match its pinned checksum" >&2
    exit 1
  }
  local unpacked
  unpacked="$(mktemp -d)"
  tar -xzf "$archive" -C "$unpacked" ./jj ./LICENSE
  mkdir -p "$into/tools"
  install -m 0755 "$unpacked/jj" "$into/tools/jj"
  install -m 0644 "$unpacked/LICENSE" "$into/tools/jj.LICENSE"
  rm -rf "$unpacked"
}

if [[ "$TARGET" == "$HOST" ]]; then
  cargo build --release -p hulahoop-cli
  OUT="target/release"
else
  cargo build --release --target "$TARGET" -p hulahoop-cli
  OUT="target/$TARGET/release"
fi

mkdir -p dist
if [[ "$TARGET" == *-linux-* ]]; then
  PACK="target/pack/$TARGET"
  rm -rf "$PACK"
  mkdir -p "$PACK"
  cp "$OUT/hulahoop" "$PACK/hulahoop"
  fetch_jj "${TARGET%%-*}" "$PACK"
  tar -czf "dist/hulahoop-$TARGET.tar.gz" -C "$PACK" hulahoop tools/jj tools/jj.LICENSE
else
  tar -czf "dist/hulahoop-$TARGET.tar.gz" -C "$OUT" hulahoop
fi
tar -tzf "dist/hulahoop-$TARGET.tar.gz"
echo "built dist/hulahoop-$TARGET.tar.gz"
