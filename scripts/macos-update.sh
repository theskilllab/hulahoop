#!/usr/bin/env bash
# Makes the app's update from the signed, notarized app: a tar.gz of
# Hulahoop.app, its updater signature, and the latest.json that points at it.
# It runs after signing because the archive has to carry the signed app; that
# is why Tauri's own `createUpdaterArtifacts` is not used.
#
# Reads from the environment, so nothing secret is on a command line here:
#   TAURI_SIGNING_PRIVATE_KEY           the updater's private key (not Apple's)
#   TAURI_SIGNING_PRIVATE_KEY_PASSWORD  its password
#   UPDATER_PUBLIC_KEY                  the public half built into the app
#   TAG, GITHUB_REPOSITORY              where the release's assets are served
set -euo pipefail

APP="${1:?usage: macos-update <path/to/Hulahoop.app> <out-dir>}"
OUT="${2:?usage: macos-update <path/to/Hulahoop.app> <out-dir>}"
: "${TAURI_SIGNING_PRIVATE_KEY:?TAURI_SIGNING_PRIVATE_KEY is not set}"
: "${UPDATER_PUBLIC_KEY:?UPDATER_PUBLIC_KEY is not set}"
: "${TAG:?TAG is not set}"
: "${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
cd "$(dirname "$0")/.."

VERSION=$(scripts/release-version.sh)
ARCHIVE_NAME="Hulahoop_${VERSION}_aarch64.app.tar.gz"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
ARCHIVE="$OUT/$ARCHIVE_NAME"

# The updater drops the archive's first path component, so Hulahoop.app must be
# its one top directory. COPYFILE_DISABLE keeps macOS's ._ files out of it.
COPYFILE_DISABLE=1 tar -czf "$ARCHIVE" -C "$(dirname "$APP")" "$(basename "$APP")"

# What a person's Mac unpacks must still carry a valid signature.
CHECK=$(mktemp -d)
trap 'rm -rf "$CHECK"' EXIT
tar -xzf "$ARCHIVE" -C "$CHECK"
codesign --verify --deep --strict --verbose=2 "$CHECK/$(basename "$APP")"

pnpm --prefix apps/desktop tauri signer sign "$ARCHIVE"

node apps/desktop/scripts/update-manifest.mjs \
  --version "$VERSION" \
  --url "https://github.com/$GITHUB_REPOSITORY/releases/download/$TAG/$ARCHIVE_NAME" \
  --sig "$ARCHIVE.sig" \
  --pubkey "$UPDATER_PUBLIC_KEY" \
  --out "$OUT/latest.json"
