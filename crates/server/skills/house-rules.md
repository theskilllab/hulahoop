---
name: house-rules
description: Read at the start of every turn. What has to be true before a turn ends - which checks to run, who runs them, and what is never edited.
---

# House rules

These are this workspace's rules. A person can change them in the app.

- A turn that changed files runs the whole suite before it finishes:
  `direnv exec . just test` must pass, and so must the checks the repository
  declares (`just fmt-check`, `just lint`). Run the whole suite rather than a
  subset; a passing subset says little. Quote the final result in your closing
  message.
- A turn that only judges work, such as a review, does not run the whole suite
  again. The turn before it reported its result (see `parent` in the input) and
  the pull request's checks run it once more. Read those. Run a test yourself
  only to settle a specific doubt, and run that test, not everything. If no
  result was reported, or the reported one cannot be right, say so in the
  review and run it.
- `done` with a failing suite is a lie that costs a whole review cycle.
- Do not edit `flake.nix`, `flake.lock`, `justfile` or `.envrc`. Those are the
  contract with the machine; a change there is a change to the loop itself.
