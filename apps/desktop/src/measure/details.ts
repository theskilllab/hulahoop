/**
 * Invented long content for the measuring check's details: a question, a task
 * description and a pull request's diff, each long enough that its pane scrolls
 * on a phone, so Back can be measured after scrolling to the end.
 */

const PARAGRAPH =
  "The printed statement must match the screen: every currency column lines up with the totals row, and a refund shows as a negative amount on its own line. ";

/** A task description of twelve paragraphs. */
export const LONG_BODY = Array.from({ length: 12 }, () => PARAGRAPH.repeat(3)).join("\n\n");

/** An agent's question long enough to fill a phone's screen several times. */
export const LONG_QUESTION = `Should the statement show amounts in the customer's currency, or always in euros with the customer's currency beside it? ${PARAGRAPH.repeat(12)}`;

/** A unified diff of `lines` added lines in one hunk. */
function patch(lines: number): string {
  const added = Array.from({ length: lines }, (_, line) => `+  total += row.amounts[${line}] ?? 0; // column ${line + 1} of the statement`);
  return [`@@ -0,0 +1,${lines} @@`, ...added].join("\n");
}

const FILES = ["src/statement/export.ts", "src/statement/columns.ts", "src/statement/totals.ts", "src/deliver.ts"].map((path) => ({
  path,
  previousPath: null,
  status: "modified",
  additions: 30,
  deletions: 0,
  patch: patch(30),
}));

/** A pull request as its detail loads it: the row it was opened from, a long diff, nothing blocking review. */
export function pullRequestDetail(pullRequest: Record<string, unknown>) {
  return {
    pullRequest,
    body: PARAGRAPH,
    files: FILES,
    comments: [],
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
