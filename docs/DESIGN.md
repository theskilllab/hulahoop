# DESIGN.md: Hulahoop

The design Hulahoop's app is built to. Read it before you change anything a person sees. It says what the product is, what the owner has decided, which components exist, and what each screen has to keep doing.

## 1. What this is

**Hulahoop** is a Mac-first workspace where one person (or a small team) runs autonomous coding agents next to ordinary task management. Tasks, projects, milestones, artifacts, agents with live diffs and transcripts, GitHub pull requests, an inbox, cost control, and an always-available assistant called **Lumi**.

- This document began as the notes of two design prototypes (v0.1.0 and v0.2.0, each one `index.html` of sample data) and is now kept with the app. The app is `apps/desktop` (React, in a Tauri shell) on the server in `crates/`. The prototypes are artifacts in Hulahoop, not files in this repository, and nobody needs them to follow this document.
- **What binds.** Sections 2 to 5, 7, 9, 10 and 12 to 16 are the design rules. Where this document differs from a prototype or from `docs/DESIGN-HANDOFF.md`, this document wins: it records what was decided after the prototype was drawn. How code is written and checked is in `AGENTS.md`, not here.
- **Names.** A name in code type with no path (`S.tasks`, `asReply`, `.cn-head`, `bar()`) is the prototype's. The app's file is named where the app has the thing. In the app the tokens of section 4 live in `apps/desktop/src/styles.css`.
- **Built or not.** A section about something the app does not do yet says so in its first line and names the task. Sections 6, 8 and 11 describe the prototype file itself and are kept for reference.
- The app is built with **Tauri** and should feel as native to macOS as possible. Every design choice leans that way: arrow cursors, no text selection on chrome, thin scrollbars, translucent sidebar, sheets that drop from the top, a simulated menu bar.
- In the prototype Lumi and every agent reply were scripted. In the app they are real harness runs. Either way, do not describe them as intelligent in copy.
- Reference products the owner named: Paperclip, Multica, Pivotal Tracker (for the dense board).

## 2. Principles the owner has repeated

1. **Simple, but everything in one place.** Prefer fewer controls. Remove before you add.
2. **Tight and dense.** The board is the reference for density. Small text, little padding, no wasted lines, no border around every card. Thin bottom hairline only.
3. **One size scale.** Every control height, text size, radius and icon size comes from a token. If you need a new size, change the scale, do not hard-code a pixel value.
4. **Native feel over web feel.** If a web default looks like a website, replace it.
5. **Quick.** Transitions are 80 to 130 ms. Nothing should feel like it animates for its own sake.
6. **Plain language, no AI tells.** See section 9.
7. **Do not undo earlier decisions** unless asked. Section 10 lists them.

## 3. Layout

```
+-------------------------------------------------------------+
| (simulated macOS menu bar, hidden when html.tauri)          |
+----------+--------------------------------------------------+
| sidebar  |  toolbar (.bar): title, controls, Search ⌘K      |
|  232px   +--------------------------------------------------+
|          |  main view (#main)             | #detail drawer  |
| nav      |                                | 80% overlay,    |
| items    |                                | maximize or dock|
| workspace|                                |                 |
| settings |                                |                 |
+----------+--------------------------------------------------+
                                              Ask Lumi pill / panel, bottom right
```

- Sidebar items, in order: Inbox, Tasks, Projects, Milestones, Artifacts, Agents, Skills, Workflow, Connectors, Cost control, Pull requests, Activity. The footer is the workspace selector (no background, no border), which opens a menu with the workspaces, Settings, Create workspace and Log out.
- The sidebar collapses to an icon rail. Counts sit inside the row with right padding so they never touch the edge.
- In the rail, Inbox and Pull requests keep a small accent badge on the icon corner, capped at 99+ (`components/RailBadge.tsx`). Each shows the same number as the expanded sidebar count: Inbox is what waits for you, Pull requests is every open pull request, not only those waiting on your review.
- Two sounds. A soft two-note chime plays when the Inbox count goes up, never on load, on switching workspace or when items leave. A soft two-note falling settle (G4 to C4, the second note ringing out longer) plays when a task reaches Done, so it reads as put away, not as an alert. The Inbox sound is skipped while you are looking at the Inbox with the window in front. The shell plays them as native sounds (`src-tauri/src/sound/`), so they are heard with the window in the background; the page only decides when (`useSounds.ts`). Personal settings has one "Play sounds" checkbox for both, kept on the device. There are no buttons to try a sound: ticking the checkbox plays the Inbox sound once.
- Toolbar is `--toolbar-h` 44px and must line up with the top bar of the task drawer. `bar(title, sub, controls)` builds it, and always appends the global Search button.
- The task drawer `#detail` floats at about 80% width over the page, with a maximize button and a dock-beside-page toggle. Esc closes it.
- Dialogs are `<dialog>` sheets that drop from the top (`inset: 0 0 auto 0`).

## 4. Design tokens (in `:root`, top of the `<style>`)

Change a token and every control in that group follows.

| Group | Tokens |
|---|---|
| Text | `--fs-2xs 10`, `--fs-xs 11`, `--fs-sm 12`, `--fs-md 13` (body), `--fs-lg 15`, `--fs-xl 18`, `--fs-title 20`, `--fs-stat 24` |
| Spacing | `--s0 2`, `--s1 4`, `--s1h 6`, `--s2 8`, `--s3 12`, `--s4 16`, `--s5 24`, `--s6 32`. The prototype wrote 2 and 6 as bare pixels; the app names them |
| Control heights | `--h-chip 20`, `--h-compact 24` (toolbar, menu rows), `--h-control 28` (buttons, fields, pills), `--h-row 36` (list rows), `--toolbar-h 44`, `--menubar-h 28` |
| Corners | `--r-xs 4`, `--r-sm 6`, `--r-md 8`, `--r-lg 12`, `--r-pill` |
| Icons | `--icon-2xs 10`, `--icon-xs 12`, `--icon-sm 14`, `--icon-md 16`, `--icon-lg 18` |
| Motion | `--t-fast 80ms`, `--t-med 130ms` |
| Fonts | `--font-ui` (SF stack), `--font-mono` (SF Mono) |
| Colour | `--bg`, `--bg-2`, `--bg-3`, `--line`, `--text`, `--text-2`, `--muted`, `--accent`, `--accent-fg`, `--accent-soft`, `--accent-text`, `--ok`/`--ok-soft`, `--warn`/`--warn-soft`, `--bad`/`--bad-soft`, diff colours `--add-*`, `--del-*`, `--hunk-bg`, `--shadow` |

Button text weight is 500 (the owner compared 500 and 600 and chose 500). Toolbar controls share one height variable (`--tb-h`); buttons, selects, search and the segmented control must stay identical in height.

### Themes

`<html data-theme="light|dark" data-palette="...">`. The `THEMES` array drives the picker (one scrollable column, grouped):

- **Default**: Light, Dark, Match system (follows the Mac).
- **Rosé Pine**: Dawn (light), Rosé Pine (dark), Moon (dark).
- **Catppuccin**: Latte (light), Frappé, Macchiato, Mocha (dark).

Each theme is either light or dark. Theme choice is personal (Settings, Personal tab) and saved in `hh-palette`.

### Colours that do not follow the theme

- **The logo and app icon** are fixed: a filled circle, `#6f86d6`. They must not change with the theme.
- **Chart colours** use `--c1` to `--c6` (`#2a78d6`, `#eb6834`, `#1baf7a`, `#eda100`, `#e87ba4`, `#008300`) with a `.cc` scope. **Never name chart variables `--s1`..`--s6`.** That collided with the spacing tokens once and removed all padding from the app.

## 5. Components and where to find them

Search the file for the class name. Reuse before you create.

- **Buttons**: `.btn`, `.btn.primary`, `.btn.danger`, `.icon-btn`, `.linkbtn`. 28px tall. Primary is the accent colour.
- **Pill family.** The app has three pill-shaped patterns and one rounded dropdown. They differ on purpose, so pick by job and do not invent a fifth:
  - **Status chip** `.chip` (+ `.ok`, `.warn`, `.bad`, `.info`, `.dashed`): 20px, filled, not clickable. Shows a state: agent, Connected. `.dashed` is an outline with no fill. The planning label is not this chip: it is a segmented control in the task panel (see Planning label).
  - **Dropdown** `.sel-btn` (`components/Select.tsx`): 28px, outlined, with `--r-sm` corners: a rounded field, not a pill. Used for every property choice (New task, task detail, Artifacts, Cost control). A single choice has no search row unless the list is long and the screen asks for one with `searchable`; typing a letter jumps instead. The Tasks project filter is the multi-select form (`MultiSelect`): an "All projects" row first, rows that toggle, and always a search row.
  - **Filter pill** `.tabbar button` and Lumi's suggestion `.as-chip`: 28px, outlined. Single choice. The selected tab fills with the text colour (inverted).
  - **Toggle chip** `.tgl`, grouped in `.tgl-group`: 28px, outlined, **multi-select**. Pressed (`aria-pressed="true"`) fills with `--accent-soft`, an accent border and `--accent-text`. Used wherever you attach several things to one item: handlers in the workflow panel, skills on an agent, agents on a skill, agents on a new skill. Always give the group a visible label and `role="group"`.
- **Fields**: `.input`, `.select`, `.textarea`, `.field-label`, `.err` (inline error, hidden by default).
- **Segmented control**: `.seg` (use `aria-pressed` or `aria-selected`).
- **Cards (board)**: `.card`, flush, no gap between cards, 0.5px bottom hairline. Meta row has the ID, badges, a flexible gap, then chips, priority and avatar.
- **Avatars**: `av(id)` returns the right avatar. Agents get a rounded-square bot icon, people get initials, Lumi (`'ai'`) gets the sparkle icon.
- **Status icon**: `sg(status)`. Status colours: progress warn, blocked bad, review accent, done ok.
- **Dialogs**: `.dlg` inside `<dialog>`, footer `.dlg-f`. Pattern: open function fills fields and calls `showModal()`, a save function validates and closes.
- **Popovers**: `.sel-pop` with `popover="manual"`. Used by the select list (`#sel-pop`), the project filter (`#pf-pop`) and the mention list (`#mn-pop`). When a popover must work inside a modal dialog, append it to that dialog first.
- **Tables**: `.md table`, `.wf-table`, `.cc-table`.
- **Diagram**: workflow SVG uses `.wf-node`, `.wf-edge`, `.wf-lab`, `.wf-hit`.
- **Empty states**: `.empty` with a `<strong>` title and one line of help.
- **Toast**: `toast(msg)`.

### Native-feel layer

- Every `<select>` opens a custom searchable list (`SEL` state, `selOpen`). Add `data-native` to opt out.
- Context menu and the simulated menu bar share `#ctx-menu` and the `MB` object (including the tray status mock).
- Tauri hooks: `data-tauri-drag-region` on bars, `.tauri` class on `<html>` when `window.__TAURI__` exists (hides the fake menu bar).
- Shortcuts live in the native menu bar (`src-tauri/src/menu.rs`): ⌘, Settings (app menu); ⌘N New Task (File, beside New Project…, New Milestone… and New Artifact…); ⌥⌘S sidebar, ⌘K Search, ⌘J Ask Lumi and the Theme submenu (View); ⌘1 to ⌘9 Inbox, Tasks, Projects, Milestones, Artifacts, Agents, Cost Control, Pull Requests, Activity (Go). Skills, Workflow and Connectors are in Go without a number. A menu item reaches the page as a `hulahoop:menu` event and runs through `runCommand` in `useCommands.ts`; in a browser tab, where there is no menu, the key handler maps the same shortcuts to the same commands (`menu.ts`). Under the shell the key handler leaves them to the menu, so each fires once.

## 6. Domain model (state lives in one object, `S`)

*The prototype's sample-data model. The app's data model is `docs/DATA-MODEL.md`; the rules below (two planning states, No project, one skill library) hold in both.*

- **Tasks** `S.tasks`: `id`, `t`, `s` (status), `p` (priority), `a` (assignee id), `proj`, `d` (markdown description), optional `due`, `pr`, `ms` (milestone), `cm` (comments), `runs`, `files`, `ready`, `plannedBy`, `blockedBy`.
- **Statuses** `ST`: Backlog, To do, In progress, **Blocked**, In review, Done. Blocked can be set by a person or an agent.
- **Planning label**: a segmented control **Unplanned | Ready** in the Description heading of the task panel, for a task in Backlog only. Two states only. A person sets it (or Lumi, when asked, through `mark_task`); nothing sets it on its own. Not shown on board cards or list rows, and there is no filter for it. Changing it has no Undo and no toast.
- **Projects** `PROJECTS`: `id`, `name`, `color`, `key` (task ID prefix), `repos[]`. A virtual **No project** (`NOPROJ`, id `none`, prefix `TSK`) exists everywhere a project can be chosen. Milestone project values: a project id, `none`, or `all` (cross-project, only on the two old sample milestones; the New milestone dialog no longer offers it).
- **Agents** `S.agents`: `id`, `name`, `harness` (`claude`, `codex`, `pi`), `model`, `md` (AGENTS.md text), `skills` (ids from the shared library), `state` (running, review, blocked, idle), `task`, `branch`, `run` (live diff), `log`. Sample agents: Ada (a1), Bram (a2), Cole (a3), Dana (a4).
- **Skills** `S.skills`: a shared workspace library, each `{id, md}` where `md` is a SKILL.md with a `name:` and `description:` block at the top. Name and description are always read from that block (`skParse`), so there is one source of truth. A skill is attached to agents through `agent.skills`, and one skill can be on any number of agents. AGENTS.md is read on every run, a skill is loaded only when its description fits the task. Name must be lowercase hyphenated and unique.
- **Harnesses** `HARNESS`: Claude Code, Codex, Pi, each with a model list. A harness is available only if a connector that powers it is connected.
- **Connectors** `CONNECTORS` and `S.cn`: GitHub (GitHub App with App ID plus `.pem` key, or personal access token), Claude Code subscription, Claude API key, Codex subscription, OpenCode Go key. Helper functions: `cnOn`, `harnessOk`, `harnessVia`, `harnessNeeds`.
- **Workspaces** `S.workspaces`: `name`, `members`, `runner` (local or docker), `lumi` `{harness, model}`.
- **Workflow** `S.wf`: `src` (the WORKFLOWS.md text), `saved`, `view`, `sel`, `undo`. `wfParse(src)` turns the file into states and issues, `wfSvg` draws it, `wfEdit` rewrites the file from the form controls.
- **Other**: PRs, inbox, milestones, artifacts (owned by a task or a milestone, can hold uploaded files), `COSTRUNS` (seeded random data, 60 days), Lumi messages `S.as`.

### WORKFLOWS.md format

```
## Status name
Owner: you
Agent: Ada, Cole (optional note)        # or "any idle agent" / "any agent"
Next: Other status - when it moves
```
Each `##` heading is a status, `Owner:` or `Agent:` says who handles it, each `Next:` is an arrow. The page flags undefined targets, unreachable statuses, unknown agent names, and board columns missing from the file. Clicking a status or arrow opens a panel that edits the file for you and keeps every other line.

## 7. Screens and what each needs to keep doing

- **Inbox**: act in place (approve, request changes), with a link back to the ticket. Request changes lets you click diff lines to comment.
- **Proposed tasks in the Inbox**: a task an agent proposed for work nobody planned is an Inbox item, listed after every question, stopped task and review, newest first. Its row shows the title, the reason, "Proposed" with the agent and the task it came from, and a checkbox; the selected and the hover background cover the checkbox too. Opening one shows what to do in full, a priority (medium by default), Accept (filed in Backlog, with a "Filed in Backlog" link to the new task) and Dismiss. While any is open, a `Show` filter (`All` / `Proposed`) sits above the list; under `Proposed`, "Select all" checks every one. With any checked, a bar accepts or dismisses them all in one go. Open proposals are not counted in the Inbox badge or the Dock badge and play no sound: a proposal is a suggestion, not something that waits for the person. A task filed this way says "Proposed by <agent> while working on <task>" at the top of its panel.
- **Tasks**: board or list. Project filter is multi-select with "No project". Done tasks are **not loaded by default** (`S.showDone`, an Active / All switch in the toolbar, with "+N" for the hidden done tasks). Anything that fetches tasks for the board or list must respect this. No separate filter box, because global search covers it.
- **Milestones**: the toolbar has an Active | All switch (the same `.seg` as Tasks, `components/ActiveAllSeg.tsx`). Active is the default and hides closed milestones. While closed ones are hidden, All shows how many ("All +1"). If the selected milestone gets hidden, the first visible one is selected. With every milestone closed, Active shows an empty state that points at All. The choice lasts for the session and is not remembered across restarts.
- **Task drawer**: description is not boxed, rich markdown, tasks list with comments and agent runs (summary first, expand for everything), live transcript (follow the agent like a prompt; see **Transcript** below), turns and tool-call counts per task and per run.
- **Transcript** (task side panel and Agents screen): a sticky bar with the now line (pulsing dot, the agent in bold, "Running <tool>: <target>" while a tool has no result, otherwise "Thinking…"; for an ended run, its status chip and how it ended), the turn and tool-call counts with the credential, and an "Expand tool output" button that stays pressed as "Collapse tool output". Entries are two-column rows (22px icon or avatar, then content) in a centred column of at most 880px. Thinking is closed behind a "Thinking ▸" link; tool rows show a spinner and "Running…", then a check and "Done", or an alert and "Error", or "No result" once the run ended, and open to input then output. The task prompt is the first row, a grey bubble labelled "Task prompt · KEY", rendered as Markdown and clamped to its first lines with "Show all". While the run is live and no tool runs, the last row is a pulsing "Thinking…". The message box and Pause belong to "Steer a running agent" (HUL-22).
- **Activity log** (Agents screen): what the agent did, turn by turn, newest first. A line is a time (64px, mono, muted) and a plain sentence; a day label ("Today", "Dec 11") sits where the day changes, an addition to the prototype so lines of different days can be told apart. The server words each line from rows it already keeps (`services/agent_activity`): a run's start gives "Picked up KEY: title"; a finished `open_pr` job gives "Opened pull request #N", or "Updated pull request #N (+a −d)" for a later push; a succeeded run gives "Finished: " and the first line of its summary or of the note the agent left (else "Finished."), or "Stopped to ask: " and its pinned question's first line; a failed run gives "Failed: " and the plain words of its failure category or its error cut before any JSON (else "Failed."); a timed-out run "Ran out of time"; a stopped one "Stopped by a person" or "Stopped.". Quoted text is its first line, cut to 140 characters, shown as text and never as Markdown. Failed and timed-out lines are in the error colour. A page is 50 lines with "Show earlier" under it; the newest page reloads on changes to runs, comments and runner jobs. Clicking a line opens that run's transcript. Tool calls and model-written text are left out. With no lines: "No runs yet". `read_agent_activity` reads the same lines.
- **Agents**: roster left, live diff, transcript and log right. New agent dialog has name, harness, model (depends on harness), AGENTS.md.
- **Skills**: list on the left (name, description, which agents use it), editor on the right with a Used by toggle per agent and the SKILL.md text. New skill takes a SKILL.md (type it or drop a file) and can be attached to agents at creation. Deleting a skill removes it from every agent. New agent and Edit agent dialogs have a Skills chip row and a link to this page.
- **Workflow**: markdown on the left, state diagram on the right, checks and a transitions table below the diagram. The diagram header has zoom out, a percentage that resets to 100% when clicked, and zoom in (50% to 200%, steps 50/67/80/100/125/150/200). ⌘− / ⌘= / ⌘0 and trackpad pinch work too, also while typing in the editor. Zoom only ever scales the diagram: the frame is fixed to the diagram's 100% height (capped at 60vh) and uses `contain: size`, so zooming never widens or pushes the checks and table below. Browser page zoom is swallowed: ⌘ keys on the Workflow screen, pinch (ctrl-wheel, Safari gesture events) anywhere in the app. Zoom resizes the SVG in place without a re-render and keeps the point under the cursor still. In the app: `components/DiagramPane.tsx`, `diagramZoom.ts`, `pageZoom.ts`.
- **Connectors**: grouped list with Connect and Disconnect. Disconnecting removes harness availability and shows warnings on agents and the PR page.
- **Cost control**: tokens and cost over time, per agent, per model, failed runs, cost per task, subscription budgets versus API spend. Built to the dataviz rules: validated categorical palette, stacked columns, ranked bars, meters, and a table twin for every chart.
- **Settings** (one item in the workspace menu): Personal tab (GitHub account, API tokens, what Lumi remembers about you, theme, sounds) and Workspace tab (name, members, registration, Lumi harness and model).
- **What Lumi remembers about you** (Settings → Personal, after API tokens, also on a phone): the signed-in person's private notes in the current workspace, one row each with its kind, title, body, "Saved by Lumi" or "Saved by you", the date of its last change and a Remove button. Remove deletes the note at once, with no confirmation; a refusal shows in that row and the row stays. Shared notes are not listed and have no screen yet. With none: "Nothing yet. Tell Lumi how you like things done and it will remember." Files: `components/LumiNotes.tsx`, `notesApi.ts`.
- **Welcome / connect screen**: connect to this Mac or to a server. Simulated errors for hosts containing "offline" or "down", password `wrong`, token `invalid`.

## 8. How to edit and check your work

*How the prototype's one file was edited. For the app, follow `AGENTS.md` and its checks instead.*

1. Make **small direct edits**. The file is large, so use targeted replacements. For anything over a few lines, write a small script that asserts each target string occurs exactly once before replacing it.
2. After every edit, syntax-check the script block: extract the last `<script>` and run `node --check` on it.
3. A stub-DOM run is worth doing for new views: run the script in a `vm` context with a proxy `document`, then call view functions (`tasksView()`, `wfOut()`, and so on) and assert on the HTML they return.
4. Say honestly in the hand-off that nothing was opened in a browser if that is the case.

### Traps that have already bitten

- **Name collisions.** Everything is a global in one script. `planFor(a, t)` already exists for agent plans, so Lumi's planner is `lumiPlanFor`. Search for a name before you define it.
- **Temporal dead zone.** `logoSvg` must be a hoisted `function`, because the welcome block runs before later `const` declarations. A `const` used early crashed the whole app once and hid the logo and Lumi.
- **Regex over-matching** deleted three icons from the icon dictionary once. Check `P` (icons) after bulk edits.
- **The `render()` function** replaces `#main` and the drawer. Anything that must keep focus or open state (popovers, typing) needs care. `render()` closes the mention list and re-renders Lumi.
- **`.md` inline rendering** also turns known `@names` into mention tags through `inline()`.
- **Dialog popovers**: a popover opened from inside a modal `<dialog>` must be a child of that dialog.

## 9. Voice and copy

- Plain, short, specific. Say what the thing does. Contractions in anything a person or agent "says" (`I'll`, `I'm`, `it doesn't`).
- No em dashes in UI copy (use a comma, colon or full stop). The only dash allowed is the empty-value dash in tables.
- Avoid: seamless, powerful, unlock, leverage, effortless, "Let's", "Here's", "honest". Avoid tidy triplets and bold-headed bullet lists in chat replies.
- Prefer concrete reasons over hedging ("a spreadsheet will try to run them" beats "this may cause issues").
- The sparkle icon is only for Lumi's own avatar and pill. Do not put it on buttons.
- Labels the owner picked: **Ask Lumi** (pill), **Plan** via comment (no Plan button), **Ready** and **Unplanned**, **Blocked**, **No project**, **Workflow**, **Connectors**, **Settings**.
- Error text is inline under the field (`.err`), never an alert.

## 10. Decisions already made (do not reverse without asking)

- Project list is **not** in the sidebar. Projects are a page and a task filter.
- The "New task" box has no title field. The first line becomes the title. Project, priority and assignee sit on one line at the bottom, right-aligned. Buttons: Create and Create and add another. Files are dragged in, with no Attach button (same for New artifact).
- Task drawer is a **floating 80% overlay** with maximize and a dock option.
- Board cards are flush with a thin bottom border only. Cards have top and bottom padding.
- No border or background on the workspace selector.
- The GitHub-sync button at the bottom left was replaced by the workspace selector.
- Dark mode lives under **Personal** settings, and themes are personal. The original dark theme must stay as "Dark" under Default.
- Menu bar icon is simple and colour coded: idle ring, running ring with dot, unread disc. **Unread beats running.** The menu bar window shows the newest unread items, and each item opens the right place.
- Lumi: bottom-right pill that expands to a panel. When asked to change something it acts at once and lists each action in the panel, with Undo where the change can be put back.
- Logo and icon: a plain filled circle in `#6f86d6`, same everywhere. The app icon is a white rounded square with the dot at about 53% of the tile width.
- Plan state is two-valued. "Plan outdated" was removed on purpose.
- The Lumi conversation on REL-110 is a deliberate sample of "ask Lumi to plan and give feedback".

## 11. Open items and suggested next steps

*The first prototype's open items, kept for history. Most are built in the app since; none of them is a task list.*

- Mentions are visual only. They do not yet notify an agent's transcript or the inbox.
- The saved workflow is a drawing and validator. It does not yet decide which agent may take which task.
- Agents cannot block tasks live. The blocked samples (REL-106 by a person, ATL-112 by Dana) are static.
- Lumi's harness and model setting only changes what the panel displays.
- Skills are not yet used by any run. Importing a skill from a GitHub repository or a folder, and per-harness checks that the skill format is supported, are not built.
- Everything is unverified in a real browser. First job for the next agent: open `index.html`, click through each screen in light and dark, and fix what is off.
- Tauri wiring, real GitHub and agent runners, and persistence are all still to build.

## 12. Routines

**Not built yet (HUL-66).** The app has no Routines screen, no sidebar item and nothing that runs on a schedule. This is the design to build to.

A routine is a scheduled report that Lumi posts in the Lumi panel. Routines can only be created by asking Lumi (there is no New routine button). Sidebar item **Routines** (after Skills, badge = active count) is a split view like Skills: roster of `.acard` rows (name, Active/Stopped chip, schedule, next run) and a detail pane (prompt, schedule, Stop/Start, Run now, run history, Delete with inline confirm). The detail pane does not show the report; results appear in Lumi's panel. It will sit between Skills and Workflow in the order of section 3.

- Data: `S.routines` `{id,name,kind,every,at,dow,on,prompt,runs[]}`. Kinds: `cost` (API spend per project over the last 7 days, from `COSTRUNS`), `prs`, `blocked`, `custom`.
- Creating: Lumi recognises a recurring-report request, creates the routine at once and shows the routine card (section 13). There is no Apply step.
- Delivery: `rtRunNow` posts a Lumi message with `html:rtReportHTML(r)` (rendered under the message text) and opens the panel.
- Nothing runs on a schedule in the prototype. Last and next run times are sample text.

## 13. Lumi interactions

Built in the app, except Lumi's questions in the Inbox, which are HUL-135 and marked below.

Lumi acts when asked and then shows what it did. There is no Apply card (HUL-101). In the app: `screens/Lumi.tsx`, `components/LumiActions.tsx`, `LumiSources.tsx`, `LumiChips.tsx`, `LumiActivityRow.tsx`. Lumi works only through the person tools (`AGENTS.md`, Person tools), so what it can do is what the person can do.

- **Reading state:** a reply with `reading` shows a spinner row, then fills in the answer and `sources` (links that open the task). In the app: `LumiReading` in `components/LumiSources.tsx`.
- **Action list (`m.acts`):** one row per action with a glyph and a hidden word, so state never relies on colour: done (green check), skipped (grey dash, with reason), refused (red cross, with reason). Rows link task IDs. Reversible rows carry `undo` and show an Undo link. Cancelling a run acts at once and is marked "This can't be undone".
- **Asking back:** a plain question plus quick-reply chips (`chips`), which send themselves as the answer.
- **Routine card (`m.rtCard`):** created at once, with Change time (inline time field) and Open routine.
- **Lumi speaks first:** `rtPost` adds a message with `from:'routine'`, a "routine" tag and a Full report button. Full report opens the report in place and the panel goes wide. While Lumi is closed it counts as unread: the Ask Lumi pill shows a badge and a small peek chip above it.
- **Not built yet (HUL-135).** **Inbox:** `k:'ask'` items ("Lumi asks · REL-110") show the question and an Answer box. Answering adds your reply to the task.
- **Task activity:** comments with `act` render as "Lumi, for you · started this task" on a soft accent row, separate from your own comments and from agents. Use `lumiLog` / `lumiUnlog` when Lumi changes a task.
- Sample data uses ATL, REL, DOC and TSK IDs, so the examples use those.

## 14. Sub-tasks

Built in the app. Sub-tasks are ordinary tasks joined to a parent by a `part_of` link that carries their position (`docs/DATA-MODEL.md`); the prototype's `parent` field and `subOrder` array are that link. There is no tree anywhere.

- **One gate.** Sub-tasks are added, linked, reordered and detached in one place only: the parent's drawer. There is no Parent dropdown in the side column. Everywhere else just routes there: right-click on a top-level card offers "Add or link sub-tasks…", which opens the drawer with the field focused, and right-click on a sub-task offers "Open parent REL-104".
- **One level deep.** A sub-task cannot have its own sub-tasks. The link picker shows tasks that already have children greyed out and tagged "has sub-tasks". The server refuses sub-tasks under a sub-task, whoever asks, Lumi included. A sub-task that turns out too big is split into siblings under the same parent: it stays as the first piece and the others follow it in the order (HUL-189).
- **Board and list show parents only** by default (`S.subs === 'parents'`). The toolbar has a **Parents | Flat** switch (the existing segmented `.seg`, not a new pill). It only appears when any sub-task exists. It is named Flat, not All, so it doesn't sit next to Active | All with the same word. The choice is remembered on the device.
- **The marker** (`subMark(t)`, class `.submark`) is a small chip: sub-task icon, `done/total`, a bar 48px wide whatever the number of children, coloured by status in their order, then signals for hidden work. Up to 12 children the bar holds one tick each, and the ticks share its width; above 12 it is one bar divided into runs of neighbouring children with the same status, each as long as its share. Blocked children add the round Blocked status icon in red, the same symbol as the Blocked column and the status menu, and the marker's tooltip names them ("Blocked: KEY, KEY"). The prototype uses the alert icon there; the app departs from it by Reza's decision of 2026-12-14. The card carries no "Blocked:" chip, so nothing on it is wider than the card; the chip is shown beside the Sub-tasks heading in the task panel. Children in review add the check icon, and a child with a running agent adds the pulse dot. Each signal has its own icon, never colour alone. Click or press Enter on it for a menu listing the children (ID, status, assignee, title). Picking one opens its drawer. In the app: `components/SubTaskMarker.tsx`.
- **The drawer is where the work is.** A parent's drawer has a Sub-tasks section under Files: progress bar, one row per child (open it, detach with the X) and an add-or-link field. A child's drawer shows a read-only "Part of REL-104" link at the top and has no Sub-tasks section. In the app: `components/SubTasksSection.tsx`, `SubTaskAdd.tsx`, `PartOf.tsx`.
- **Order.** The parent keeps `subOrder`, an array of child IDs. `kids(id)` sorts by it, with unknown children after in their existing order. That order is used everywhere children are listed: the drawer, the marker menu and the roll-up table. Three ways to reorder, all in the drawer: drag the row itself (the whole `.mt-row` is draggable; the six-dot `.mt-grip` that shows on hover and focus is only a hint) with a line above or below the target row, ⌥↑ / ⌥↓ on a focused row, or right-click a row for Move up, Move down, Move to top.
- **Add or link** (`#sub-in`, a combobox with `#sub-sug`). Typing shows "Create '…'" first, then up to six open tasks that match by ID or title, same project first. Tasks already under another parent are tagged "in REL-…" and picking one moves it. ↑/↓ moves, Enter picks, Esc clears. New sub-tasks inherit project, priority and milestone. New and linked tasks go to the end of the order.
- **Undo, not confirm.** Adding, linking and detaching each show a toast with Undo for five seconds (`toast(msg, undo)`). Linking a task that was under another parent says so in the toast.
- **Runs and cost roll up to the parent.** In Activity, a parent's effort strip defaults to the total across itself and its children (`S.roll`, With sub-tasks | This task only). A small breakdown table under it (`rollTable`, classes `.roll*`) has one 36px row per task: status icon, ID and title, runs (failures in red under the count), tokens, cost, and a thin share-of-cost bar. The parent's own row reads "This task", tasks with no runs show a dash, and each child row opens the child. Don't reuse `.rb*` here: those classes belong to Cost control's agent bars, and an earlier clash collapsed this table into two columns. Child runs also appear in the parent's run list, tagged with the child's ID. Cost control is unchanged, because every run still belongs to exactly one task. In the app: `components/EffortRoll.tsx`.
- **A parent's status follows its sub-tasks (HUL-174).** The server derives it and stores it; the rule is the table in `docs/WORKFLOW.md`, "A parent's status". A parent is not worked by an agent (the planning turn `plan_again` starts aside) and has no pull request. Moving a parent to Done, or pressing Merge on it, while a sub-task is unfinished is refused with the reason. Moving a parent to To do or back to Backlog moves its sub-tasks that have not started. A parent In progress with a blocked sub-task carries a red marker naming it.
- **Lumi's break-down** creates real sub-tasks under the task, with the group heading "New sub-tasks". Work Lumi files that belongs together is a parent with sub-tasks from the start, in running order. The parent's description says what the whole is for and why, with no list of its sub-tasks and no checklist; each sub-task's "Done when" covers its own part. Lumi adds no `after` link between sub-tasks that share a repository, and removes one when it moves an existing task under a new parent; an `after` link stays only between sub-tasks in different repositories, where the order holds nothing (`docs/DATA-MODEL.md`). These rules are Lumi's instructions (`crates/server/src/lumi.md`), not code.
- **Prototype sample data:** REL-104 has four sub-tasks (REL-111 to REL-114) in done, in progress, blocked and in review. None of them has a live agent run in the sample, so the pulse signal only shows if a child's assignee is running on that child.

## 15. Connectors

**Partly built.** The app's Connectors screen (`screens/Connectors.tsx`) has the connectors and the decision model below, but not yet this row shape: today every GitHub permission carries its own chip, and the decision model is a row with a status chip and a dropdown for "Served by". No task is filed for the change yet. What each connector stores and gives a run is in `docs/CONNECTORS.md`.

Every connector row has the same shape, so rows with details line up with rows without them.

- **Header line, always the same height.** Icon tile, the name, one muted meta line (`account · kind · what it enables`, no repeated words), then the status chip and the Connect or Disconnect button. These sit in `.cn-head` and never move down when the row has details.
- **Details go under the header, indented to the text column** (`.cn-det`), one `.cn-line` each at the compact height.
  - **GitHub permissions** are a disclosure: "Permissions · 8 granted on theskilllab · All repositories", the last check time and a refresh icon button. Opened, it's a hairline list of permission, read or write, and what Hulahoop uses it for. There's no chip on granted rows. Only a missing permission gets a warning chip, and it also shows in the collapsed line so it can't hide. Connecting with a personal access token in the sample leaves Workflows write and Issues write missing, to show that state.
  - **Plans** (Claude, Codex, OpenCode Go) are an inline "Plan ▾" compact dropdown (`.select.cn-sel`), never a full-width field.
- **Chips only flag exceptions.** Connected, Not connected and Missing. Never one chip per row of a list that all say the same thing.
- **The decision model is a setting, not a connector.** It has its own section with no status chip and uses the label-and-value grid (`.cn-props`) like the task drawer. "Served by" is a segmented OpenCode Go | OpenRouter switch, only when an OpenCode Go key is connected. Without one it reads OpenRouter. If the chosen provider isn't connected, the Billing line says so and offers "Connect OpenRouter", and the model dropdown is disabled. The billing line says what it costs: counts against the Go plan, or per token on OpenRouter.
- **Agent access connectors:** Claude subscription, Claude API key, Codex subscription and OpenCode Go key, as section 6 lists them. Pi has no login of its own: it runs on whichever of these serves the agent's model. An OpenRouter key serves the decision model only. The old "Pi login" row is gone.

## 16. GitHub issue sync

**Not built yet (HUL-67, HUL-96).** The app does not sync GitHub issues. This is the design to build to.

- **Set per repository, in the project dialog.** Each linked repository row has an inline "Sync issues ▾" compact dropdown (`.select.cn-sel`, `data-pjsync`): Off (default), Two-way, Inbound only. Not in Workspace settings or Connectors, since it belongs to one repository. Stored in `S.repoSync[repo]`, written on Save.
- **Two-way** means tasks *in a milestone* sync with issues, and so do their milestones. **Tasks without a milestone are never pushed.** The hint under the row says so in bold. New issues on GitHub come in as Backlog tasks.
- **Inbound only** means new issues become Backlog tasks, and nothing goes back.
- **GitHub stays plain.** Hulahoop puts no status labels and no progress notes on an issue, and nothing it writes there carries Hulahoop branding.
- **Hint line** (`.pj-sh`) under a row only when it says something: the chosen mode, a warning chip if GitHub isn't connected or Two-way lacks Issues write, or "Sync stops…" when switching an active repository to Off. Turning sync off never deletes links.
- **Which repository a task goes to** is decided by the backend and deliberately not shown.
- **Where it shows:** a small sync icon on synced repository chips on project cards. `#231` with the issue icon in a card's meta row. A "GitHub issue" property in the drawer that explains the state when there's no issue yet ("Add it to a milestone to sync it", "Becomes an issue on the next sync", "This project only takes issues in"). A "Synced to GitHub as a milestone on …" line in milestone detail. Tasks created from an issue start their activity with a neutral "From GitHub · created from issue #240 by @user" row (`.act.gh`), distinct from Lumi's blue row and from comments.
- **Sample:** relay-api is Two-way (REL-104 #231, REL-098 #226, REL-115 came in from #240, REL-106 has no milestone so it stays local). atlas-web is Inbound only (ATL-116 came in from #88). docs-site is Off.

## 17. Milestones and releases

**Built.** A release is a tag on one repository, made from a milestone; it is not a milestone. Every request goes through `src/releaseApi.ts`, and components know only its types.

- **The Releases section** sits on a milestone's page above Artifacts (`components/MilestoneReleases.tsx`, `ReleasesSection.tsx`). The heading reads "Releases · n" with a "New release" button, disabled with "Link a repository to the project first" while no repository can take one. A row is an `.mt-row` button: the version in mono, the name when set, the repository, a dashed "Draft" or an ok "Published" chip, "Pre-release" when it is one, "n tasks" and the date (published, else last saved). When the GitHub connection lacks Contents write on one of the repositories, the heading carries a warn chip "Missing · Contents write" (title "Publishing needs Contents write on the GitHub connection"); other missing pieces show no chip, and publishing refuses with the server's sentence. The same version on several repositories sits together, groups ordered by their newest date. Empty: "No releases yet", with a sentence on what a release becomes.
- **Repositories offered** are the milestone's project's; a workspace milestone offers every project's.
- **The sheet** (`components/ReleaseSheet.tsx`, its state in `src/releaseForm.ts`, run by `src/useReleaseSheet.ts`) is a dialog built like New milestone. Fields in order: Version (required) and Name (placeholder: the version) on one row; the tasks ("In the notes · 5 of 7", a tick per task, "Unticked tasks stay out of the release notes."); Release notes; Repository (only with more than one) beside Target branch or commit (mono, the repository's base by default); "Fixed to `<short commit>`" once saved; "Mark as a pre-release". Titles: "New release", "Edit draft release", "`<version>` · `<name>` · published". Footer: Cancel, Delete draft (saved drafts only, after asking), Save draft, which saves and closes, and "Publish to GitHub". A refusal shows above the footer and keeps what was typed.
- **The server writes the notes.** Until the person writes in the notes box, the sheet shows the server's text for the current repository, target and ticks, asks for it again on each change (the target after a 400 ms pause) and saves `notes: null`. A change counts as the person's only while the box has focus; once made, ticks and repository changes leave the notes alone.
- **Version and target follow the repository** until the person types in that field. The ticks reset to all on a repository change. The app does not judge a version; it only requires one. Pre-release follows a suffix on the version (`v2.0.0-rc1`) until the person toggles it.
- **The CI line** sits under Repository and Target (`components/ReleaseCiLine.tsx`, run by `src/useReleaseCi.ts`). The server reads CI only for a saved draft's fixed commit, so the line shows only while the target is as saved; a new draft, or one whose target was changed, reads "Save the draft to check CI.". It shows "CI passing", "CI failing" with the failed check's name, "CI running" (no count: the server gives none) or "No CI result" with the server's reason, then "`<target>` · `<short commit>`", and an icon button "Check CI again". It is asked when a saved draft opens and on that button, never as the target is typed. It never disables anything. Unlike the prototype, it does not follow the target as it is typed and does not count checks.
- **Publishing** (`components/ReleasePublish.tsx`): "Publish to GitHub" saves the draft, reads its CI, then asks once in a review bar: "Create tag `<version>` on `<repository>` and publish?". When CI is not passing the question repeats it ("CI is failing: build-docs.", "CI is still running.", "CI has no result.") and the button is a red "Publish anyway"; otherwise a primary "Publish". While the question is up the fields are locked, so what is published is what was saved; "Not yet" closes it and the draft stays saved. Confirming publishes without saving again, since a save re-resolves the target to the branch head. A refusal (version taken, permission missing, GitHub failed or did not answer), at the save or the publish, shows above the footer and the draft is kept. Once published the sheet closes and a toast says "Published `<version>` on GitHub".
- **A published release** opens read-only, with Close and "View on GitHub".
- **"Released in"** in the task panel, for a done task: the version, as a link that opens the release on its milestone's page when Hulahoop stores it, plain otherwise; "Unreleased" when it is merged and in no release yet.
