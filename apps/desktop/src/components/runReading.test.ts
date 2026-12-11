import { describe, expect, it } from "vitest";
import type { RunDecision } from "../api";
import { readingLine } from "./runReading";

const decision = (over: Partial<RunDecision>): RunDecision => ({
  kind: "needs_person",
  answer: "nothing",
  probability: 0.9,
  used: false,
  reader: "Jev",
  ...over,
});

describe("readingLine", () => {
  it("names a choice to overrule as the reason a turn stopped", () => {
    const used = decision({ answer: "an_overrule", probability: 0.78, used: true });
    expect(readingLine([decision({ kind: "turn_ending", answer: "handing_over" }), used])).toBe(
      "Jev read it as a choice you may want to overrule (0.78)",
    );
  });

  it("says the agent could not go on when it stopped on a need", () => {
    const used = decision({ answer: "an_answer", probability: 0.8, used: true });
    expect(readingLine([used])).toBe("Jev read it as unable to go on without an answer (0.80)");
  });

  it("keeps the words of an answer that is no longer asked", () => {
    const used = decision({ answer: "a_decision", probability: 0.9, used: true });
    expect(readingLine([used])).toBe("Jev read it as needing a decision from a person (0.90)");
  });

  it("shows nothing when no reading stopped the turn", () => {
    expect(readingLine([decision({ answer: "a_warning", probability: 0.95 })])).toBeNull();
    expect(readingLine(undefined)).toBeNull();
  });
});
