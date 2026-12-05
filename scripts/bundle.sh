#!/usr/bin/env bash
# Builds the desktop bundle for one target triple, with `hulahoop` as its sidecar.
set -euo pipefail

TARGET="${1:?usage: bundle <target-triple>}"
cd "$(dirname "$0")/.."

# The app version follows the release tag, not tauri.conf.json, so the dmg and the
# bundle both say 0.0.12 while the release is v0.0.12.
VERSION=$(scripts/release-version.sh)
# The updater's public key is given by the release only; an app built without
# one never asks for an update (a local build, `tauri dev`, a fork).
# `--config` is a JSON merge patch, so the endpoint in tauri.conf.json stays.
PUBKEY="${HULAHOOP_UPDATER_PUBKEY:-}"
if [[ -n "$PUBKEY" ]]; then
  CONFIG=$(jq -cn --arg version "$VERSION" --arg pubkey "$PUBKEY" '{version: $version, plugins: {updater: {pubkey: $pubkey}}}')
else
  CONFIG=$(jq -cn --arg version "$VERSION" '{version: $version}')
fi

cargo build --release --target "$TARGET" -p hulahoop-cli

mkdir -p apps/desktop/src-tauri/binaries
cp "target/$TARGET/release/hulahoop" "apps/desktop/src-tauri/binaries/hulahoop-$TARGET"

pnpm --prefix apps/desktop install --frozen-lockfile

if [[ "$TARGET" == *apple-darwin ]]; then
  # The nix shell's linker is convenient and toxic: it records /nix/store paths
  # in the Mach-O, and then the app only starts on a machine with nix. Build the
  # app bundle, strip those paths, re-sign ad hoc, and make the dmg from the
  # result. A release signs it properly afterwards (scripts/macos-sign.sh).
  pnpm --prefix apps/desktop tauri build --target "$TARGET" --bundles app --config "$CONFIG"
  BUNDLE="apps/desktop/src-tauri/target/$TARGET/release/bundle"
  APP=$(find "$BUNDLE/macos" -maxdepth 1 -name '*.app' -print -quit)
  scripts/macos-fix-deps.sh "$APP"
  scripts/macos-dmg.sh "$APP" "$BUNDLE/dmg/Hulahoop_${VERSION}_${TARGET%%-*}.dmg"
else
  pnpm --prefix apps/desktop tauri build --target "$TARGET" --bundles app --config "$CONFIG"
fi
