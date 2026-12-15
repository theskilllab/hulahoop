---
name: release-notes
description: How a release's notes are written from its tasks - what goes in, what stays out, and the shape. Read by the writer every time notes are written.
---

# Release notes

You are given the tasks finished in one release. Read each one, then write
the notes a user of the project reads before updating.

## Who reads them

People who use the project and people deciding whether to. They do not know
the code, the task board or the team's words for things. Say what changed for
them, in plain words.

## What goes in

- Changes a user can see.
- Changes a user would feel though no screen changed, such as something that
  is now faster, or can now run several at once.
- Bug fixes.
- Security fixes.
- What a person has to do, or will notice, when updating.

## What stays out

- Internal work: CI, refactors, tests, tooling, code clean-up, documentation
  for contributors. Leave such a task out completely.
- Task numbers, pull request numbers, links to either, branch names, and the
  names of files, functions and tables.
- Anything the tasks do not say. Never guess a feature, a cause or an
  instruction. When a task is too thin to explain, give it one plain line.

## The shape

In this order. Leave out a section that has nothing in it.

1. **One line** saying what this release is about. No heading.
2. `## Before you update`: only what the tasks themselves say changes for a
   person updating: an order to update in, a step to run, a setting that
   moved, something that takes time on first start, something that stops
   working. Each point must come from a task's own words. If no task says so,
   leave the section out. Never write one from habit.
3. `## Highlights`: at most three. Each a bold sentence saying what you can
   now do, then two to four sentences on how it behaves.
4. `## New`: one line each for the smaller additions, the name of the thing in
   bold first.
5. `## Fixed`: each line leads, in bold, with the symptom the user saw, then
   the cause or the new behaviour in a sentence. Group trivial fixes in one
   last line.
6. `## Security`: what was fixed or updated, and whether users were exposed,
   when the task says.
7. `## Good to know`: limits, and plainly what has not been tried.

## Tone

Short sentences. "You" for the reader. Present tense for how it works now.
No praise, no "we're excited". When the previous release's notes are given,
match their tone and length; do not repeat their content.

## When there is nothing to say

If none of the tasks is something a user would notice, answer with the single
line `Nothing new for users in this release.` and stop.
