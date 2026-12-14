#!/usr/bin/env bash
# Hulahoop installed as a service on a machine without nix, as a person on
# Ubuntu installs it: the download script takes the build under test from
# <dist dir>, the service finishes a task with the fake agent in a repository
# with no flake, a second install changes nothing, `hulahoop update` brings
# it to a newer release, and the removal steps of docs/UBUNTU.md, run as
# written, leave nothing behind.
#
#   bash tests/e2e/installed.sh <dist dir> <newer dist dir>
#
# <dist dir> holds the Linux tarballs and their SHA256SUMS. <newer dist dir>
# holds a release stamped 9.9.9: its tarballs, VERSION, a SHA256SUMS signed
# into SHA256SUMS.sig, and update.key, the public key it was signed with. Both
# are required. This installs a system service with sudo, so it runs only
# where CI=true or HULAHOOP_E2E_INSTALL=1 says it may: CI's `without-nix` job.
set -euo pipefail

if [ "${CI:-}" != true ] && [ "${HULAHOOP_E2E_INSTALL:-}" != 1 ]; then
  echo "installed.sh installs Hulahoop as a system service with sudo, and removes it again." >&2
  echo "Run it on a throwaway machine with HULAHOOP_E2E_INSTALL=1 (CI sets CI=true)." >&2
  exit 2
fi
[ "$#" -eq 2 ] || { echo "usage: $0 <dist dir> <newer dist dir>" >&2; exit 2; }
DIST="$(cd "$1" && pwd)"
NEWER="$(cd "$2" && pwd)"

cd "$(dirname "$0")/../.."
ROOT="$PWD"
LOGS="$(mktemp -d /tmp/hulahoop-installed-logs.XXXXXX)"
DATA="$HOME/.local/share/hulahoop"
CONN="$DATA/connection.json"
UNIT=hulahoop.service
INSTALLED=/usr/local/lib/hulahoop

fail() { echo "FAIL: $*" >&2; exit 1; }

on_exit() {
  local code=$?
  if [ "$code" -ne 0 ]; then
    for log in "$LOGS"/*.log; do
      [ -f "$log" ] && { echo "== $log" >&2; cat "$log" >&2; }
    done
    sudo journalctl -u hulahoop.service --no-pager -n 200 >&2 || true
  fi
  exit "$code"
}
trap on_exit EXIT

url() { jq -r .url "$CONN"; }
token() { jq -r .token "$CONN"; }
gql() {
  curl -sf -X POST "$(url)/graphql" \
    -H 'content-type: application/json' \
    -H "authorization: Bearer $(token)" \
    --data "$(jq -cn --arg q "$1" --argjson v "$2" '{query:$q, variables:$v}')"
}

# Waits up to `seconds` for `command...` to succeed.
wait_for() {
  local seconds="$1"
  shift
  for _ in $(seq 1 "$seconds"); do
    "$@" >/dev/null 2>&1 && return 0
    sleep 1
  done
  return 1
}

# Runs `command...` with its output in the log `name`, echoed, and fails
# unless it exits 0.
logged() {
  local name="$1"
  shift
  local code=0
  "$@" >"$LOGS/$name.log" 2>&1 || code=$?
  cat "$LOGS/$name.log"
  [ "$code" -eq 0 ] || fail "$name exited $code"
}

install_script() {
  HULAHOOP_RELEASE_URL="file://$DIST" bash "$ROOT/scripts/install.sh" "$@"
}

PROFILE=/etc/apparmor.d/hulahoop-bwrap
SYSCTL_FILE=/etc/sysctl.d/60-hulahoop-userns.conf
SETTING=/proc/sys/kernel/apparmor_restrict_unprivileged_userns

sandbox_starts() { bwrap --ro-bind / / --unshare-pid true; }

# The fake agent the service runs, named before the service first starts.
service_env() {
  mkdir -p "$HOME/.config/hulahoop"
  echo "HULAHOOP_FAKE_SCRIPT=$ROOT/tests/e2e/fake_agent.sh" >"$HOME/.config/hulahoop/service.env"
}

# The flag that changes nothing: the install explains, prints the package
# command, ends with an error and leaves the machine's prerequisites alone.
by_hand() {
  local code=0
  install_script --prerequisites-by-hand >"$LOGS/by-hand.log" 2>&1 || code=$?
  cat "$LOGS/by-hand.log"
  [ "$code" -ne 0 ] || fail "an install by hand on a machine without bubblewrap exited 0"
  grep -q 'sudo apt-get install -y bubblewrap' "$LOGS/by-hand.log" || fail "the by-hand install printed no package command"
  if command -v bwrap >/dev/null 2>&1; then fail "the by-hand install installed bubblewrap"; fi
  [ ! -e "$PROFILE" ] || fail "the by-hand install wrote $PROFILE"
  [ ! -e "$SYSCTL_FILE" ] || fail "the by-hand install wrote $SYSCTL_FILE"
}

# Done when 2: the download script leaves Hulahoop running as a service for
# this user, from the build under test.
first_install() {
  if command -v nix >/dev/null 2>&1; then fail "this machine has nix at $(command -v nix)"; fi
  logged install-1 install_script --install-packages --sandbox narrow
  grep -q '^sudo ' "$LOGS/install-1.log" || fail "the first install printed no sudo command"
  [ "$(systemctl is-active "$UNIT")" = active ] || fail "$UNIT is not active"
  [ "$(systemctl is-enabled "$UNIT")" = enabled ] || fail "$UNIT is not enabled"
  [ "$(systemctl show -p User --value "$UNIT")" = "$(id -un)" ] || fail "$UNIT does not run as $(id -un)"
  [ -f "$CONN" ] || fail "no $CONN"
  curl -sf "$(url)/health" >/dev/null || fail "$(url)/health does not answer"
  command -v bwrap >/dev/null || fail "the install did not install bubblewrap"
  [ -f "$PROFILE" ] || fail "the install did not write $PROFILE"
  [ "$(cat "$SETTING")" = 1 ] || fail "the narrow way changed the machine-wide setting"
  [ ! -e "$SYSCTL_FILE" ] || fail "the narrow way wrote $SYSCTL_FILE"
  sandbox_starts || fail "no sandbox starts after the narrow way"
}

# Done when 3: the profile is loaded at every start, as the boot-time loader
# reads the same directory a reload does.
survives_a_reload() {
  sudo apparmor_parser -R "$PROFILE"
  if sandbox_starts 2>/dev/null; then fail "a sandbox starts without the profile, so this proves nothing"; fi
  sudo systemctl reload apparmor.service
  sandbox_starts || fail "the profile was not loaded again by apparmor.service"
}

# Done when 3: doctor passes, finds the bundled jj, and asks for nothing only
# a flake repository needs.
assert_doctor() {
  local name="$1"
  logged "$name" hulahoop doctor
  grep -q '^ok    jj ' "$LOGS/$name.log" || fail "doctor did not find jj"
  if awk '$2 == "nix" || $2 == "direnv" || $2 == "just" { found = 1 } END { exit !found }' "$LOGS/$name.log"; then
    fail "doctor asked for nix, direnv or just"
  fi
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

repo_row() {
  gql 'query ($p: UUID!) { repos(projectId: $p) { id name environment onboardedAt recordings { field setBy } onboarding { status } } }' \
    "{\"p\":\"$PROJECT\"}" | jq -c '.data.repos[] | select(.name == "host")'
}

onboarded() { jq -e '.onboardedAt != null' <<<"$(repo_row)"; }
preflight_ok() {
  gql 'query ($p: UUID!) { preflight(projectId: $p) { agentId ok } }' "{\"p\":\"$PROJECT\"}" \
    | jq -e --arg a "$1" '(.data.preflight // [])[] | select(.agentId == $a) | .ok == true'
}
issue_status() {
  gql 'query ($id: UUID!) { issue(id: $id) { status } }' "{\"id\":\"$ISSUE\"}" | jq -r '.data.issue.status // "?"'
}
in_review() { [ "$(issue_status)" = in_review ]; }

# A repository with no flake, made with git alone, as a person's would be.
make_repo() {
  local repo
  repo="$(mktemp -d /tmp/hulahoop-installed-repo.XXXXXX)/host"
  mkdir -p "$repo"
  cp -r "$ROOT/tests/e2e/host-repo/." "$repo/"
  git -C "$repo" init -q -b main
  git -C "$repo" add -A
  git -C "$repo" -c user.email=e2e@example.test -c user.name=e2e commit -qm initial
  git -C "$repo" config receive.denyCurrentBranch updateInstead
  echo "$repo"
}

# Done when 4: the service adds a repository with no flake and finishes a
# task in it with the fake agent, every run in the sandbox.
finish_a_task() {
  local workspace id ids=() repo reply runs row
  workspace="$(gql 'mutation { createWorkspace(name: "installed") { id } }' '{}' | jq -r '.data.createWorkspace.id')"
  PROJECT="$(gql 'mutation ($w: UUID!) { createProject(workspaceId: $w, name: "Installed") { id } }' "{\"w\":\"$workspace\"}" \
    | jq -r '.data.createProject.id')"
  for name in ada bram; do
    id="$(gql 'mutation ($w: UUID!, $n: String!) { createAgent(workspaceId: $w, name: $n, adapter: "fake", model: "fake") { id } }' \
      "{\"w\":\"$workspace\",\"n\":\"$name\"}" | jq -r '.data.createAgent.id')"
    ids+=("$id")
  done
  reply="$(gql 'mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { errors } }' \
    "$(jq -cn --arg w "$workspace" --arg s "$WORKFLOW" '{w:$w,s:$s}')")"
  jq -e '.data.setWorkflow.errors == []' <<<"$reply" >/dev/null || fail "the workflow was refused: $reply"
  reply="$(gql 'mutation ($p: UUID!, $n: String!, $url: String!) { addRepo(projectId: $p, name: $n, remoteUrl: $url) { id } }' \
    "$(jq -cn --arg p "$PROJECT" --arg url "$(make_repo)" '{p:$p,n:"host",url:$url}')")"
  repo="$(jq -r '.data.addRepo.id' <<<"$reply")"
  [ -n "$repo" ] && [ "$repo" != null ] || fail "the repository was not added: $reply"
  wait_for 600 onboarded || fail "the repository was never onboarded: $(repo_row)"
  for id in "${ids[@]}"; do
    gql 'mutation ($a: UUID!, $r: UUID!) { runPreflight(agentId: $a, repoId: $r) }' "{\"a\":\"$id\",\"r\":\"$repo\"}" >/dev/null
    wait_for 600 preflight_ok "$id" || fail "preflight for agent $id did not pass"
  done
  ISSUE="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "subtract two numbers", body: "add subtract") { id } }' \
    "$(jq -cn --arg w "$workspace" --arg p "$PROJECT" --arg r "$repo" '{w:$w,p:$p,r:$r}')" | jq -r '.data.createIssue.id')"
  gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$ISSUE\"}" >/dev/null
  wait_for 600 in_review || fail "the task stayed at $(issue_status)"

  row="$(repo_row)"
  echo "host: $row"
  jq -e '.environment == "host"' <<<"$row" >/dev/null || fail "the repository was not recorded as host: $row"
  jq -e '.recordings[] | select(.field == "environment") | .setBy == "run"' <<<"$row" >/dev/null \
    || fail "the environment was not recorded by a run: $row"
  runs="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status sandbox } } }' "{\"id\":\"$ISSUE\"}" | jq -c '.data.issue.runs')"
  echo "runs: $runs"
  [ "$(jq 'length' <<<"$runs")" -ge 1 ] || fail "the task has no runs"
  jq -e 'all(.[]; .status == "succeeded")' <<<"$runs" >/dev/null || fail "a run did not succeed: $runs"
  jq -e 'all(.[]; .sandbox | test("^bwrap:"))' <<<"$runs" >/dev/null || fail "a run was not in bubblewrap: $runs"
}

# What a second install must leave exactly as it was.
footprint() {
  systemctl show -p MainPID -p ActiveEnterTimestampMonotonic "$UNIT"
  stat -c '%n %i %Y %s' "$INSTALLED/hulahoop" "$INSTALLED/tools/jj" /usr/local/bin/hulahoop \
    "/etc/systemd/system/$UNIT"
}

assert_unchanged() {
  local name="$1" before="$2"
  if grep -q '^sudo ' "$LOGS/$name.log"; then fail "$name ran sudo"; fi
  grep -q 'nothing to change' "$LOGS/$name.log" || fail "$name did not say nothing to change"
  [ "$(footprint)" = "$before" ] || fail "$name changed the install: $before then $(footprint)"
}

# Done when 6: installing again, by the script or by the installed command,
# changes nothing.
install_again() {
  local before
  before="$(footprint)"
  echo "$before"
  logged install-2 install_script
  assert_unchanged install-2 "$before"
  logged install-3 hulahoop install
  assert_unchanged install-3 "$before"
}

# Runs `command...` as an install of the first build stamped 0.0.1 that reads
# the newer release, signed with its own key.
updating() {
  HULAHOOP_RELEASE_URL="file://$NEWER" HULAHOOP_DEV_VERSION=0.0.1 \
    HULAHOOP_DEV_UPDATE_KEY="$(cat "$NEWER/update.key")" "$@"
}

server_version() {
  curl -sf "$(url)/internal/update" -H "authorization: Bearer $(token)" | jq -r .version
}
runs_newer() { [ "$(server_version)" = 9.9.9 ]; }

# `hulahoop update`: --check names both releases and changes nothing; --wait
# (a runner job may still be ending) installs the newer one, which the server
# then reports, with the replaced version kept to put back.
update() {
  local before
  before="$(footprint)"
  logged update-check updating hulahoop update --check
  grep -q '0\.0\.1' "$LOGS/update-check.log" || fail "update --check did not name the installed 0.0.1"
  grep -q '9\.9\.9' "$LOGS/update-check.log" || fail "update --check did not name the latest 9.9.9"
  [ "$(footprint)" = "$before" ] || fail "update --check changed the install: $before then $(footprint)"
  logged update updating hulahoop update --wait
  wait_for 30 runs_newer || fail "GET /internal/update does not say 9.9.9: $(server_version)"
  [ "$(systemctl is-active "$UNIT")" = active ] || fail "$UNIT is not active after the update"
  [ -x "$DATA/install/previous/hulahoop" ] || fail "no executable $DATA/install/previous/hulahoop"
  logged update-check-2 updating hulahoop update --check
  grep -q 'Hulahoop 9.9.9 is the latest release.' "$LOGS/update-check-2.log" \
    || fail "after the update, --check does not say 9.9.9 is the latest"
}

# The commands between the removal markers of docs/UBUNTU.md, without the fence.
removal_block() {
  sed -n '/<!-- removal:start -->/,/<!-- removal:end -->/p' "$ROOT/docs/UBUNTU.md" \
    | grep -v -e '<!-- removal:' -e '^```' || true
}

leftover_processes() {
  local exe found=""
  for exe in /proc/[0-9]*/exe; do
    case "$(readlink "$exe" 2>/dev/null)" in "$INSTALLED"/*) found="$found $exe" ;; esac
  done
  pgrep -u "$(id -un)" -x bwrap >/dev/null && found="$found bwrap"
  [ -n "$found" ] && echo "$found"
  return 0
}
nothing_left() { [ -z "$(leftover_processes)" ]; }

# Done when 5: following the removal steps leaves nothing running and nothing
# installed.
remove() {
  local block old_url path
  block="$(removal_block)"
  [ -n "$(tr -d '[:space:]' <<<"$block")" ] || fail "docs/UBUNTU.md has no removal block between <!-- removal:start --> and <!-- removal:end -->"
  old_url="$(url)"
  bash -euxo pipefail <<<"$block" >"$LOGS/remove.log" 2>&1 || { cat "$LOGS/remove.log"; fail "the removal steps failed"; }
  cat "$LOGS/remove.log"
  [ "$(systemctl is-active "$UNIT" || true)" != active ] || fail "$UNIT is still active"
  if systemctl cat "$UNIT" >/dev/null 2>&1; then fail "systemd still knows $UNIT"; fi
  if curl -sf "$old_url/health" >/dev/null 2>&1; then fail "$old_url still answers"; fi
  wait_for 10 nothing_left || fail "still running:$(leftover_processes)"
  for path in "$INSTALLED" /usr/local/bin/hulahoop "/etc/systemd/system/$UNIT" "$DATA"; do
    if [ -e "$path" ] || [ -L "$path" ]; then fail "$path is still there"; fi
  done
}

main() {
  service_env
  by_hand
  first_install
  survives_a_reload
  assert_doctor doctor-1
  finish_a_task
  assert_doctor doctor-2
  install_again
  update
  remove
  echo "installed: install, a task, a second install, an update and removal all green"
}

main
