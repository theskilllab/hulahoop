import type { RunDecision } from "../api";

/** What a reading that stopped a turn read, in words, by its kind and answer. */
const READ_AS: Record<string, string> = {
  "turn_ending/asking_a_person": "asking a person",
  "turn_ending/could_not_do": "saying the work could not be done",
  "needs_person/a_decision": "needing a decision from a person",
  "needs_person/a_secret": "needing a secret, key or sign-in",
  "needs_person/access": "needing access or a permission",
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
