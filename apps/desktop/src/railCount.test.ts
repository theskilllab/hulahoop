import { describe, expect, it } from "vitest";

import { badgeText, navName } from "./railCount";

describe("badgeText", () => {
  it("shows the number up to 99", () => {
    expect(badgeText(1)).toBe("1");
    expect(badgeText(99)).toBe("99");
  });

  it("caps anything over 99 at 99+", () => {
    expect(badgeText(100)).toBe("99+");
    expect(badgeText(1234)).toBe("99+");
  });
});

describe("navName", () => {
  it("says the count after the label", () => {
    expect(navName("Inbox", 3)).toBe("Inbox, 3");
    expect(navName("Pull requests", 120)).toBe("Pull requests, 120");
  });

  it("leaves the name alone with no count or zero", () => {
    expect(navName("Inbox")).toBeUndefined();
    expect(navName("Inbox", 0)).toBeUndefined();
  });
});
