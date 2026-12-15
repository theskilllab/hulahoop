// Contract (HUL-242, piece 3): the app reads the signed-in person's private
// notes with `memories(workspaceId, scope: "person")`, keeps only the rows with
// `privateTo` set, and removes one with `forgetMemory(id)`.
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));

import { forgetNote, loadMyNotes } from "./notesApi";

const row = (id: string, privateTo: string | null) => ({
  id,
  kind: "preference",
  title: `Note ${id}`,
  body: "Write short answers.",
  author: "lumi",
  updatedAt: "2026-12-14T10:00:00Z",
  privateTo,
});

beforeEach(() => {
  api.gql.mockReset();
});

describe("loadMyNotes", () => {
  it("asks for the workspace's person notes", async () => {
    api.gql.mockResolvedValue({ memories: [] });
    await loadMyNotes("w1");
    const [document, variables] = api.gql.mock.calls[0];
    expect(document).toContain("memories(");
    expect(document).toMatch(/scope:\s*"person"/);
    expect(document).toMatch(/workspaceId:\s*\$\w+/);
    expect(document).toContain("privateTo");
    expect(document).not.toContain("includeArchived");
    expect(Object.values(variables as Record<string, unknown>)).toEqual(["w1"]);
  });

  it("keeps the private notes, in the server's order, and drops a public person note", async () => {
    api.gql.mockResolvedValue({ memories: [row("m1", "u1"), row("m2", null), row("m3", "u1")] });
    const notes = await loadMyNotes("w1");
    expect(notes.map((note) => note.id)).toEqual(["m1", "m3"]);
    expect(notes[0]).toMatchObject({ kind: "preference", title: "Note m1", body: "Write short answers.", author: "lumi" });
  });
});

describe("forgetNote", () => {
  it("sends forgetMemory with the note's id", async () => {
    api.gql.mockResolvedValue({ forgetMemory: true });
    expect(await forgetNote("m1")).toBe(true);
    const [document, variables] = api.gql.mock.calls[0];
    expect(document).toContain("forgetMemory(");
    expect(document).toMatch(/id:\s*\$\w+/);
    expect(Object.values(variables as Record<string, unknown>)).toEqual(["m1"]);
  });

  it("throws the server's refusal", async () => {
    api.gql.mockRejectedValue(new Error("that note is not yours"));
    await expect(forgetNote("m1")).rejects.toThrow("that note is not yours");
  });
});
