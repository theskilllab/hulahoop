// Contract (HUL-135 Done when 1 and 2): the pane shows "Lumi asks · KEY" and
// Lumi's question; Answer sends the reply through `answerLumiQuestion` and
// tells the Inbox it changed. An empty answer sends nothing; a refused one
// keeps the draft and reports the refusal.
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import type { InboxItem } from "../inbox";

const lumi = vi.hoisted(() => ({ answerLumiQuestion: vi.fn() }));
vi.mock("../lumiApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("../lumiApi")>()), ...lumi }));

import LumiAskPane from "./LumiAskPane";

afterEach(cleanup);

const QUESTION = "Should the export include archived tasks?";

const issue = {
  id: "t12",
  key: "HUL-12",
  number: 12,
  title: "Export tasks as CSV",
  status: "todo",
  lumiQuestion: { id: "c-lumi", body: QUESTION, createdAt: "2026-12-07T12:00:00Z" },
} as unknown as IssueSummary;

const item = { id: "ask:t12", issue, kind: "ask", raisedBy: "Lumi", since: "2026-12-07T12:00:00Z", reason: null } as unknown as InboxItem;

function show() {
  const handlers = { onOpenTask: vi.fn(), onChanged: vi.fn(), onError: vi.fn() };
  render(<LumiAskPane item={item} {...handlers} />);
  return handlers;
}

const answerBox = () => screen.getByRole("textbox", { name: "Your answer" });
const answerButton = () => screen.getByRole("button", { name: "Answer" });

beforeEach(() => {
  lumi.answerLumiQuestion.mockReset().mockResolvedValue(undefined);
});

describe("LumiAskPane", () => {
  it("shows 'Lumi asks · KEY', the task's title and Lumi's question", () => {
    show();
    expect(screen.getByRole("heading", { name: "Lumi asks · HUL-12" })).toBeTruthy();
    expect(screen.getByText("Export tasks as CSV")).toBeTruthy();
    expect(screen.getByText(QUESTION)).toBeTruthy();
  });

  it("links back to the task", async () => {
    const handlers = show();
    await userEvent.click(screen.getByRole("button", { name: /Open task HUL-12/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("t12");
  });

  it("answers through answerLumiQuestion with the task and the reply, then reports the change", async () => {
    const handlers = show();
    await userEvent.type(answerBox(), "Yes, all of them.");
    await userEvent.click(answerButton());
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
    expect(lumi.answerLumiQuestion).toHaveBeenCalledWith("t12", "Yes, all of them.");
    expect(handlers.onError).not.toHaveBeenCalled();
  });

  it("sends nothing for an empty answer and says why", async () => {
    const handlers = show();
    await userEvent.type(answerBox(), "   ");
    await userEvent.click(answerButton());
    expect(screen.getByRole("alert").textContent).toContain("Write an answer first.");
    expect(lumi.answerLumiQuestion).not.toHaveBeenCalled();
    expect(handlers.onChanged).not.toHaveBeenCalled();
  });

  it("disables Answer while the answer is being sent", async () => {
    let finish: () => void = () => {};
    lumi.answerLumiQuestion.mockReturnValue(new Promise<void>((resolve) => (finish = resolve)));
    show();
    await userEvent.type(answerBox(), "Yes.");
    await userEvent.click(answerButton());
    expect((answerButton() as HTMLButtonElement).disabled).toBe(true);
    finish();
  });

  it("reports a refusal and keeps the draft", async () => {
    lumi.answerLumiQuestion.mockRejectedValue(new Error("Lumi has no open question on HUL-12"));
    const handlers = show();
    await userEvent.type(answerBox(), "Yes.");
    await userEvent.click(answerButton());
    await waitFor(() => expect(handlers.onError).toHaveBeenCalledWith("Lumi has no open question on HUL-12"));
    expect(handlers.onChanged).not.toHaveBeenCalled();
    expect((answerBox() as HTMLTextAreaElement).value).toBe("Yes.");
  });
});
