/**
 * The tablet fixtures answer what the app asks when it is shown, and nothing
 * it would only ask if showing a screen changed something: showing a skill
 * saves nothing, so there is no `updateSkill` answer to give.
 */
import { describe, expect, it } from "vitest";
import { TABLET_FIXTURES } from "./tabletData";

describe("the tablet fixtures", () => {
  it("hold no updateSkill answer, because showing a skill does not save it", () => {
    expect(Object.keys(TABLET_FIXTURES)).not.toContain("updateSkill");
  });
});
