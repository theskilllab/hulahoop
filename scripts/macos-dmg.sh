#!/usr/bin/env bash
# Packs a built .app into a dmg with a link to /Applications beside it.
set -euo pipefail

APP="${1:?usage: macos-dmg <path/to/App.app> <path/to/out.dmg>}"
DMG="${2:?usage: macos-dmg <path/to/App.app> <path/to/out.dmg>}"

mkdir -p "$(dirname "$DMG")"
rm -f "$DMG"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "Hulahoop" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
rm -rf "$STAGE"
echo "built $DMG"
