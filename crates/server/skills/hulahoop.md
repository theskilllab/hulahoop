---
name: hulahoop
description: Work with Hulahoop tasks through its tools. Use when finishing a turn inside a Hulahoop run (verdict, question, commit), when saving or looking up a note, or when a person asks what is new in Hulahoop or wants to read, create or comment on a task.
---

Hulahoop's tools come from the MCP server named `hulahoop`. Which tools you have depends on the token, so look at what is listed before you plan around one.

## Inside a Hulahoop run

You are in a run when `read_task` is available and the run's instructions mention a task.

- **End your turn** with `record_verdict`: `approved` or `changes_requested` for a review, `done` for other work. It takes only the verdict. Put each finding, with its file and line, in your final message, which is the review people read.
- **Need a person?** Call `ask_question` once, with one clear question, and stop. Do not guess and carry on.
- **Changed files?** Call `name_commit` with a short title for the turn's commit.
- **Learned something a later run needs?** Call `save_note`. Keep it to one fact, say why it matters, and do not save what the repository already records. A run may save three.
- **Stuck on something that may have come up before?** Call `search_notes` before you spend time on it.
- **Need context?** Call `read_task`, `read_comments`, `list_artifacts` or `read_pull_request` when you need them, not all at the start.

Your final message is still prose for people: say what you did and what is left.

If a tool call fails, read the error and try once more with it corrected. If the tools are missing or cannot be reached, say so plainly in your final message and stop: do not guess a verdict in prose, because Hulahoop reads turn results only from tool calls.

## In a person's own session

- **"What is new?"** Call `updates`. Lead with what needs the person: questions waiting, failed runs, pull requests to review. Then what moved.
- **"What is new?" again later:** pass the `now` from the last answer as `since`.
- **Reading:** `list_tasks`, then `read_task`, `read_comments` and `list_runs` for the one they mean.
- **Writing:** `create_task`, `comment` and `answer_question` change shared data. `create_task` takes a project id, which `list_projects` gives. Say what you are about to send and wait for a yes, unless the person already gave you the exact text.

Refer to tasks by their key, such as `HUL-39`.
