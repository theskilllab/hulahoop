import { gql, LUMI_ACTION_FIELDS, type LumiSource } from "./api";

/** A change Lumi made, or tried to make, for a person. */
export interface LumiAction {
  /** The recorded call's id; Undo names it. */
  id: string;
  state: "done" | "refused";
  /** The panel's row: "Moved HUL-3 to todo". */
  text: string;
  /** The task's activity row: "moved this task to todo". */
  activity: string;
  /** Why the change was refused, on a refused row. */
  reason: string | null;
  /** The heading the row is listed under, if any. */
  group: string | null;
  task: LumiSource | null;
  /** `available`: Undo can put it back; `undone`: it was; `never`: the change is never undone. */
  undo: "available" | "undone" | "never" | "none";
  /** The name of the person Lumi acted for. */
  for: string;
  /** Whether Lumi acted for the signed-in person. */
  forMe: boolean;
  createdAt: string;
}

/** Something Lumi chose not to do, with the task it concerns when it names one. */
export interface LumiSkipped {
  task: LumiSource | null;
  reason: string;
}

/** Puts back one of Lumi's changes; the returned row reads `undo: "undone"`. Throws the tool's refusal. */
export async function undoLumiAction(callId: string): Promise<LumiAction> {
  const data = await gql<{ undoLumiAction: LumiAction }>(
    `mutation ($id: UUID!) { undoLumiAction(callId: $id) { ${LUMI_ACTION_FIELDS} } }`,
    { id: callId },
  );
  return data.undoLumiAction;
}

/** Answers the question Lumi left on a task; the answer becomes the person's comment. Throws the refusal. */
export async function answerLumiQuestion(issueId: string, answer: string): Promise<void> {
  await gql<{ answerLumiQuestion: { id: string } }>(
    `mutation ($issueId: UUID!, $answer: String!) { answerLumiQuestion(issueId: $issueId, answer: $answer) { id } }`,
    { issueId, answer },
  );
}
