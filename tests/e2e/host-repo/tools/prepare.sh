#!/bin/sh
# Stands in for a repository's prepare command. $1 is the Hulahoop data
# directory's connection file, which a run's sandbox must hide. $2 is a tool
# folder under the person's home, which a run reads only once it is approved.
#
# It "downloads" words.txt into two caches, the general one and a recorded
# variable's, and says whether a run before it already did. It writes nothing
# into the checkout, and a missing tool is said, never a failure: the test
# reads this output to tell what the run could see.
echo prepared
if [ -e "$1" ]; then
  echo "connection file: visible"
else
  echo "connection file: hidden"
fi

if [ -n "${2:-}" ]; then
  if [ -d "$2" ]; then
    echo "tool folder: visible"
  else
    echo "tool folder: hidden"
  fi
fi

if command -v e2e-tool >/dev/null 2>&1; then
  e2e-tool
else
  echo "e2e-tool: not on PATH"
fi

fetch() { # fetch <name> <folder>
  if [ -z "$2" ]; then
    echo "$1: not set"
  elif [ -f "$2/fetched-words.txt" ]; then
    echo "$1: already in the cache"
  else
    mkdir -p "$2" && cp words.txt "$2/fetched-words.txt" && echo "$1: fetched"
  fi
}
fetch XDG_CACHE_HOME "${XDG_CACHE_HOME:+$XDG_CACHE_HOME/e2e}"
fetch E2E_CACHE "${E2E_CACHE:-}"
