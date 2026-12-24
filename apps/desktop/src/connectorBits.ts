/** The entry whose "plan" is the model it asks. */
export const DECISION = "decision";

/** Entries that sign in on the provider's own page, and the name the toast uses. */
export const SIGN_IN: Record<string, string> = { "claude-sub": "Claude", "codex-sub": "Codex" };

/** What went wrong, as the sentence to show: an error's message, or the thrown value as text. */
export const message = (problem: unknown) => String(problem instanceof Error ? problem.message : problem);
