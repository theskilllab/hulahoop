import type { RunDecision } from "../api";

/**
 * What a reading that stopped a turn read, in words, by its kind and answer.
 * `a_decision` and `something_else` are no longer asked; they stay for runs
 * read before they were retired.
 */
const READ_AS: Record<string, string> = {
  "turn_ending/asking_a_person": "unable to go on until a person answers",
  "turn_ending/could_not_do": "saying the work could not be done",
  "needs_person/an_answer": "unable to go on without an answer",
  "needs_person/an_overrule": "a choice you may want to overrule",
  "needs_person/a_secret": "unable to go on without a secret, key or sign-in",
  "needs_person/access": "unable to go on without access or a permission",
  "needs_person/a_decision": "needing a decision from a person",
  "needs_person/something_else": "needing something only a person can supply",
};

/**
 * The run card's line for the reading Hulahoop acted on, or null when it
 * acted on none. A reading of how the turn ended says what it read; a
 * failure's reading names only the model.
 */
export function readingLine(decisions: RunDecision[] | undefined): string | null {
  const used = decisions?.find((decision) => decision.used && decision.probability !== null);
  if (!used) return null;
  const sure = (used.probability as number).toFixed(2);
  if (used.kind === "failure") return `Read by ${used.reader} (${sure})`;
  const read = READ_AS[`${used.kind}/${used.answer}`] ?? (used.answer ?? "").replace(/_/g, " ");
  return `${used.reader} read it as ${read} (${sure})`;
}
