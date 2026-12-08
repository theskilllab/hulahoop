#!/usr/bin/env bash
# Runs one task through the whole loop against a throwaway repo with the fake
# adapter: backlog → to do → an agent takes it → review → merge → done.
#
# The point is the plumbing, not the model: a task in To do has to come back in
# review with a commit and a pull request, and the merge has to close it.
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$PWD"
WORK="$(mktemp -d /tmp/hulahoop-e2e.XXXXXX)"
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
  # The fixture stands in for a remote: a merge without a pull request pushes
  # main to it, and a non-bare repository only takes that for the branch it has
  # checked out when it may update the files too.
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

main() {
  setup

  local workspace project repo
  workspace="$(gql 'mutation { createWorkspace(name: "e2e") { id } }' '{}' | jq -r '.data.createWorkspace.id')"
  project="$(gql 'mutation ($w: UUID!) { createProject(workspaceId: $w, name: "Bali") { id } }' "{\"w\":\"$workspace\"}" \
    | jq -r '.data.createProject.id')"
  # The agents and the workflow come first: adding a repository starts its
  # onboarding at once, on the agent the workflow names first, and with no
  # such agent that task would stop for a person.
  local agents="" name id ids=()
  for name in ada bram; do
    id="$(gql 'mutation ($w: UUID!, $n: String!) { createAgent(workspaceId: $w, name: $n, adapter: "fake", model: "fake") { id } }' "{\"w\":\"$workspace\",\"n\":\"$name\"}" \
      | jq -r '.data.createAgent.id')"
    ids+=("$id")
    echo "agent $name -> $id"
  done
  # The document names the team: a status that names an agent has nobody to
  # fall back to now, because there is no second place that maps jobs to people.
  local doc
  doc=$(cat <<'DOC'
# Workflows

## Backlog

Users: human
Next: To do

Work you still want to do yourself. Nothing here is dispatched.

## To do

Users: ada
Next: In progress

Ready for the team. The agent picks a task up from here.

## In progress

Users: bram
Next: In review - when the work is ready to read
Next: Blocked - when the agent needs a decision it cannot make itself

The agent works against the task. The reviewer reads the work and sends it
back when it is not there yet.

## Blocked

Users: human
Next: In progress - when the question is answered

The agent asked a question, or the work waits on somebody outside.

## In review

Users: human
Next: Done - when the merge lands

Somebody reads the work and merges it.

## Done

Users: ada

The work landed. This document names an agent even here, which is the shape that
used to start a turn on a finished task: nothing is dispatched from a finished
column, whatever it names.
DOC
)
  echo "workflow: $(gql 'mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { errors } }' \
    "$(jq -cn --arg w "$workspace" --arg s "$doc" '{w:$w,s:$s}')" | jq -c '.data.setWorkflow // .errors')"
  # The fixture is attached by its url, as every repository is: the server clones
  # it into its own mirror under $DATA and never works inside $REPO.
  repo="$(gql 'mutation ($p: UUID!, $url: String!) { addRepo(projectId: $p, name: "repo", remoteUrl: $url) { id } }' \
    "{\"p\":\"$project\",\"url\":\"$REPO\"}" | jq -r '.data.addRepo.id')"
  wait_onboarded "$project" repo

  for id in "${ids[@]}"; do
    echo "probe: $(gql 'mutation ($a: UUID!, $r: UUID!) { runPreflight(agentId: $a, repoId: $r) }' \
      "{\"a\":\"$id\",\"r\":\"$repo\"}" | jq -c '.data.runPreflight // .errors')"
    for _ in $(seq 1 600); do
      ok="$(gql 'query ($p: UUID!) { preflight(projectId: $p) { agentId ok detail } }' "{\"p\":\"$project\"}" \
        | jq -r --arg a "$id" '(.data.preflight // [])[] | select(.agentId == $a) | .ok' | head -1)"
      [ "$ok" = "true" ] && break
      [ "$ok" = "false" ] && { echo "preflight for $id failed" >&2; return 1; }
      sleep 1
    done
    [ "$ok" = "true" ] || { echo "preflight for $id never finished" >&2; return 1; }
    echo "$id" >>"$WORK/agents"
  done

  # A question is the workflow's other exit: the agent asks, the task lands in
  # Blocked the way the document's `Next: Blocked` line says, and the answer puts
  # it back where it was with the pair in the next turn's input. The fake agent
  # asks only when that input carries no answer, so a lost answer shows up as a
  # second question rather than as a passing test.
  local asked question
  asked="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "ask me: does subtract saturate?", body: "a question for a person") { id } }' \
    "{\"w\":\"$workspace\",\"p\":\"$project\",\"r\":\"$repo\"}" | jq -r '.data.createIssue.id')"
  echo "question issue $asked created"
  echo "planned: $(gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$asked\"}" | jq -c '.data.planIssue.status')"
  wait_status "$asked" "blocked" 240
  moves="$(gql 'query ($id: UUID!) { issue(id: $id) { moves } }' "{\"id\":\"$asked\"}" | jq -c '.data.issue.moves')"
  case "$moves" in
    *in_progress*) echo "blocked exits: $moves" ;;
    *) echo "the document names no exit from blocked: '$moves'" >&2; return 1 ;;
  esac
  question="$(gql 'query ($id: UUID!) { issue(id: $id) { comments(newestFirst: false) { body pinned } } }' "{\"id\":\"$asked\"}" \
    | jq -r '[.data.issue.comments[] | select(.pinned) | .body] | last // ""')"
  case "$question" in
    *saturate*) echo "question: $question" ;;
    *) echo "the pinned comment is not the question: '$question'" >&2; return 1 ;;
  esac
  echo "answered: $(gql 'mutation ($id: UUID!, $a: String!) { resumeIssue(issueId: $id, answer: $a) { status } }' \
    "{\"id\":\"$asked\",\"a\":\"no, it may go negative\"}" | jq -c '.data.resumeIssue.status')"
  wait_status "$asked" "in_review" 240
  echo "after the answer: $(gql 'query ($id: UUID!) { issue(id: $id) { status runs { status } } }' "{\"id\":\"$asked\"}" | jq -c '.data.issue')"

  # A turn ends only through Hulahoop's tools. `forget me` records no verdict on
  # its first pass; the runner asks it once more in the same session, it records
  # one then, and the task moves on. Its run is one run with two prompts.
  local forgot forgot_run prompts
  forgot="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "forget me: subtract two numbers", body: "add subtract") { id } }' \
    "{\"w\":\"$workspace\",\"p\":\"$project\",\"r\":\"$repo\"}" | jq -r '.data.createIssue.id')"
  echo "forgetful issue $forgot created"
  echo "planned: $(gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$forgot\"}" | jq -c '.data.planIssue.status')"
  wait_status "$forgot" "in_review" 240
  forgot_run="$(sql "select lower(hex(r.id)) from runs r join agents a on a.id = r.agent_id where a.name = 'ada' and lower(hex(r.issue_id)) = lower(replace('$forgot', '-', '')) order by r.created_at limit 1;")"
  prompts="$(sql "select count(*) from run_events where kind = 'prompt' and lower(hex(run_id)) = '$forgot_run';")"
  if [ "$prompts" != "2" ]; then
    echo "the forgetful turn was not asked exactly once more (prompt events: '$prompts')" >&2
    return 1
  fi
  echo "reminded once: $(gql 'query ($id: UUID!) { issue(id: $id) { status runs { status } } }' "{\"id\":\"$forgot\"}" | jq -c '.data.issue')"

  # `never tell` records nothing on either pass and writes a verdict into its
  # prose instead. Nothing is read from prose: the run stands, nothing is
  # reviewed, and the task waits for a person with a note saying why.
  local silent silent_runs reviews note
  silent="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "never tell: subtract two numbers", body: "add subtract") { id } }' \
    "{\"w\":\"$workspace\",\"p\":\"$project\",\"r\":\"$repo\"}" | jq -r '.data.createIssue.id')"
  echo "silent issue $silent created"
  echo "planned: $(gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$silent\"}" | jq -c '.data.planIssue.status')"
  wait_status "$silent" "blocked" 240
  silent_runs="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status } } }' "{\"id\":\"$silent\"}" | jq -c '[.data.issue.runs[].status]')"
  if [ "$silent_runs" != '["succeeded"]' ]; then
    echo "the silent turn should be one succeeded run: $silent_runs" >&2
    return 1
  fi
  reviews="$(sql "select count(*) from reviews where lower(hex(issue_id)) = lower(replace('$silent', '-', ''));")"
  if [ "$reviews" != "0" ]; then
    echo "a verdict was read from prose: $reviews review(s)" >&2
    return 1
  fi
  note="$(gql 'query ($id: UUID!) { issue(id: $id) { comments(newestFirst: false) { body pinned } } }' "{\"id\":\"$silent\"}" \
    | jq -r '[.data.issue.comments[] | select(.pinned) | .body] | last // ""')"
  case "$note" in
    *"ended its turn without recording a verdict or a question, and did not when asked once more"*) echo "waits for a person: $note" ;;
    *) echo "the pinned note does not say why the task waits: '$note'" >&2; return 1 ;;
  esac

  local issue
  issue="$(gql 'mutation ($w: UUID!, $p: UUID!, $r: UUID!) { createIssue(workspaceId: $w, projectId: $p, repoId: $r, title: "subtract two numbers", body: "add subtract") { id status } }' \
    "{\"w\":\"$workspace\",\"p\":\"$project\",\"r\":\"$repo\"}" | jq -r '.data.createIssue.id')"
  echo "issue $issue created"

  echo "planned: $(gql 'mutation ($id: UUID!) { planIssue(issueId: $id, planned: true) { status } }' "{\"id\":\"$issue\"}" | jq -c '.data.planIssue.status')"

  # No startRun here on purpose: moving the task to To do is the dispatch.
  wait_status "$issue" "in_review" "${SLOW_WAIT:-600}"
  echo "in review: $(gql 'query ($id: UUID!) { issue(id: $id) { status } }' "{\"id\":\"$issue\"}" | jq -c '.data.issue.status')"

  # The review turn leaves the head alone: the work before it is what a merge
  # takes, so the newest published head is read from the runs, not from currentRun.
  local head
  head="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { headRevision } } }' "{\"id\":\"$issue\"}" \
    | jq -r '[.data.issue.runs[] | .headRevision | select(. != null)] | last // ""')"
  case "$head" in
    ????????????????????????????????????????) ;;
    *) echo "the review has no head revision: '$head'" >&2; return 1 ;;
  esac
  echo "head $head"

  # The pull request names a turn that published a head. A reviewer publishes
  # none, and naming one asks the runner to push a branch that does not exist.
  local pr_run pr_head
  pr_run="$(sql "select json_extract(payload, '$.run_id') from runner_jobs where kind = 'open_pr' order by created_at desc limit 1;")"
  case "${#pr_run}" in
    36) ;;
    *) echo "no pull request was asked for: '$pr_run'" >&2; return 1 ;;
  esac
  pr_head="$(sql "select coalesce(head_bookmark, '') from runs where lower(hex(id)) = lower(replace('$pr_run', '-', ''));")"
  case "$pr_head" in
    ?*) echo "pull request from run $pr_run at $pr_head" ;;
    *) echo "the pull request names a turn with no head: '$pr_run'" >&2; return 1 ;;
  esac

  gql 'mutation ($id: UUID!) { mergeIssue(issueId: $id) { status } }' "{\"id\":\"$issue\"}" | jq -c '.data.mergeIssue.status'
  wait_status "$issue" "done" 60
  # A finished task starts nothing, whatever its section names: a merge that
  # dispatched a turn would run an agent against work nobody can advance.
  local settled before
  settled="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status } } }' "{\"id\":\"$issue\"}" | jq -c '[.data.issue.runs[].status]')"
  sleep 6
  before="$settled"
  settled="$(gql 'query ($id: UUID!) { issue(id: $id) { runs { status } } }' "{\"id\":\"$issue\"}" | jq -c '[.data.issue.runs[].status]')"
  if [ "$before" != "$settled" ]; then
    echo "a finished task started another run: $before then $settled" >&2
    return 1
  fi
  echo "done: $(gql 'query ($id: UUID!) { issue(id: $id) { status runs { status } reviews { verdict } } }' "{\"id\":\"$issue\"}" | jq -c '.data.issue')"

  # Everything happened inside $DATA: the task's one checkout goes once the task
  # is done, the merge landed the reviewed head on the fixture's main (there is
  # no pull request here), and the fixture the repository was cloned from never
  # gained a workspace.
  local checkout="$DATA/checkouts/$project/$issue" cleaned=""
  for _ in $(seq 1 60); do
    cleaned="$(sql "select status from runner_jobs where kind = 'cleanup' and lower(hex(issue_id)) = lower(replace('$issue', '-', '')) order by created_at desc limit 1;")"
    [ "$cleaned" = "succeeded" ] && [ ! -e "$checkout" ] && break
    sleep 1
  done
  if [ "$cleaned" != "succeeded" ] || [ -e "$checkout" ]; then
    echo "the done task kept its checkout at $checkout (cleanup: '$cleaned')" >&2
    sql "select kind, status, error from runner_jobs where kind = 'cleanup';" >&2
    return 1
  fi
  echo "checkout removed: $checkout"
  local landed="" main="" base=""
  for _ in $(seq 1 60); do
    landed="$(sql "select status from runner_jobs where kind = 'land' and lower(hex(issue_id)) = lower(replace('$issue', '-', '')) order by created_at desc limit 1;")"
    case "$landed" in succeeded|failed) break ;; esac
    sleep 1
  done
  main="$(git -C "$REPO" rev-parse refs/heads/main)"
  base="$(sql "select coalesce(base_revision, '') from repos where lower(hex(id)) = lower(replace('$repo', '-', ''));")"
  if [ "$landed" != "succeeded" ] || [ "$main" != "$head" ] || [ "$base" != "$head" ]; then
    echo "the merge did not land $head (land: '$landed', fixture main: $main, base: $base)" >&2
    sql "select kind, status, error from runner_jobs where kind in ('land', 'fetch');" >&2
    return 1
  fi
  echo "landed: fixture main and the recorded base are $head"
  # The fixture does not ignore the runner's folder: the runner keeps it out
  # of the commit by itself, and leaves the repository's .gitignore alone.
  local leaked
  leaked="$(git -C "$REPO" ls-tree -r --name-only main | grep '^\.hulahoop/' || true)"
  if [ -n "$leaked" ]; then
    echo "the merge landed the runner's own files: $leaked" >&2
    return 1
  fi
  if ! git -C "$REPO" show main:.gitignore | cmp -s - fixtures/repo/.gitignore; then
    echo "the run changed the repository's .gitignore:" >&2
    git -C "$REPO" show main:.gitignore | diff fixtures/repo/.gitignore - >&2 || true
    return 1
  fi
  local fetches
  fetches="$(sql "select count(*) from runner_jobs where kind = 'fetch';")"
  if [ "$fetches" -lt 1 ]; then
    echo "the repository was never fetched (fetch jobs: $fetches)" >&2
    return 1
  fi
  if [ "$(cd "$REPO" && jj workspace list 2>/dev/null | wc -l)" -ne 1 ]; then
    echo "the fixture repository gained a workspace:" >&2
    ( cd "$REPO" && jj workspace list ) >&2
    return 1
  fi

  # Lumi: a question goes through the runner like any job, the answer may carry
  # a proposal, and Apply is the only thing that changes the board.
  echo "lumi: $(gql 'mutation ($w: UUID!, $h: String!, $m: String!) { setWorkspaceLumi(workspaceId: $w, harness: $h, model: $m) { lumiHarness lumiModel } }' \
    "{\"w\":\"$workspace\",\"h\":\"fake\",\"m\":\"fake\"}" | jq -c '.data.setWorkspaceLumi // .errors')"
  echo "asked: $(gql 'mutation ($w: UUID!, $t: String!, $c: String) { askLumi(workspaceId: $w, text: $t, context: $c) { role } }' \
    "{\"w\":\"$workspace\",\"t\":\"file a follow-up task for subtract\",\"c\":\"the board\"}" | jq -c '.data.askLumi // .errors')"
  local answer=""
  for _ in $(seq 1 120); do
    answer="$(gql 'query ($w: UUID!) { lumiMessages(workspaceId: $w) { role body proposal proposalState } }' "{\"w\":\"$workspace\"}" \
      | jq -c '[.data.lumiMessages[] | select(.role == "lumi")] | last // empty')"
    [ -n "$answer" ] && break
    sleep 1
  done
  case "$answer" in
    *"nothing says what subtract does"*) echo "lumi answered" ;;
    *) echo "lumi never answered: '$answer'" >&2; return 1 ;;
  esac
  case "$answer" in
    *below\ zero*) ;;
    *) echo "the answer carries no proposal: '$answer'" >&2; return 1 ;;
  esac
  local lumi_msg
  lumi_msg="$(gql 'query ($w: UUID!) { lumiMessages(workspaceId: $w) { id role proposalState } }' "{\"w\":\"$workspace\"}" \
    | jq -r '[.data.lumiMessages[] | select(.role == "lumi" and .proposalState == "open")] | last | .id')"
  echo "applied: $(gql 'mutation ($id: UUID!) { applyLumiProposal(messageId: $id, items: [0]) { proposalState } }' \
    "{\"id\":\"$lumi_msg\"}" | jq -c '.data.applyLumiProposal // .errors')"
  local filed
  filed="$(gql 'query ($w: UUID!) { issues(workspaceId: $w) { title status } }' "{\"w\":\"$workspace\"}" \
    | jq -r '[.data.issues[] | select(.title | test("below zero"))] | length')"
  case "$filed" in
    1) echo "lumi filed the follow-up" ;;
    *) echo "apply did not create the task (found $filed)" >&2; return 1 ;;
  esac
}

main "$@"
