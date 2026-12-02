#!/usr/bin/env bash
# Signs a built .app with a Developer ID, packs it into a dmg, and has Apple
# notarize the dmg, so macOS opens the app without a warning.
#
# It runs after `just bundle`, outside the nix shell: the shell puts its own
# SDK in front of Xcode's, and `notarytool` and `stapler` come with Xcode.
#
# Reads from the environment, so nothing secret is on a command line here:
#   SIGN_IDENTITY       "Developer ID Application: <name> (<team>)", in a
#                       keychain on the search list
#   NOTARY_KEY_PATH     the App Store Connect API key, a .p8 file
#   NOTARY_KEY_ID       that key's id
#   NOTARY_ISSUER       the issuer id it belongs to
set -euo pipefail

APP="${1:?usage: macos-sign <path/to/App.app> <path/to/out.dmg>}"
DMG="${2:?usage: macos-sign <path/to/App.app> <path/to/out.dmg>}"
: "${SIGN_IDENTITY:?SIGN_IDENTITY is not set}"
: "${NOTARY_KEY_PATH:?NOTARY_KEY_PATH is not set}"
: "${NOTARY_KEY_ID:?NOTARY_KEY_ID is not set}"
: "${NOTARY_ISSUER:?NOTARY_ISSUER is not set}"
cd "$(dirname "$0")/.."

# Notarization requires the hardened runtime and a signed timestamp on every
# executable, so each one is signed on its own. `--deep` is not used: Apple
# advises against it for signing, and it would not give nested code these
# options reliably.
sign() {
  codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$1"
}

MAIN=$(/usr/libexec/PlistBuddy -c "Print :CFBundleExecutable" "$APP/Contents/Info.plist")

# Inside out: a bundle's signature seals what is in it, so the libraries and
# the sidecar are signed before the app that carries them.
if [[ -d "$APP/Contents/Frameworks" ]]; then
  while IFS= read -r -d '' library; do
    echo "signing $library"
    sign "$library"
  done < <(find "$APP/Contents/Frameworks" -type f -print0)
fi
for binary in "$APP"/Contents/MacOS/*; do
  [[ "$(basename "$binary")" == "$MAIN" ]] && continue
  echo "signing $binary"
  sign "$binary"
done
echo "signing $APP"
sign "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

# The dmg made by `just bundle` holds the ad-hoc build; make it again from the
# signed app.
scripts/macos-dmg.sh "$APP" "$DMG"
codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG"

# Apple scans the dmg and everything in it. `--wait` returns when it has
# decided; a refusal prints the id to fetch the log with.
echo "notarizing $DMG"
RESULT=$(mktemp)
xcrun notarytool submit "$DMG" \
  --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" \
  --wait --output-format json | tee "$RESULT"
echo
if ! grep -q '"status" *: *"Accepted"' "$RESULT"; then
  ID=$(sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p' "$RESULT" | head -1)
  if [[ -n "$ID" ]]; then
    echo "Apple did not accept the build. Its log:" >&2
    xcrun notarytool log "$ID" \
      --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" >&2 || true
  fi
  exit 1
fi

# Stapling attaches Apple's ticket to the dmg, so it opens with no network.
xcrun stapler staple "$DMG"
echo "signed and notarized $DMG"
