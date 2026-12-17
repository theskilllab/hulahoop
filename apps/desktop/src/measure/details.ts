/**
 * Invented long content for the measuring check's details: a question, a task
 * description and a pull request's diff, each long enough that its pane scrolls
 * on a phone, so Back can be measured after scrolling to the end. The pull
 * request's diff also has a line wider than a phone, a file past the fold and
 * a saved comment, for the pull request's own check.
 */

const PARAGRAPH =
  "The printed statement must match the screen: every currency column lines up with the totals row, and a refund shows as a negative amount on its own line. ";

/** A task description of twelve paragraphs. */
export const LONG_BODY = Array.from({ length: 12 }, () => PARAGRAPH.repeat(3)).join("\n\n");

/** A code path with no place to break: it must wrap inside a phone's width all the same. */
export const LONG_PATH = "crates/server/src/engine/issues.rs::request_changes_as";

/** A fenced block with one 160-character line, which scrolls inside its own box and not the page. */
const LONG_FENCE = ["```", "renderRow({ label: \"Total\", amounts: columns.map((column) => sum(column.rows)), currency: statement.currency });".padEnd(160, " /").slice(0, 160), "```"].join("\n");

/** An agent's question long enough to fill a phone's screen several times, with a long path and a wide code block. */
export const LONG_QUESTION = `Should the statement show amounts in the customer's currency, or always in euros with the customer's currency beside it? The rule sits in \`${LONG_PATH}\`. ${PARAGRAPH.repeat(12)}\n\n${LONG_FENCE}`;

/** A proposal shaped like the HUL-313 one: inline code with a long path, a three-item list and a wide code block. */
export const LONG_PROPOSAL_BODY = [
  `Where: \`${LONG_PATH}\` and \`crates/server/src/mcp/effects.rs\`. What: the reviewer's reply to a request for changes is dropped when the task has moved on, so the developer never reads it. ${PARAGRAPH}`,
  "Done when:\n\n- a reply after the move is kept on the task\n- the developer's next turn reads it\n- a test pins both",
  LONG_FENCE,
].join("\n\n");

/** A from-task title too long for one line on a phone, so the meta line must wrap. */
export const LONG_FROM_TITLE = "Keep the reviewer's reply to a request for changes when the task has already moved on";

/** Why a proposal was made, in two sentences. */
export const LONG_REASON = "The reply is lost without a trace, and nobody notices until the developer repeats the same mistake. It was found while working on the request-changes path, not asked for.";

/** A unified diff of `lines` added lines in one hunk. */
function patch(lines: number): string {
  const added = Array.from({ length: lines }, (_, line) => `+  total += row.amounts[${line}] ?? 0; // column ${line + 1} of the statement`);
  return [`@@ -0,0 +1,${lines} @@`, ...added].join("\n");
}

/** A file whose path is too long for a phone's header, so the header cuts it. */
export const LONG_LINE_PATH = "src/statement/printing/layouts/landscape/currency-columns/render-the-totals-row.ts";

/** A changed line of 160 characters: wider than any phone, so its file scrolls sideways. */
const LONG_LINE = `const totalsRow = renderRow({ label: "Total", amounts: columns.map((column) => sum(column.rows)), currency: statement.currency, align: "right" });`.padEnd(160, " /").slice(0, 160);

/** A hunk header, context, one removed and one added long line, and context. */
const LONG_LINE_PATCH = ["@@ -10,3 +10,3 @@", " const columns = layout.columns;", `-${LONG_LINE.replace("Total", "Sum")}`, `+${LONG_LINE}`, " return columns;"].join("\n");

/** A file past the fold, so the pane draws "Show diff" for it. */
export const BIG_FILE_PATH = "src/statement/fixtures/ledger.ts";

const FILES = [
  ...["src/statement/export.ts", "src/statement/columns.ts", "src/statement/totals.ts", "src/deliver.ts"].map((path) => ({
    path,
    previousPath: null,
    status: "modified",
    additions: 30,
    deletions: 0,
    patch: patch(30),
  })),
  { path: LONG_LINE_PATH, previousPath: null, status: "modified", additions: 1, deletions: 1, patch: LONG_LINE_PATCH },
  { path: BIG_FILE_PATH, previousPath: null, status: "added", additions: 600, deletions: 0, patch: patch(600) },
];

/** A saved comment on the long added line. */
const COMMENTS = [
  {
    id: "c-long",
    path: LONG_LINE_PATH,
    line: 11,
    side: "RIGHT",
    body: "Should the totals row wrap on a narrow statement?",
    authorLogin: "northwind-reviewer",
    createdAt: "2026-12-01T09:00:00Z",
    pending: false,
    onlyInHulahoop: false,
  },
];

/** A pull request as its detail loads it: the row it was opened from, a long diff, nothing blocking review. */
export function pullRequestDetail(pullRequest: Record<string, unknown>) {
  return {
    pullRequest,
    body: PARAGRAPH,
    files: FILES,
    comments: COMMENTS,
    reviews: [],
    checks: [],
    mergeMethods: ["SQUASH"],
    lastMergeMethod: null,
    canReview: true,
    reviewBlockedReason: null,
    canApprove: true,
    approveBlockedReason: null,
    canMerge: true,
    mergeBlockedReason: null,
    canDeleteBranch: false,
  };
}
