#!/usr/bin/env bash
# Uploads an .ipa to TestFlight with an App Store Connect API key and fails
# with the store's message when the upload is refused.
#
#   TESTFLIGHT_KEY_ID=… TESTFLIGHT_ISSUER_ID=… scripts/testflight-upload.sh <ipa>
#
# altool finds the key file itself, as AuthKey_<key id>.p8 under
# ~/.appstoreconnect/private_keys. Older altool versions have printed an error
# and still exited 0, so its output is read as well as its exit status.
# Exit: 0 uploaded, 1 refused, 2 usage.
set -uo pipefail

ipa="${1:-}"
if [[ -z "${TESTFLIGHT_KEY_ID:-}" || -z "${TESTFLIGHT_ISSUER_ID:-}" || ! -f "$ipa" ]]; then
  echo "usage: TESTFLIGHT_KEY_ID=… TESTFLIGHT_ISSUER_ID=… $0 <ipa>" >&2
  exit 2
fi

log="$(mktemp)"
trap 'rm -f "$log"' EXIT

xcrun altool --upload-app --type ios --file "$ipa" \
  --apiKey "$TESTFLIGHT_KEY_ID" --apiIssuer "$TESTFLIGHT_ISSUER_ID" 2>&1 | tee "$log"
status="${PIPESTATUS[0]}"

failing="$(grep -E '^ERROR:|UPLOAD FAILED' "$log" || true)"
if [[ "$status" -eq 0 && -z "$failing" ]]; then
  exit 0
fi
if [[ -z "$failing" ]]; then
  failing="$(tail -n 20 "$log")"
fi
# An annotation is one line: GitHub reads %25 as % and %0A as a line break.
failing="${failing//%/%25}"
echo "::error::TestFlight upload failed (altool exit $status):%0A${failing//$'\n'/%0A}"
exit 1
