#!/usr/bin/env bash
# The loop, sandbox on, against one repository per kind named on the command
# line: `host` (tests/e2e/host-repo, no flake, no justfile) and `flake`
# (fixtures/repo). `environments.sh host` proves Hulahoop works on a machine
# without nix; `environments.sh flake host` runs both side by side, so a change
# for one environment cannot quietly alter the other. Every run also onboards
# three repositories of its own: a Makefile one, a justfile one whose setup
# recipe is `bootstrap`, and one whose setup needs a person. Then `hulahoop
# doctor`.
#
# Without `flake` the script removes nix, direnv, just, pi and claude from PATH
# itself, so it fails on any machine, a nix one included, when one becomes a
# hard need.
#
# HULAHOOP_BIN names the binary to test; otherwise the workspace's is built.
set -euo pipefail

usage() { echo "usage: $0 <host|flake>..." >&2; exit 2; }
[ "$#" -ge 1 ] || usage
KINDS=("$@")
WITH_FLAKE=""
for kind in "${KINDS[@]}"; do
  case "$kind" in
    host) ;;
    flake) WITH_FLAKE=1 ;;
    *) usage ;;
  esac
done

cd "$(dirname "$0")/../.."
ROOT="$PWD"

if [ -n "${HULAHOOP_BIN:-}" ]; then
  BIN="$HULAHOOP_BIN"
else
  cargo build -q -p hulahoop-cli
  BIN="$ROOT/target/debug/hulahoop"
fi

# The tools a flake repository needs must not be what the host case leans on,
# and the agents here are fake, so no agent CLI is needed either: a machine
# without nix need not have pi or claude. Each sits in its own directory on a
# nix machine; a system directory that holds one is dropped whole, and the
# check below says if that cost a tool the script needs.
DROPPED=(nix direnv just pi claude)
drop_flake_tools() {
  local kept="" dir tool skip
  IFS=: read -ra dirs <<<"$PATH"
  for dir in "${dirs[@]}"; do
    skip=""
    for tool in "${DROPPED[@]}"; do
      if [ -x "$dir/$tool" ]; then skip=1; fi
    done
    [ -n "$skip" ] || kept="${kept:+$kept:}$dir"
  done
  export PATH="$kept"
  for tool in "${DROPPED[@]}"; do
    if command -v "$tool" >/dev/null 2>&1; then
      echo "$tool is still on PATH at $(command -v "$tool")" >&2
      exit 1
    fi
  done
  for tool in git jj curl jq; do
    command -v "$tool" >/dev/null 2>&1 || { echo "dropping ${DROPPED[*]} from PATH lost $tool" >&2; exit 1; }
  done
}
[ -n "$WITH_FLAKE" ] || drop_flake_tools

WORK="$(mktemp -d /tmp/hulahoop-env.XXXXXX)"
DATA="$WORK/data"
CONN="$DATA/connection.json"
mkdir -p "$DATA"
echo "work dir: $WORK"

# A tool installed under the person's home, the way many people install their
# language tools: the host repository's setup runs it only once an owner has
# approved the folder.
TOOLS="$(mktemp -d "$HOME/.hulahoop-e2e-tools.XXXXXX")"
mkdir -p "$TOOLS/bin"
printf '#!/bin/sh\necho "e2e-tool ran"\n' >"$TOOLS/bin/e2e-tool"
chmod +x "$TOOLS/bin/e2e-tool"

port() { jq -r .port "$CONN"; }
token() { jq -r .token "$CONN"; }
gql() {
  curl -sf -X POST "http://127.0.0.1:$(port)/graphql" \
    -H 'content-type: application/json' \
    -H "authorization: Bearer $(token)" \
    --data "$(jq -cn --arg q "$1" --argjson v "$2" '{query:$q, variables:$v}')"
}
fail() { echo "FAIL: $*" >&2; exit 1; }

stop_loop() {
  [ -n "${RUNNER_PID:-}" ] && kill "$RUNNER_PID" 2>/dev/null && wait "$RUNNER_PID" 2>/dev/null || true
  [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null && wait "$SERVER_PID" 2>/dev/null || true
  RUNNER_PID="" SERVER_PID=""
}
cleanup() {
  local code=$?
  stop_loop
  rm -rf "$TOOLS"
  if [ "$code" -ne 0 ]; then
    echo "kept $WORK for inspection" >&2
  else
    rm -rf "$WORK"
  fi
  exit "$code"
}
trap cleanup EXIT

# A git repository with a colocated jj one, as tests/e2e/loop.sh makes it.
make_repo() {
  local from="$1" to="$2"
  mkdir -p "$to"
  cp -r "$from/." "$to/"
  git -C "$to" init -q -b main
  git -C "$to" add -A
  git -C "$to" -c user.email=e2e@example.test -c user.name=e2e commit -qm "initial"
  ( cd "$to" && jj git init --colocate >/dev/null 2>&1 || true )
  ( cd "$to" && jj bookmark create main -r @- 2>/dev/null || jj bookmark set main -r @- )
  git -C "$to" config receive.denyCurrentBranch updateInstead
}

start_loop() {
  "$BIN" serve --data-dir "$DATA" >"$WORK/server.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 60); do [ -f "$CONN" ] && break; sleep 0.5; done
  [ -f "$CONN" ] || { cat "$WORK/server.log" >&2; fail "the server never wrote $CONN"; }
  HULAHOOP_TOKEN="$(token)" HULAHOOP_FAKE_SCRIPT="$ROOT/tests/e2e/fake_agent.sh" \
    "$BIN" runner --server "http://127.0.0.1:$(port)" --data-dir "$DATA" >"$WORK/runner.log" 2>&1 &
  RUNNER_PID=$!
}

WORKFLOW='# Workflows

## Backlog

Users: human
Next: To do

## To do

Users: ada
Next: In progress

## In progress

Users: bram
Next: In review - when the work is ready to read
Next: Blocked - when the agent needs a decision it cannot make itself

## Blocked

Users: human
Next: In progress - when the question is answered

## In review

Users: human
Next: Done - when the merge lands

## Done

Users: human
'

wait_preflight() {
  local project="$1" agent="$2" ok=""
  for _ in $(seq 1 600); do
    ok="$(gql 'query ($p: UUID!) { preflight(projectId: $p) { agentId ok } }' "{\"p\":\"$project\"}" \
      | jq -r --arg a "$agent" '(.data.preflight // [])[] | select(.agentId == $a) | .ok' | head -1)"
    [ "$ok" = "true" ] && return 0
    [ "$ok" = "false" ] && fail "preflight for agent $agent failed"
    sleep 1
  done
  fail "preflight for agent $agent never finished"
}

wait_review() {
  local issue="$1" seen=""
  for _ in $(seq 1 "${SLOW_WAIT:-600}"); do
    seen="$(gql 'query ($id: UUID!) { issue(id: $id) { status } }' "{\"id\":\"$issue\"}" | jq -r '.data.issue.status // "?"')"
    [ "$seen" = "in_review" ] && return 0
    case "$seen" in
      blocked|done|cancelled)
        gql 'query ($id: UUID!) { issue(id: $id) { runs { status error } comments(newestFirst: false) { body } } }' \
          "{\"id\":\"$issue\"}" >&2
        fail "task $issue stopped at $seen" ;;
    esac
    sleep 1
  done
  fail "task $issue stayed at $seen"
}

# The host repository's commands and cache variable are the owner's: they name
# this run's own files, which no onboarding could work out, and the onboarding
# run keeps what a person set.
record_commands() {
  local repo="$1" reply
  reply="$(gql 'mutation ($id: UUID!, $s: String!, $f: String!, $c: String!) { setRepoSettings(id: $id, setupCommand: $s, formatCommand: $f, cacheVariables: $c) { id cacheVariables } }' \
    "$(jq -cn --arg id "$repo" --arg s "sh tools/prepare.sh $CONN $TOOLS" --arg f "sh tools/tidy.sh $CONN" --arg c "E2E_CACHE" '{id:$id,s:$s,f:$f,c:$c}')" || true)"
  jq -e '.data.setRepoSettings.cacheVariables == "E2E_CACHE"' <<<"$reply" >/dev/null \
    || fail "recording the host repository's commands and cache variable: $reply"
}

# Waits until the repository `name` is onboarded, failing when its onboarding
# stops for a person.
wait_onboarded() {
  local name="$1" row=""
  for _ in $(seq 1 "${SLOW_WAIT:-600}"); do
    row="$(onboarding_row "$name")"
    jq -e '.onboardedAt != null' <<<"$row" >/dev/null 2>&1 && return 0
    if jq -e '.onboarding.status == "blocked"' <<<"$row" >/dev/null 2>&1; then
      gql 'query ($id: UUID!) { issue(id: $id) { runs { status error agentId } comments(newestFirst: false) { body } } }' \
        "$(jq -c '{id: .onboarding.issueId}' <<<"$row")" >&2
      fail "$name: the onboarding stopped: $row"
    fi
    sleep 1
  done
  fail "$name was never onboarded: $row"
}

onboarding_row() {
  gql 'query ($p: UUID!) { repos(projectId: $p) { name onboardedAt environment setupCommand formatCommand recordings { field setBy } onboarding { issueId issueKey status } } }' \
    "{\"p\":\"$PROJECT\"}" | jq -c --arg n "$1" '.data.repos[] | select(.name == $n)'
}

# Adds the repository `name` made from the files in `from`.
add_repo() {
  local name="$1" from="$2"
  make_repo "$from" "$WORK/$name"
  gql 'mutation ($p: UUID!, $n: String!, $url: String!) { addRepo(projectId: $p, name: $n, remoteUrl: $url) { id } }' \
    "$(jq -cn --arg p "$PROJECT" --arg n "$name" --arg url "$WORK/$name" '{p:$p,n:$n,url:$url}')" | jq -r '.data.addRepo.id'
}

# A fixture directory holding `file` with `text`, and a README.
fixture() {
  local dir="$WORK/fixtures/$1"
  mkdir -p "$dir"
  printf '# %s\n' "$1" >"$dir/README.md"
  printf '%b' "$3" >"$dir/$2"
  echo "$dir"
}

# Done when 1 and 4: a Makefile repository with no flake is recorded as the
# host with `make setup`, and a justfile whose recipe is `bootstrap` gets
# `just bootstrap`, each by its onboarding run with nobody asked.
assert_onboarded_unaided() {
  local row
  wait_onboarded make
  row="$(onboarding_row make)"
  echo "make: $row"
  jq -e '.environment == "host" and .setupCommand == "make setup" and .formatCommand == ""' <<<"$row" >/dev/null \
    || fail "make: recorded wrongly: $row"
  jq -e '[.recordings[] | .setBy] | all(. == "run")' <<<"$row" >/dev/null || fail "make: a person was involved: $row"
  wait_onboarded bootstrap
  row="$(onboarding_row bootstrap)"
  echo "bootstrap: $row"
  jq -e '.setupCommand == "just bootstrap"' <<<"$row" >/dev/null || fail "bootstrap: recorded wrongly: $row"
}

# Done when 2: the onboarding asks, its task waits in the Inbox, a second task
# in the repository has no run until the answer lets the onboarding finish.
assert_onboarding_asks() {
  local workspace="$1" row onboarding feature runs
  for _ in $(seq 1 "${SLOW_WAIT:-600}"); do
    row="$(onboarding_row needs)"
    jq -e '.onboarding.status == "blocked"' <<<"$row" >/dev/null 2>&1 && break
    sleep 1
  done
  jq -e '.onboarding.status == "blocked" and .onboardedAt == null' <<<"$row" >/dev/null || fail "needs: never asked: $row"
  onboarding="$(jq -r .onboarding.issueId <<<"$row")"
  feature="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "a feature while onboarding", body: "wait") { id } }' \
    "$(jq -cn --arg w "$workspace" --arg p "$PROJECT" --arg r "${REPOS[needs]}" '{w:$w,p:$p,r:$r}')" | jq -r '.data.createIssue.id')"
  gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$feature\"}" >/dev/null
  sleep 5
  runs="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status } } }' "{\"id\":\"$feature\"}" | jq -c '.data.issue.runs')"
  [ "$runs" = "[]" ] || fail "needs: a task started before the onboarding was answered: $runs"
  gql 'mutation ($id: UUID!, $a: String!) { resumeIssue(issueId: $id, answer: $a) { status } }' \
    "$(jq -cn --arg id "$onboarding" '{id:$id,a:"it is installed now"}')" >/dev/null
  wait_onboarded needs
  for _ in $(seq 1 "${SLOW_WAIT:-600}"); do
    runs="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status } } }' "{\"id\":\"$feature\"}" | jq -c '.data.issue.runs')"
    [ "$runs" != "[]" ] && return 0
    sleep 1
  done
  fail "needs: the waiting task never started after the onboarding"
}

repo_row() {
  gql 'query ($p: UUID!) { repos(projectId: $p) { id name environment setupCommand formatCommand cacheVariables recordings { field setBy } toolFolders { id path onPath why state } } }' \
    "{\"p\":\"$PROJECT\"}" | jq -c --arg n "$1" '.data.repos[] | select(.name == $n)'
}

# The first run, ada's, ran the setup and format commands; its logs show what
# the commands saw from inside the sandbox.
first_run_dir() {
  gql 'query ($id: UUID!) { issue(id: $id) { runs { status sandbox artifactDir agentId createdAt } } }' "{\"id\":\"$1\"}" \
    | jq -r --arg a "$ADA" '[.data.issue.runs[] | select(.agentId == $a)] | sort_by(.createdAt) | first | .artifactDir'
}

# The newest of ada's runs: on the host task, the one after the folder was
# approved.
last_run_dir() {
  gql 'query ($id: UUID!) { issue(id: $id) { runs { status sandbox artifactDir agentId createdAt } } }' "{\"id\":\"$1\"}" \
    | jq -r --arg a "$ADA" '[.data.issue.runs[] | select(.agentId == $a)] | sort_by(.createdAt) | last | .artifactDir'
}

wait_blocked() {
  local issue="$1" seen=""
  for _ in $(seq 1 "${SLOW_WAIT:-600}"); do
    seen="$(gql 'query ($id: UUID!) { issue(id: $id) { status } }' "{\"id\":\"$issue\"}" | jq -r '.data.issue.status // "?"')"
    [ "$seen" = "blocked" ] && return 0
    case "$seen" in
      in_review|done|cancelled)
        gql 'query ($id: UUID!) { issue(id: $id) { runs { status error } comments(newestFirst: false) { body } } }' \
          "{\"id\":\"$issue\"}" >&2
        fail "task $issue reached $seen without asking for the tool folder" ;;
    esac
    sleep 1
  done
  fail "task $issue never asked for the tool folder; it stayed at $seen"
}

assert_log_lacks() {
  local kind="$1" log="$2" unwanted="$3"
  [ -f "$log" ] || fail "$kind: no $log"
  if grep -qF "$unwanted" "$log"; then cat "$log" >&2; fail "$kind: $log has '$unwanted'"; fi
}

# Done when 3 and the first half of 5: before approval the run cannot read the
# folder, its tool is not on PATH, the folder waits for a person, and the
# first run fetched into both caches. Then the owner approves it.
asked_for_folder() {
  local issue="${ISSUES[host]}" row folder dir question
  wait_blocked "$issue"
  dir="$(first_run_dir "$issue")"
  assert_log host "$dir/setup.log" "tool folder: hidden"
  assert_log host "$dir/setup.log" "e2e-tool: not on PATH"
  assert_log host "$dir/setup.log" "XDG_CACHE_HOME: fetched"
  assert_log host "$dir/setup.log" "E2E_CACHE: fetched"
  row="$(repo_row host)"
  echo "host while blocked: $row"
  folder="$(jq -c --arg p "$TOOLS" '[.toolFolders[] | select(.path == $p)] | first // empty' <<<"$row")"
  [ -n "$folder" ] || fail "host: the folder $TOOLS was not recorded: $row"
  jq -e '.state == "pending" and .onPath == ["bin"]' <<<"$folder" >/dev/null \
    || fail "host: the folder is not pending with bin on PATH: $folder"
  question="$(gql 'query ($id: UUID!) { issue(id: $id) { comments(newestFirst: false) { body pinned } } }' "{\"id\":\"$issue\"}" \
    | jq -r '[.data.issue.comments[] | select(.pinned) | .body] | last // ""')"
  grep -qF "$TOOLS" <<<"$question" || fail "host: the pinned question does not name the folder: '$question'"
  gql 'mutation ($id: UUID!) { decideToolFolder(id: $id, approve: true) { id } }' \
    "$(jq -cn --arg id "$(jq -r .id <<<"$folder")" '{id:$id}')" \
    | jq -e '.data.decideToolFolder.id' >/dev/null || fail "host: approving the folder"
}

# The files the last head of `kind`'s task changes, read from its mirror.
head_files() {
  local kind="$1" issue="${ISSUES[$1]}" repo="${REPOS[$1]}" head files
  head="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { headRevision createdAt } } }' "{\"id\":\"$issue\"}" \
    | jq -r '[.data.issue.runs | sort_by(.createdAt)[] | .headRevision | select(. != null)] | last // ""')"
  [ -n "$head" ] || fail "$kind: no head revision"
  files="$(git -C "$DATA/mirrors/$repo" diff-tree --no-commit-id --name-only -r "$head" 2>/dev/null \
    || jj -R "$DATA/mirrors/$repo" --ignore-working-copy diff --name-only -r "$head")" \
    || fail "$kind: cannot read the head $head from the mirror"
  echo "$kind head $head changes: $(tr '\n' ' ' <<<"$files")" >&2
  [ -n "$files" ] || fail "$kind: the head $head changes no file"
  printf '%s\n' "$files"
}

# The fixtures ignore none of the runner's files, so a head that holds one
# leaked it. `.envrc` and `.direnv/` are what entering a flake writes.
assert_no_runner_files() {
  local kind="$1" files="$2"
  if grep -qE '^(\.hulahoop/|\.direnv/|\.envrc$|\.gitignore$)' <<<"$files"; then
    fail "$kind: the commit holds the runner's own files or a .gitignore: $files"
  fi
}

# Done when 6: the task's last head holds nothing setup downloaded, and what
# it downloaded is in the repository's cache.
assert_nothing_downloaded_committed() {
  local repo="${REPOS[host]}" files cached
  files="$(head_files host)"
  if grep -q 'fetched-words.txt' <<<"$files"; then fail "host: the commit holds a download: $files"; fi
  assert_no_runner_files host "$files"
  cached="$(find "$DATA/cache/$repo" -name fetched-words.txt 2>/dev/null | wc -l)"
  [ "$cached" -ge 2 ] || fail "host: the downloads are not under $DATA/cache/$repo"
}

assert_runs() {
  local kind="$1" issue="$2" runs
  runs="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status sandbox } } }' "{\"id\":\"$issue\"}" | jq -c '.data.issue.runs')"
  echo "$kind runs: $runs"
  [ "$(jq 'length' <<<"$runs")" -ge 1 ] || fail "$kind: no runs"
  jq -e 'all(.[]; .status == "succeeded")' <<<"$runs" >/dev/null || fail "$kind: a run did not succeed: $runs"
  jq -e 'all(.[]; .sandbox | test("^(bwrap|seatbelt):"))' <<<"$runs" >/dev/null || fail "$kind: a run was not sandboxed: $runs"
}

assert_log() {
  local kind="$1" log="$2" wanted="$3"
  [ -f "$log" ] || fail "$kind: no $(basename "$log") in the first run's artifacts"
  grep -qF "$wanted" "$log" || { cat "$log" >&2; fail "$kind: $(basename "$log") lacks '$wanted'"; }
}

assert_host() {
  local row dir
  row="$(repo_row host)"
  echo "host: $row"
  jq -e '.environment == "host"' <<<"$row" >/dev/null || fail "host was not recorded as host: $row"
  jq -e '.recordings[] | select(.field == "environment") | .setBy == "run"' <<<"$row" >/dev/null \
    || fail "host's environment was not recorded by a run: $row"
  jq -e --arg s "sh tools/prepare.sh $CONN $TOOLS" --arg f "sh tools/tidy.sh $CONN" \
    '.setupCommand == $s and .formatCommand == $f' <<<"$row" >/dev/null || fail "host's commands changed: $row"
  jq -e '[.recordings[] | select(.field == "setup" or .field == "format") | .setBy] == ["person","person"]' \
    <<<"$row" >/dev/null || fail "host's commands are not the person's: $row"
  assert_runs host "${ISSUES[host]}"
  dir="$(first_run_dir "${ISSUES[host]}")"
  assert_log host "$dir/setup.log" "prepared"
  assert_log host "$dir/setup.log" "connection file: hidden"
  assert_log host "$dir/format.log" "tidied"
  assert_log host "$dir/format.log" "connection file: hidden"
  # Done when 2: once approved, the setup reads the folder and runs its tool.
  dir="$(last_run_dir "${ISSUES[host]}")"
  assert_log host "$dir/setup.log" "tool folder: visible"
  assert_log host "$dir/setup.log" "e2e-tool ran"
  # Done when 5: a later run of the same repository downloads nothing again.
  assert_log host "$dir/setup.log" "XDG_CACHE_HOME: already in the cache"
  assert_log host "$dir/setup.log" "E2E_CACHE: already in the cache"
  assert_log_lacks host "$dir/setup.log" "fetched"
  assert_nothing_downloaded_committed
}

assert_flake() {
  local row dir files
  row="$(repo_row flake)"
  echo "flake: $row"
  jq -e '.environment == "flake" and .setupCommand == "just setup" and .formatCommand == ""' <<<"$row" >/dev/null \
    || fail "flake repository recorded wrongly: $row"
  assert_runs flake "${ISSUES[flake]}"
  dir="$(first_run_dir "${ISSUES[flake]}")"
  assert_log flake "$dir/setup.log" "fixture: nothing to provision"
  # Done when 1: a flake repository gets no tool folders from this.
  jq -e '.toolFolders == []' <<<"$row" >/dev/null || fail "flake has tool folders: $row"
  files="$(head_files flake)"
  assert_no_runner_files flake "$files"
}

assert_doctor() {
  local out code=0
  out="$(HULAHOOP_DATA="$DATA" "$BIN" doctor 2>&1)" || code=$?
  echo "$out"
  [ "$code" -eq 0 ] || fail "doctor exited $code"
  if [ -n "$WITH_FLAKE" ]; then
    grep -q '^ok    nix ' <<<"$out" || fail "doctor did not find nix"
    grep -q '^ok    direnv ' <<<"$out" || fail "doctor did not find direnv"
  elif awk '$2 == "nix" || $2 == "direnv" || $2 == "just" { found = 1 } END { exit !found }' <<<"$out"; then
    fail "doctor asked for nix, direnv or just"
  fi
}

main() {
  start_loop
  local workspace kind id
  workspace="$(gql 'mutation { createWorkspace(name: "environments") { id } }' '{}' | jq -r '.data.createWorkspace.id')"
  PROJECT="$(gql 'mutation ($w: UUID!) { createProject(workspaceId: $w, name: "Envs") { id } }' "{\"w\":\"$workspace\"}" \
    | jq -r '.data.createProject.id')"

  declare -gA REPOS ISSUES
  # The agents and the workflow come first: adding a repository starts its
  # onboarding at once, on the agent the workflow names first, and with no
  # such agent that task would stop for a person.
  local name ids=()
  for name in ada bram; do
    id="$(gql 'mutation ($w: UUID!, $n: String!) { createAgent(workspaceId: $w, name: $n, adapter: "fake", model: "fake") { id } }' \
      "{\"w\":\"$workspace\",\"n\":\"$name\"}" | jq -r '.data.createAgent.id')"
    if [ "$name" = ada ]; then ADA="$id"; fi
    ids+=("$id")
  done

  gql 'mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { errors } }' \
    "$(jq -cn --arg w "$workspace" --arg s "$WORKFLOW" '{w:$w,s:$s}')" \
    | jq -e '.data.setWorkflow.errors == []' >/dev/null || fail "the workflow was refused"

  for kind in "${KINDS[@]}"; do
    case "$kind" in
      host) make_repo "$ROOT/tests/e2e/host-repo" "$WORK/$kind" ;;
      flake) make_repo "$ROOT/fixtures/repo" "$WORK/$kind" ;;
    esac
    REPOS[$kind]="$(gql 'mutation ($p: UUID!, $n: String!, $url: String!) { addRepo(projectId: $p, name: $n, remoteUrl: $url) { id environment } }' \
      "$(jq -cn --arg p "$PROJECT" --arg n "$kind" --arg url "$WORK/$kind" '{p:$p,n:$n,url:$url}')" | jq -c '.data.addRepo')"
    jq -e '.environment == null' <<<"${REPOS[$kind]}" >/dev/null || fail "$kind has an environment before any run: ${REPOS[$kind]}"
    REPOS[$kind]="$(jq -r .id <<<"${REPOS[$kind]}")"
    if [ "$kind" = host ]; then record_commands "${REPOS[$kind]}"; fi
  done
  REPOS[make]="$(add_repo make "$(fixture make Makefile 'setup:\n\t@echo set up\ntest:\n\t@echo tested\n')")"
  REPOS[bootstrap]="$(add_repo bootstrap "$(fixture bootstrap justfile 'bootstrap:\n    @echo set up\n')")"
  REPOS[needs]="$(add_repo needs "$(fixture needs NEEDS-A-PERSON 'the setup needs e2e-missing-tool\n')")"
  for kind in "${KINDS[@]}"; do wait_onboarded "$kind"; done

  for id in "${ids[@]}"; do
    for kind in "${KINDS[@]}"; do
      gql 'mutation ($a: UUID!, $r: UUID!) { runPreflight(agentId: $a, repoId: $r) }' \
        "{\"a\":\"$id\",\"r\":\"${REPOS[$kind]}\"}" >/dev/null
      wait_preflight "$PROJECT" "$id"
    done
  done

  local title body
  for kind in "${KINDS[@]}"; do
    title="subtract two numbers" body="add subtract"
    if [ "$kind" = host ]; then
      title="needs a tool: subtract two numbers"
      body="$(printf 'add subtract\n\ntool folder: %s' "$TOOLS")"
    fi
    ISSUES[$kind]="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!, $t: String!, $b: String!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: $t, body: $b) { id } }' \
      "$(jq -cn --arg w "$workspace" --arg p "$PROJECT" --arg r "${REPOS[$kind]}" --arg t "$title" --arg b "$body" '{w:$w,p:$p,r:$r,t:$t,b:$b}')" \
      | jq -r '.data.createIssue.id')"
    gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"${ISSUES[$kind]}\"}" >/dev/null
  done
  assert_onboarded_unaided
  assert_onboarding_asks "$workspace"
  if [ -n "${ISSUES[host]:-}" ]; then asked_for_folder; fi
  for kind in "${KINDS[@]}"; do wait_review "${ISSUES[$kind]}"; done

  local before after
  before="$(for kind in "${KINDS[@]}"; do repo_row "$kind" | jq -r '.environment'; done)"
  for kind in "${KINDS[@]}"; do "assert_$kind"; done
  after="$(for kind in "${KINDS[@]}"; do repo_row "$kind" | jq -r '.environment'; done)"
  [ "$before" = "$after" ] || fail "an environment changed after the tasks were in review: $before then $after"

  stop_loop
  assert_doctor
  echo "environments ${KINDS[*]}: all green"
}

main
