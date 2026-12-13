#!/usr/bin/env bash
# Prints the version an iOS build carries: three integers, from the release tag.
#
#   HULAHOOP_VERSION=v0.3.0-rc1    a tag run, straight from github.ref_name
#   git describe --tags            a manual run: the nearest v* tag behind it
#
# Apple takes only three integers as a version, so a pre-release suffix is
# dropped (v0.3.0-rc1 ships as 0.3.0). Unlike release-version.sh there is no
# fallback to tauri.conf.json: an upload must never go out as 0.0.0.
# It works in the current directory, so it can be tried in any repository.
set -euo pipefail

read="${HULAHOOP_VERSION:-}"
if [[ -z "$read" ]]; then
  read=$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || true)
fi
if [[ -z "$read" ]]; then
  echo "ios-version: no HULAHOOP_VERSION and no v* tag behind this commit" >&2
  exit 1
fi

version="${read#v}"
version="${version%%[-+]*}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "ios-version: '$read' is not a version of three integers" >&2
  exit 1
fi
printf '%s\n' "$version"
