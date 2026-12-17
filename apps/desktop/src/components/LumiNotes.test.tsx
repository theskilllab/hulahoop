// Contract (HUL-242, piece 3): Settings → Personal lists the signed-in
// person's private notes and removes one with forgetMemory, no confirmation.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const notesApi = vi.hoisted(() => ({ loadMyNotes: vi.fn(), forgetNote: vi.fn() }));
vi.mock("../notesApi", () => notesApi);
const changes = vi.hoisted(() => ({ useReloadOnChange: vi.fn() }));
vi.mock("../changes", async (importOriginal) => ({ ...(await importOriginal<typeof import("../changes")>()), ...changes }));

import type { WorkspaceChange } from "../changes";
import LumiNotes from "./LumiNotes";

const note = (id: string, title: string, author: string) => ({
  id,
  kind: "preference",
  title,
  body: `Body of ${title}`,
  author,
  updatedAt: "2026-12-14T10:00:00Z",
});

const change = (tables: string[]): WorkspaceChange => ({ tables, issueIds: [], runIds: [], reloadAll: false });

beforeEach(() => {
  notesApi.loadMyNotes.mockReset();
  notesApi.forgetNote.mockReset();
  changes.useReloadOnChange.mockReset();
});

describe("LumiNotes", () => {
  it("lists the private notes and removes one: the row goes and forgetNote got its id", async () => {
    notesApi.loadMyNotes.mockResolvedValue([note("m1", "Short answers", "lumi"), note("m2", "Ask before merging", "u1")]);
    notesApi.forgetNote.mockResolvedValue(true);
    render(<LumiNotes workspaceId="w1" />);
    const list = await screen.findByRole("list", { name: "What Lumi remembers about you" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    expect(within(list).getByText("Body of Short answers")).toBeTruthy();
    expect(within(list).getAllByText("preference")).toHaveLength(2);

    await userEvent.click(screen.getByRole("button", { name: "Remove Short answers" }));
    expect(notesApi.forgetNote).toHaveBeenCalledWith("m1");
    await waitFor(() => expect(screen.queryByText("Short answers")).toBeNull());
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(screen.getByText("Ask before merging")).toBeTruthy();
  });

  it("says Saved by Lumi for a note Lumi saved, and Saved by you otherwise", async () => {
    notesApi.loadMyNotes.mockResolvedValue([note("m1", "Short answers", "lumi"), note("m2", "Ask before merging", "u1")]);
    render(<LumiNotes workspaceId="w1" />);
    const [lumiRow, ownRow] = within(await screen.findByRole("list")).getAllByRole("listitem");
    expect(lumiRow.textContent).toContain("Saved by Lumi");
    expect(lumiRow.textContent).not.toContain("Saved by you");
    expect(ownRow.textContent).toContain("Saved by you");
  });

  it("shows a refusal in that row and keeps the row", async () => {
    notesApi.loadMyNotes.mockResolvedValue([note("m1", "Short answers", "lumi"), note("m2", "Ask before merging", "u1")]);
    notesApi.forgetNote.mockRejectedValue(new Error("that note is not yours"));
    render(<LumiNotes workspaceId="w1" />);
    await userEvent.click(await screen.findByRole("button", { name: "Remove Short answers" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("that note is not yours");
    const row = screen.getByText("Short answers").closest("li");
    expect(row?.contains(alert)).toBe(true);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("shows the empty text and no list when there are no notes", async () => {
    notesApi.loadMyNotes.mockResolvedValue([]);
    render(<LumiNotes workspaceId="w1" />);
    expect(await screen.findByText("Nothing yet. Tell Lumi how you like things done and it will remember.")).toBeTruthy();
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.getByText("What Lumi remembers about you")).toBeTruthy();
  });

  it("loads the given workspace and reloads on a change to memories only", async () => {
    notesApi.loadMyNotes.mockResolvedValue([]);
    render(<LumiNotes workspaceId="w7" />);
    await waitFor(() => expect(notesApi.loadMyNotes).toHaveBeenCalledWith("w7"));
    expect(changes.useReloadOnChange).toHaveBeenCalled();
    const matches = changes.useReloadOnChange.mock.calls[0][1] as (change: WorkspaceChange) => boolean;
    expect(matches(change(["memories"]))).toBe(true);
    expect(matches(change(["issues"]))).toBe(false);
  });

  it("grouped, is a group headed by an h3, with its notes and their Remove", async () => {
    notesApi.loadMyNotes.mockResolvedValue([note("m1", "Short answers", "lumi")]);
    render(<LumiNotes workspaceId="w1" grouped />);
    const heading = await screen.findByRole("heading", { name: "What Lumi remembers about you" });
    expect(heading.tagName).toBe("H3");
    expect(heading.closest("section.group")).toBeTruthy();
    const list = await screen.findByRole("list", { name: "What Lumi remembers about you" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Remove Short answers" })).toBeTruthy();
  });

  it("grouped and empty, says so in a group note", async () => {
    notesApi.loadMyNotes.mockResolvedValue([]);
    render(<LumiNotes workspaceId="w1" grouped />);
    const empty = await screen.findByText("Nothing yet. Tell Lumi how you like things done and it will remember.");
    expect(empty.classList.contains("group-note")).toBe(true);
  });
});

