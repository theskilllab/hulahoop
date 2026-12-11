// Contract (HUL-135 D7, Done when 1): a Lumi question's row says "Lumi asks"
// and the task's key, and rows are keyed and selected by the item's id, so a
// task with two items gives two rows that select separately.
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import type { InboxItem } from "../inbox";
import InboxList from "./InboxList";

afterEach(cleanup);

const issue = { id: "t1", key: "HUL-1", number: 1, title: "Export tasks", status: "blocked" } as unknown as IssueSummary;
const since = new Date(Date.now() - 5 * 60_000).toISOString();

const ask = { id: "ask:t1", issue, kind: "ask", raisedBy: "Lumi", since, reason: null } as unknown as InboxItem;
const question = { id: "t1", issue, kind: "question", raisedBy: "Architect", since, reason: null } as unknown as InboxItem;

const rows = () => screen.getAllByRole("button");

describe("InboxList: a Lumi question", () => {
  it("shows the row as 'Lumi asks' with the task's key and Lumi as who raised it", () => {
    render(<InboxList entries={[ask]} selectedId={null} onSelect={vi.fn()} checked={new Set()} onCheck={vi.fn()} />);
    const [row] = rows();
    expect(row.textContent).toContain("HUL-1");
    expect(row.textContent).toContain("Lumi asks");
    expect(row.textContent).toContain("Lumi");
  });

  it("selects by item id, so the task's two items are two rows", async () => {
    const onSelect = vi.fn();
    render(<InboxList entries={[question, ask]} selectedId="ask:t1" onSelect={onSelect} checked={new Set()} onCheck={vi.fn()} />);
    expect(rows()).toHaveLength(2);
    expect(rows().map((row) => row.getAttribute("aria-current"))).toEqual(["false", "true"]);
    await userEvent.click(rows()[0]);
    expect(onSelect).toHaveBeenLastCalledWith("t1");
    await userEvent.click(rows()[1]);
    expect(onSelect).toHaveBeenLastCalledWith("ask:t1");
  });
});
