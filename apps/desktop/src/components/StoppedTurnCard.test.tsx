import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Comment, type Issue } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), gql: vi.fn() }));

import { BlockedQuestion } from "./Activity";

/** A turn a reading stopped, as `Issue.stoppedTurn` returns it. Invented names. */
const stopped = {
  runId: "r1",
  agent: "Mason",
  nextAgent: "Proofer",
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
  body: "Jev read Mason's closing message as asking you something (0.93), though the turn was recorded as done, so the task waits for you instead of going to the next agent.",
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
    await userEvent.click(await screen.findByRole("button", { name: "Continue to Proofer" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(Object.values(sent("passTurn")[0])).toContain("i1");
    expect(sent("resumeIssue")).toEqual([]);
  });

  it("reports a refusal to pass", async () => {
    serve(stopped);
    const { onError } = show();
    const pass = await screen.findByRole("button", { name: "Continue to Proofer" });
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
    expect(screen.queryByRole("button", { name: /^Continue/ })).toBeNull();
    expect(screen.queryByText(/read this turn as/)).toBeNull();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
  });

  it("falls back to the plain reason when the stop cannot be loaded", async () => {
    serve(new Error('Unknown field "stoppedTurn" on type "Issue".'));
    show();
    await waitFor(() => expect(sent("stoppedTurn").length).toBe(1));
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Continue/ })).toBeNull();
  });
});

/** The two buttons of the card: continue to the next agent, or send an answer back. */
async function buttons(next = "Continue to Proofer") {
  const proceed = (await screen.findByRole("button", { name: next })) as HTMLButtonElement;
  const answer = screen.getByRole("button", { name: "Send answer to Mason" }) as HTMLButtonElement;
  return { proceed, answer };
}

// The task's done-when: the buttons say what they do and to whom.
describe("the stopped turn's buttons", () => {
  it("asks the server who goes next", async () => {
    serve(stopped);
    show();
    await buttons();
    const query = vi.mocked(gql).mock.calls.find(([text]) => text.includes("stoppedTurn"))?.[0] ?? "";
    expect(query).toContain("nextAgent");
  });

  it("highlights Continue and disables Send answer while the box is empty", async () => {
    serve(stopped);
    show();
    const { proceed, answer } = await buttons();
    expect(proceed.classList.contains("primary")).toBe(true);
    expect(proceed.disabled).toBe(false);
    expect(answer.disabled).toBe(true);
    expect(answer.classList.contains("primary")).toBe(false);
  });

  it("treats a box of spaces as empty", async () => {
    serve(stopped);
    show();
    await buttons();
    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "   ");
    const { proceed, answer } = await buttons();
    expect(answer.disabled).toBe(true);
    expect(proceed.classList.contains("primary")).toBe(true);
  });

  it("moves the highlight to Send answer once something is typed", async () => {
    serve(stopped);
    show();
    await buttons();
    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "Clamp them.");
    const { proceed, answer } = await buttons();
    expect(answer.disabled).toBe(false);
    expect(answer.classList.contains("primary")).toBe(true);
    expect(proceed.classList.contains("primary")).toBe(false);
    expect(proceed.classList.contains("secondary")).toBe(true);
  });

  it("sends the trimmed answer to the stopped agent and not a pass", async () => {
    serve(stopped);
    const { onChanged } = show();
    await buttons();
    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "  Clamp them.  ");
    await userEvent.click((await buttons()).answer);
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(Object.values(sent("resumeIssue")[0])).toContain("Clamp them.");
    expect(Object.values(sent("resumeIssue")[0])).toContain("i1");
    expect(sent("passTurn")).toEqual([]);
  });

  it("reads plain Continue when the workflow names nobody next", async () => {
    serve({ ...stopped, nextAgent: null });
    show();
    const { proceed } = await buttons("Continue");
    expect(proceed.textContent?.trim()).toBe("Continue");
    expect(proceed.classList.contains("primary")).toBe(true);
  });

  it("says in the box what an answer does and what an empty box does", async () => {
    serve(stopped);
    show();
    await buttons();
    const box = screen.getByRole("textbox", { name: "Your answer" }) as HTMLTextAreaElement;
    expect(box.placeholder).toBe("Type an answer to send this back to Mason. Leave it empty to continue.");
  });

  it("offers none of the old labels", async () => {
    serve(stopped);
    show();
    await buttons();
    for (const old of ["Resume", "Answer and resume", "The turn was finished"]) {
      expect(screen.queryByRole("button", { name: old })).toBeNull();
    }
  });
});
