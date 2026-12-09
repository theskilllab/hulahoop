import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Comment, type Issue } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), gql: vi.fn() }));

import { BlockedQuestion } from "./Activity";

/** A turn a reading stopped, as `Issue.stoppedTurn` returns it. Invented names. */
const stopped = {
  runId: "r1",
  agent: "Developer",
  reader: "Jev",
  probability: 0.93,
  read: "asking you something",
};

/** Answers each query by what it names; `turn` is what `stoppedTurn` returns, or an Error to throw. */
function serve(turn: unknown) {
  vi.mocked(gql).mockImplementation(async (query: string) => {
    if (query.includes("stoppedTurn")) {
      if (turn instanceof Error) throw turn;
      return { issue: { id: "i1", stoppedTurn: turn } };
    }
    if (query.includes("passTurn")) return { passTurn: { id: "i1", status: "in_progress" } };
    if (query.includes("splitProposal")) return { issue: { id: "i1", splitProposal: null } };
    return {};
  });
}

/** The variables of every gql call whose query names `field`. */
function sent(field: string): Record<string, unknown>[] {
  return vi
    .mocked(gql)
    .mock.calls.filter(([query]) => query.includes(field))
    .map(([, variables]) => (variables ?? {}) as Record<string, unknown>);
}

/** The server's note on a stopped turn: pinned, by the server. */
const note: Comment = {
  id: "n1",
  author: "Hulahoop",
  authorType: "server",
  body: "Jev read Developer's closing message as asking you something (0.93), though the turn was recorded as done, so the task waits for you instead of going to the next agent.",
  pinned: true,
  createdAt: "2026-12-09T10:00:00Z",
};
const blocked = { id: "i1", status: "blocked", blockedBy: null } as unknown as Issue;

function show(onChanged = vi.fn(), onError = vi.fn()) {
  render(<BlockedQuestion issue={blocked} question={note} onChanged={onChanged} onError={onError} />);
  return { onChanged, onError };
}

beforeEach(() => {
  cleanup();
  vi.mocked(gql).mockReset();
});

// Done when 5 and the plan's D9/D10: a stopped turn names the model and its confidence, and can be passed.
describe("a task a reading stopped", () => {
  it("names the model, what it read and how surely", async () => {
    serve(stopped);
    show();
    expect(await screen.findByText(/Jev read this turn as asking you something \(0\.93\)/)).toBeTruthy();
    expect(sent("stoppedTurn")[0]).toBeTruthy();
  });

  it("passes the turn with one click and reloads the task", async () => {
    serve(stopped);
    const { onChanged } = show();
    await userEvent.click(await screen.findByRole("button", { name: "The turn was finished" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(Object.values(sent("passTurn")[0])).toContain("i1");
    expect(sent("resumeIssue")).toEqual([]);
  });

  it("reports a refusal to pass", async () => {
    serve(stopped);
    const { onError } = show();
    const pass = await screen.findByRole("button", { name: "The turn was finished" });
    vi.mocked(gql).mockImplementationOnce(async () => {
      throw new Error("this task is not waiting on a reading of a turn");
    });
    await userEvent.click(pass);
    await waitFor(() => expect(onError).toHaveBeenCalledWith("this task is not waiting on a reading of a turn"));
  });

  it("shows no card when no reading stopped the task, and Resume stays", async () => {
    serve(null);
    show();
    await waitFor(() => expect(sent("stoppedTurn").length).toBe(1));
    expect(screen.queryByRole("button", { name: "The turn was finished" })).toBeNull();
    expect(screen.queryByText(/read this turn as/)).toBeNull();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
  });

  it("falls back to the plain reason when the stop cannot be loaded", async () => {
    serve(new Error('Unknown field "stoppedTurn" on type "Issue".'));
    show();
    await waitFor(() => expect(sent("stoppedTurn").length).toBe(1));
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "The turn was finished" })).toBeNull();
  });
});
