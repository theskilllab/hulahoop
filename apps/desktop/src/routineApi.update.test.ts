/**
 * `updateRoutine` sends only what it is given: a key left out stays as it is
 * on the server, so Change time must never send the name or the prompt.
 */
import { describe, expect, it, vi } from "vitest";
import { gql } from "./api";

vi.mock("./api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./api")>()),
  gql: vi.fn(),
}));

import { updateRoutine } from "./routineApi";

const returned = { id: "r1", name: "Garden recap", schedule: "Daily at 09:30", at: "09:30", deleted: false };

describe("updateRoutine", () => {
  it("sends the id and only the keys given, and returns the routine as the card shows it", async () => {
    vi.mocked(gql).mockResolvedValue({ updateRoutine: returned } as never);
    expect(await updateRoutine("r1", { at: "09:30" })).toEqual(returned);
    expect(gql).toHaveBeenCalledTimes(1);
    const [query, variables] = vi.mocked(gql).mock.calls[0];
    expect(query).toContain("updateRoutine(");
    expect(query).toMatch(/\{\s*id name schedule at deleted\s*\}/);
    expect(variables).toEqual({ id: "r1", at: "09:30" });
  });
});
