import { describe, expect, it } from "vitest";
import type { ReleaseRow } from "./releaseApi";
import { groupByVersion } from "./releaseRows";

const row = (over: Partial<ReleaseRow>): ReleaseRow => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.0.0",
  name: null,
  state: "draft",
  prerelease: false,
  taskCount: 0,
  date: "2026-03-01T12:00:00Z",
  ...over,
});

describe("groupByVersion", () => {
  it("keeps the same version together, newest group first, rows by repository", () => {
    const rows = [
      row({ id: "a1", version: "v1.0.0", repoName: "server", date: "2026-03-01T12:00:00Z" }),
      row({ id: "b1", version: "v1.1.0", repoName: "app", date: "2026-04-01T12:00:00Z" }),
      row({ id: "a2", version: "v1.0.0", repoName: "app", date: "2026-05-01T12:00:00Z" }),
    ];
    const groups = groupByVersion(rows);
    // v1.0.0's newest row (May) is newer than v1.1.0's (April).
    expect(groups.map((group) => group.version)).toEqual(["v1.0.0", "v1.1.0"]);
    expect(groups[0].rows.map((entry) => entry.id)).toEqual(["a2", "a1"]);
    expect(groups[1].rows.map((entry) => entry.id)).toEqual(["b1"]);
  });

  it("gives nothing for no rows", () => {
    expect(groupByVersion([])).toEqual([]);
  });
});
