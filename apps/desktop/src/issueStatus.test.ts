/** Asking the server what became of a task that left the app's list. */
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("./api", () => api);

import { loadIssueStatus } from "./issueStatus";

beforeEach(() => api.gql.mockReset());

describe("loadIssueStatus", () => {
  it("asks for the task's status by id and answers it", async () => {
    api.gql.mockResolvedValue({ issue: { id: "t1", status: "done" } });
    expect(await loadIssueStatus("t1")).toBe("done");
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toBe("query ($id: UUID!) { issue(id: $id) { id status } }");
    expect(variables).toEqual({ id: "t1" });
  });

  it("answers null when the task is gone", async () => {
    api.gql.mockResolvedValue({ issue: null });
    expect(await loadIssueStatus("t1")).toBeNull();
  });
});
