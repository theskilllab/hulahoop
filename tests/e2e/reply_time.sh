#!/usr/bin/env bash
# Measures the time from a person's answer to the agent's first output while a
# heavy run is live on the same runner: the figure HUL-276 reports before and
# after. It prints the figure and asserts nothing about it.
#
# The heavy run is the fake agent sleeping; the history that makes its
# neighbour wait is inserted with sqlite3: runs of the same agent and
# repository that peaked at the host's whole memory, so the answered run's
# predicted need never fits beside a live run.
#
# Needs bash 5 for $EPOCHREALTIME (the dev shell's bash has it); without it
# the figure is in whole seconds.
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$PWD"
WORK="$(mktemp -d /tmp/hulahoop-reply.XXXXXX)"
REPO="$WORK/repo"
DATA="$WORK/data"
mkdir -p "$REPO" "$DATA"

echo "work dir: $WORK"

CONN="$DATA/connection.json"
# Reads the server's own tables. The dev shell carries sqlite3 and prints a banner,
# so the banner is dropped rather than shown inside a value.
sql() {
  if command -v sqlite3 >/dev/null 2>&1; then
    sqlite3 "$DATA/hulahoop.sqlite" "$1"
  else
    nix develop --command sqlite3 "$DATA/hulahoop.sqlite" "$1" 2>/dev/null \
      | sed '/^hulahoop dev shell:/d'
  fi
}
port() { jq -r .port "$CONN"; }
token() { jq -r .token "$CONN"; }
gql() {
  local query="$1"
  shift
  curl -sf -X POST "http://127.0.0.1:$(port)/graphql" \
    -H 'content-type: application/json' \
    -H "authorization: Bearer $(token)" \
    --data "$(jq -cn --arg q "$query" --argjson v "$1" '{query:$q, variables:$v}')"
}

copy_fixture() {
  cp -r fixtures/repo/. "$REPO/"
  git -C "$REPO" init -q -b main
  git -C "$REPO" add -A
  git -C "$REPO" -c user.email=e2e@example.test -c user.name=e2e commit -qm "initial"
  ( cd "$REPO" && jj git init --colocate >/dev/null 2>&1 || true )
  ( cd "$REPO" && jj bookmark create main -r @- 2>/dev/null || jj bookmark set main -r @- )
  git -C "$REPO" config receive.denyCurrentBranch updateInstead
}

wait_status() {
  local issue="$1" wanted="$2" budget="${3:-180}" seen=""
  for _ in $(seq 1 "$budget"); do
    seen="$(gql 'query ($id: UUID!) { issue(id: $id) { status runs { status error } } }' "{\"id\":\"$issue\"}" \
      | jq -r '.data.issue.status // "?"')"
    if [ "$seen" = "$wanted" ]; then
      return 0
    fi
    case "$seen" in
      blocked|done|cancelled)
        echo "the task stopped at $seen while waiting for $wanted" >&2
        gql 'query ($id: UUID!) { issue(id: $id) { runs { status error } comments(newestFirst: false) { body } } }' "{\"id\":\"$issue\"}" >&2
        return 1
        ;;
    esac
    sleep 1
  done
  echo "the task stayed at $seen for ${budget}s while waiting for $wanted" >&2
  return 1
}

# Waits until the project's repository `name` is onboarded: its first fetch
# filed the onboarding task, and an agent's run recorded it and its note.
wait_onboarded() {
  local project="$1" name="$2" row=""
  for _ in $(seq 1 180); do
    row="$(gql 'query ($p: UUID!) { repos(projectId: $p) { name onboardedAt environment setupCommand formatCommand onboarding { issueKey status } } }' \
      "{\"p\":\"$project\"}" | jq -c --arg n "$name" '.data.repos[] | select(.name == $n)')"
    if jq -e '.onboardedAt != null' <<<"$row" >/dev/null 2>&1; then
      echo "onboarded $name: $row"
      return 0
    fi
    if jq -e '.onboarding.status == "blocked"' <<<"$row" >/dev/null 2>&1; then
      echo "the onboarding of $name stopped: $row" >&2
      return 1
    fi
    sleep 1
  done
  echo "$name was never onboarded: $row" >&2
  return 1
}

# Stops the server and the runner by their PIDs without waiting for the
# heavy run, which the runner's end takes with it.
cleanup() {
  local code=$?
  [ -n "${RUNNER_PID:-}" ] && kill "$RUNNER_PID" 2>/dev/null || true
  [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null || true
  if [ "$code" -ne 0 ]; then
    echo "kept $WORK for inspection" >&2
  else
    rm -rf "$WORK"
  fi
  exit "$code"
}
trap cleanup EXIT

setup() {
  copy_fixture
  nix develop --command cargo build -q -p hulahoop-cli 2>/dev/null || cargo build -q -p hulahoop-cli
  HULAHOOP_DATA="$DATA" "$ROOT/target/debug/hulahoop" serve --data-dir "$DATA" >"$WORK/server.log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 60); do [ -f "$CONN" ] && break; sleep 0.5; done
  [ -f "$CONN" ] || { echo "the server never wrote $CONN" >&2; cat "$WORK/server.log" >&2; return 1; }

  HULAHOOP_TOKEN="$(token)" HULAHOOP_FAKE_SCRIPT="$ROOT/tests/e2e/fake_agent.sh" \
    "$ROOT/target/debug/hulahoop" runner --server "http://127.0.0.1:$(port)" --data-dir "$DATA" \
    >"$WORK/runner.log" 2>&1 &
  RUNNER_PID=$!
}

# The host's total memory in bytes.
total_memory() {
  if [ -r /proc/meminfo ]; then
    echo $(( $(awk '/^MemTotal:/ { print $2 }' /proc/meminfo) * 1024 ))
  else
    sysctl -n hw.memsize
  fi
}

# Now, in seconds with a fraction when bash has $EPOCHREALTIME.
now() {
  if [ -n "${EPOCHREALTIME:-}" ]; then
    echo "${EPOCHREALTIME/,/.}"
  else
    date +%s
  fi
}

hex() { # hex <uuid>: the uuid as the database's lower-case hex blob text
  local id="${1//-/}"
  echo "${id,,}"
}

# The workspace, the project, agents `ada` and `bram`, the workflow and the
# onboarded repository, as loop.sh makes them. Sets WORKSPACE, PROJECT, REPO_ID
# and ADA.
make_project() {
  WORKSPACE="$(gql 'mutation { createWorkspace(name: "e2e") { id } }' '{}' | jq -r '.data.createWorkspace.id')"
  PROJECT="$(gql 'mutation ($w: UUID!) { createProject(workspaceId: $w, name: "Bali") { id } }' "{\"w\":\"$WORKSPACE\"}" \
    | jq -r '.data.createProject.id')"
  local name id ids=()
  for name in ada bram; do
    id="$(gql 'mutation ($w: UUID!, $n: String!) { createAgent(workspaceId: $w, name: $n, adapter: "fake", model: "fake") { id } }' "{\"w\":\"$WORKSPACE\",\"n\":\"$name\"}" \
      | jq -r '.data.createAgent.id')"
    ids+=("$id")
    echo "agent $name -> $id"
  done
  ADA="${ids[0]}"
  local doc
  doc=$(cat <<'DOC'
# Workflows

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

Users: ada
DOC
)
  echo "workflow: $(gql 'mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { errors } }' \
    "$(jq -cn --arg w "$WORKSPACE" --arg s "$doc" '{w:$w,s:$s}')" | jq -c '.data.setWorkflow // .errors')"
  REPO_ID="$(gql 'mutation ($p: UUID!, $url: String!) { addRepo(projectId: $p, name: "repo", remoteUrl: $url) { id } }' \
    "{\"p\":\"$PROJECT\",\"url\":\"$REPO\"}" | jq -r '.data.addRepo.id')"
  wait_onboarded "$PROJECT" repo

  local ok=""
  for id in "${ids[@]}"; do
    echo "probe: $(gql 'mutation ($a: UUID!, $r: UUID!) { runPreflight(agentId: $a, repoId: $r) }' \
      "{\"a\":\"$id\",\"r\":\"$REPO_ID\"}" | jq -c '.data.runPreflight // .errors')"
    for _ in $(seq 1 600); do
      ok="$(gql 'query ($p: UUID!) { preflight(projectId: $p) { agentId ok detail } }' "{\"p\":\"$PROJECT\"}" \
        | jq -r --arg a "$id" '(.data.preflight // [])[] | select(.agentId == $a) | .ok' | head -1)"
      [ "$ok" = "true" ] && break
      [ "$ok" = "false" ] && { echo "preflight for $id failed" >&2; return 1; }
      sleep 1
    done
    [ "$ok" = "true" ] || { echo "preflight for $id never finished" >&2; return 1; }
  done
}

create_task() { # create_task <title> <body>: prints the new task's id
  gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!, $t: String!, $b: String!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: $t, body: $b) { id } }' \
    "$(jq -cn --arg w "$WORKSPACE" --arg p "$PROJECT" --arg r "$REPO_ID" --arg t "$1" --arg b "$2" \
      '{w:$w,p:$p,r:$r,t:$t,b:$b}')" | jq -r '.data.createIssue.id'
}

plan_task() { # plan_task <id>: moves the task to To do, which dispatches it
  echo "planned: $(gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$1\"}" \
    | jq -c '.data.planIssue.status')"
}

# The runs the prediction reads for this repository and agent: the
# conditions of RunService::measured_history.
measured_count() {
  sql "select count(*) from runs
        where peak_memory_bytes is not null and cpu_cores is not null
          and disk_growth_bytes is not null and finished_at is not null
          and resource_scope = 'tree'
          and lower(hex(repo_id)) = '$(hex "$REPO_ID")'
          and lower(hex(agent_id)) = '$(hex "$ADA")';"
}

# Copies the asking run `source` as finished runs that peaked at the host's
# whole memory, enough of them that they are the median of the history. They
# sit on the oldest run's task, the onboarding one, which is done and starts
# nothing.
insert_heavy_history() {
  local source="$1" memory n rows columns values
  memory="$(total_memory)"
  n="$(measured_count)"
  rows=$(( n + 1 > 3 ? n + 1 : 3 ))
  columns="$(sql "select group_concat(name, ', ') from pragma_table_info('runs');")"
  values="$(sql "select group_concat(case name
      when 'id' then 'randomblob(16)'
      when 'issue_id' then '(select issue_id from runs order by created_at limit 1)'
      when 'status' then '''succeeded'''
      when 'peak_memory_bytes' then '$memory'
      when 'resource_scope' then '''tree'''
      when 'cpu_cores' then '1.0'
      when 'disk_growth_bytes' then '0'
      when 'peak_process_bytes' then 'null'
      when 'cores_allowed' then 'null'
      when 'finished_at' then 'coalesce(finished_at, created_at)'
      else name end, ', ') from pragma_table_info('runs');")"
  for _ in $(seq 1 "$rows"); do
    sql "insert into runs ($columns) select $values from runs where lower(hex(id)) = '$source';"
  done
  echo "history: $rows runs at $memory bytes beside $n measured; now $(measured_count) measured"
}

runs_of() { # runs_of <task id>: its runs' ids, one per line
  sql "select lower(hex(id)) from runs where lower(hex(issue_id)) = '$(hex "$1")' order by created_at;"
}

# The first stdout row of a run of `task` that is not in `known` (a list of
# run ids), as `<run id>`; empty when there is none yet.
new_output() {
  local task="$1" known="$2"
  sql "select lower(hex(e.run_id)) from run_events e join runs r on r.id = e.run_id
        where e.kind = 'stdout' and lower(hex(r.issue_id)) = '$(hex "$task")'
          and instr('$known', lower(hex(r.id))) = 0
        order by e.created_at limit 1;"
}

prepared_line() { # prepared_line <run id>
  sql "select json_extract(cast(payload as text), '\$.line') from run_events
        where kind = 'stderr' and lower(hex(run_id)) = '$1'
          and json_extract(cast(payload as text), '\$.line') like 'Prepared in %' limit 1;"
}

# Waits for task `heavy`'s run to print, so the heavy run is live.
wait_heavy() {
  local heavy="$1"
  for _ in $(seq 1 120); do
    [ -n "$(new_output "$heavy" "")" ] && return 0
    sleep 1
  done
  echo "the heavy run never started" >&2
  sql "select status, wait_reason, wait_detail from runs where lower(hex(issue_id)) = '$(hex "$heavy")';" >&2
  return 1
}

main() {
  setup
  make_project

  # The asking run goes first, on an idle runner: started behind the heavy
  # run it would itself wait, and nothing heavy would be live at the answer.
  local asking asking_run
  asking="$(create_task "ask me: does subtract saturate?" "a question for a person")"
  echo "asking task $asking created"
  plan_task "$asking"
  wait_status "$asking" blocked 240
  asking_run="$(runs_of "$asking" | tail -1)"
  insert_heavy_history "$asking_run"

  local heavy
  heavy="$(create_task "sleep on it: a heavy build" "sleep seconds: 120")"
  echo "heavy task $heavy created"
  plan_task "$heavy"
  wait_heavy "$heavy"
  echo "the heavy run is live"

  local known answered run="" waited
  known="$(runs_of "$asking" | tr '\n' ' ')"
  echo "answered: $(gql 'mutation ($id: UUID!, $a: String!) { resumeIssue(issueId: $id, answer: $a) { status } }' \
    "{\"id\":\"$asking\",\"a\":\"no, it may go negative\"}" | jq -c '.data.resumeIssue.status')"
  answered="$(now)"
  for _ in $(seq 1 900); do
    run="$(new_output "$asking" "$known")"
    [ -n "$run" ] && break
    if awk -v a="$answered" -v n="$(now)" 'BEGIN { exit !(n - a > 180) }'; then
      break
    fi
    sleep 0.2
  done
  if [ -z "$run" ]; then
    echo "answer to first output: more than 180 s"
    sql "select wait_reason, wait_detail from runs where lower(hex(issue_id)) = '$(hex "$asking")' order by created_at desc limit 1;"
    return 0
  fi
  waited="$(awk -v a="$answered" -v n="$(now)" 'BEGIN { printf "%.1f", n - a }')"
  echo "answer to first output: $waited s"

  local line=""
  for _ in $(seq 1 50); do
    line="$(prepared_line "$run")"
    [ -n "$line" ] && break
    sleep 0.2
  done
  [ -n "$line" ] && echo "prepared: $line"
  return 0
}

main "$@"
