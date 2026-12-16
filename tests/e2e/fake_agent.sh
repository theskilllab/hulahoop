#!/usr/bin/env bash
# A scripted agent for the end-to-end test. It is deliberately dumb: it proves the
# loop moves, and the assertions in the test prove the loop is honest.
set -euo pipefail

# A Lumi turn carries no agent name and no checkout: the question arrives as
# `--message`, and the answer is one JSON object on a plain line. The line is
# prefixed so the transcript keeps it as text rather than as an unknown event.
# Lumi acts through the person tools, as the asking person, before it answers.
if [ -z "${HULAHOOP_AGENT:-}" ]; then
  message=""
  while [ $# -gt 0 ]; do
    case "$1" in
      --message) message="${2:-}"; shift 2 ;;
      *) shift ;;
    esac
  done
  case "$message" in
    *follow-up*)
      curl -sf -X POST "${HULAHOOP_MCP_URL:?Lumi was given no tools}" \
        -H "Authorization: Bearer ${HULAHOOP_MCP_TOKEN:?Lumi was given no token}" \
        -H 'Content-Type: application/json' \
        -H 'Accept: application/json, text/event-stream' \
        -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"create_task","arguments":{"title":"decide what subtract does below zero","body":"subtract(3, 5) has a decided answer"}}}' >/dev/null
      echo 'LUMI {"reply":"Filed it: nothing said what subtract does below zero.","chips":["Plan it now"],"skipped":[{"task":"EX-404","reason":"no such task to link"}]}'
      ;;
    *)
      echo 'LUMI {"reply":"The board looks healthy."}'
      ;;
  esac
  exit 0
fi

AGENT="${HULAHOOP_AGENT:?HULAHOOP_AGENT is not set}"
cd "$HULAHOOP_CHECKOUT"

# A turn ends through Hulahoop's tools, never through a line in its output:
# one JSON-RPC `tools/call` to the run's endpoint with the run's own token.
tool() { # tool <name> <json arguments>
  curl -sf -X POST "$HULAHOOP_MCP_URL" \
    -H "Authorization: Bearer $HULAHOOP_MCP_TOKEN" \
    -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$1\",\"arguments\":$2}}" >/dev/null
}

titled() { # titled <regex>: the task's title matches
  jq -e --arg re "$1" '.issue.title | test($re)' "$HULAHOOP_INPUT" >/dev/null 2>&1
}

echo "{\"type\":\"message_start\",\"role\":\"${AGENT}\"}"

# The runner asks a turn that ended without the call it owed once more, in the
# same session. A `forget me` task makes the call then; a `never tell` task
# still does not, so it waits for a person.
if [ "${HULAHOOP_TURN_PASS:-}" = reminder ]; then
  echo "{\"type\":\"message\",\"text\":\"Asked again.\"}"
  if ! titled '^never tell'; then
    tool record_verdict '{"verdict":"done"}'
  fi
  exit 0
fi

# A repository's onboarding run, whoever is given it: read the checkout, ask a
# person when the fixture says the setup cannot work, otherwise record what was
# found and the onboarding note. `NEEDS-A-PERSON` stands for a tool that is not
# on the machine; the answer lets the next turn go on.
if titled '^Onboard repository'; then
  if [ -e NEEDS-A-PERSON ] &&
    jq -e '.blocked_answer == null' "$HULAHOOP_INPUT" >/dev/null 2>&1; then
    echo '{"type":"message","text":"The setup needs a tool this machine does not have."}'
    tool ask_question '{"question":"the setup needs e2e-missing-tool, which is not installed; where is it?"}'
    exit 0
  fi
  environment=host
  if [ -e flake.nix ]; then environment=flake; fi
  setup="" format=""
  if [ -e justfile ]; then
    if grep -q '^bootstrap:' justfile; then setup="just bootstrap";
    elif grep -q '^setup:' justfile; then setup="just setup"; fi
    if grep -q '^fmt:' justfile; then format="just fmt"; fi
  elif [ -e Makefile ] && grep -q '^setup:' Makefile; then
    setup="make setup"
  fi
  echo "{\"type\":\"message\",\"text\":\"Onboarded: $environment, setup '$setup', format '$format'.\"}"
  tool record_repository "$(jq -cn --arg e "$environment" --arg s "$setup" --arg f "$format" \
    '{environment:$e, setup:$s, format:$f}')"
  tool save_note "$(jq -cn --arg s "${setup:-none}" --arg f "${format:-none}" \
    '{scope:"repository", kind:"onboarding", title:"Working in this repository",
      body:("Setup: " + $s + ". Format: " + $f + ". Test: run the tests in tests/.")}')"
  tool record_verdict '{"verdict":"done"}'
  echo "{\"type\":\"agent_settled\",\"aborted\":false}"
  exit 0
fi

# The document names the team: `ada` works and `bram` reviews. The script reads the
# agent's name because that is what the server hands it; there is no role to read.
case "$AGENT" in
  ada)
    # A heavy run in progress: it sleeps, then finishes. The length comes from
    # the body's `sleep seconds:` line because the runner clears the agent's
    # environment, so a variable set for the runner never reaches this script.
    if titled '^sleep on'; then
      seconds="$(jq -r '.issue.body' "$HULAHOOP_INPUT" | sed -n 's/^sleep seconds: //p' | head -1)"
      echo '{"type":"message","text":"Working on something heavy."}'
      sleep "${seconds:-120}"
      tool record_verdict '{"verdict":"done"}'
      exit 0
    fi
    # A question is a turn that asks through `ask_question` and nothing else.
    # The answer arrives as `blocked_answer` in the input of the turn that resumes
    # the work, so asking again after it is how the test learns the answer was lost.
    if titled '^ask me' &&
      jq -e '.blocked_answer == null' "$HULAHOOP_INPUT" >/dev/null 2>&1; then
      echo '{"type":"message","text":"This one needs a person."}'
      tool ask_question '{"question":"shall subtract saturate at zero instead of going negative?"}'
      exit 0
    fi
    # A task whose tool sits in a folder under the person's home asks for
    # that folder, named on the body's `tool folder:` line, and ends the turn.
    if titled '^needs a tool' &&
      jq -e '.blocked_answer == null' "$HULAHOOP_INPUT" >/dev/null 2>&1; then
      folder="$(jq -r '.issue.body' "$HULAHOOP_INPUT" | sed -n 's/^tool folder: //p' | head -1)"
      echo '{"type":"message","text":"The setup needs e2e-tool, which is in a folder no run can read yet."}'
      tool ask_for_folder "$(jq -cn --arg p "$folder" \
        '{path:$p, on_path:"bin", why:"the setup command runs e2e-tool, which is installed there"}')"
      exit 0
    fi
    # One commit does the whole job: the implementation and the test that proves
    # it. An agent owns both now, so there is no separate authoring stage.
    cat > tests/test_subtract.py <<'PY'


def test_ac1_subtract_returns_the_difference():
    from calc import subtract

    assert subtract(5, 3) == 2
PY
    printf '\n\ndef subtract(a: int, b: int) -> int:\n    return a - b\n' >>calc.py
    echo '{"type":"tool_call","name":"write","path":"calc.py"}'
    if titled '^never tell'; then
      # Prose that names a verdict decides nothing.
      echo 'I would normally write HULAHOOP_VERDICT: pass here.'
    elif titled '^forget me'; then
      echo 'Added subtract.'
      tool name_commit '{"title":"Add subtract"}'
    else
      echo 'Added subtract.'
      tool name_commit '{"title":"Add subtract"}'
      tool record_verdict '{"verdict":"done"}'
    fi
    ;;
  bram)
    echo '{"type":"message","text":"One test fails before the change and passes after it."}'
    tool record_verdict '{"verdict":"approved"}'
    ;;
  *)
    echo "unknown agent ${AGENT}" >&2
    exit 1
    ;;
esac

echo "{\"type\":\"agent_settled\",\"aborted\":false}"
