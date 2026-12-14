import { describe, expect, it } from "vitest";
import { requestRelease, takeRequest } from "./releaseOpen";

describe("releaseOpen", () => {
  it("hands a request over once", () => {
    expect(takeRequest()).toBeNull();
    requestRelease({ milestoneId: "m1", releaseId: "r1" });
    expect(takeRequest()).toEqual({ milestoneId: "m1", releaseId: "r1" });
    expect(takeRequest()).toBeNull();
  });

  it("keeps only the latest request", () => {
    requestRelease({ milestoneId: "m1", releaseId: "r1" });
    requestRelease({ milestoneId: "m2", releaseId: "r2" });
    expect(takeRequest()).toEqual({ milestoneId: "m2", releaseId: "r2" });
  });
});
