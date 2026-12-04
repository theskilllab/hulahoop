# Lumi answer fixtures

What a harness prints when Lumi answers, and the texts a model writes inside
it. The runner tests put each text into each envelope and read the answer back;
the core tests read the texts directly.

## Envelopes (recorded)

Each envelope is a real stream, recorded once, with the assistant's final text
replaced by the token `__LUMI_TEXT__` everywhere the harness repeats it. The
only other edit: absolute paths under the recording machine's home were
replaced by `/tmp/lumi-job` or `/tmp/redacted`.

- `claude-opus.envelope.jsonl`: Claude Code 2.1.322, `--model opus`, run with
  the argv `adapter::invocation` builds for a Lumi job (`-p --output-format
  stream-json --verbose`, no tools), asked to answer with the token. The token
  appears in the `assistant` message and in the `result` event.
- `pi-deepseek.envelope.jsonl`: Pi 1.5.2, `pi -p --mode json --no-session
  --no-extensions --no-context-files --no-prompt-templates --no-themes --model
  opencode-go/deepseek-v4.1-flash --approve --system-prompt <file> <message>`.
  The agent machine has no Pi login, so `opencode-go` was pointed (through
  `~/.pi/agent/models.json`) at a local OpenAI-compatible stand-in serving the
  model id `deepseek-v4.1-flash`. The stand-in answered the first request with
  a `read` tool call of `files/HUL-3/notes.txt` (a 40-line file in the job
  folder) and the second with the token. Every event in the file is Pi's own:
  the layout is the harness's, not the model's. It includes the
  `message_end` with `role: "toolResult"` that carries the file's content,
  which is longer than any answer text here.

## Texts

- `canonical.json`: the answer every shape below must give.
- `shapes/*.txt`, written by hand, one per shape in the plan:
  - `plain`: the object alone.
  - `fenced-json`, `fenced-plain`: the object in a ```` ```json ```` or plain
    ```` ``` ```` fence.
  - `prose-around`: text before and after the object.
  - `double-encoded`: `reply` is a JSON string holding the object.
  - `string-literal`: the whole text is one JSON string holding the object.
  - `several`: an earlier, different object, then the canonical one.
  - `complete-then-truncated`: the canonical object, then a cut-off one.
  - `raw-newlines`: the object with real line breaks and a tab inside its
    strings.
  - `truncated`: a cut-off object only. Falls back; the reply is the cut-off
    `reply` string, decoded.
  - `no-object`: prose only. Falls back; the reply is the text.
- `pi-deepseek-example.txt`: an invented answer in the shape a Lumi on Pi +
  `opencode-go/deepseek-v4.1-flash` gives: one bare object, real line breaks
  inside `reply`, escaped `\"` and `\n` elsewhere. Its content is made up, so
  no person's workspace, task keys or text is kept in the repository.
