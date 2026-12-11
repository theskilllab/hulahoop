import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import type { InboxItem } from "../inbox";
import InboxList from "./InboxList";

afterEach(cleanup);

const REASON = {
  text: "A file was left in a version-control conflict.",
  quote: "CONFLICT (content): Merge conflict in Cargo.lock",
  reader: "Jev",
};

const stopped = (reason: typeof REASON | null): InboxItem =>
  ({
    issue: { id: "t1", key: "HUL-1", number: 1, title: "Task 1", status: "blocked" } as unknown as IssueSummary,
    kind: "stopped",
    raisedBy: "Hulahoop",
    since: new Date(Date.now() - 5 * 60_000).toISOString(),
    reason,
  }) as InboxItem;

const show = (item: InboxItem) => render(<InboxList entries={[item]} selectedId={null} onSelect={vi.fn()} checked={new Set()} onCheck={vi.fn()} />);

describe("InboxList: why a stopped task is stuck", () => {
  it("shows the decision model's sentence and the quoted line, marked as its reading", () => {
    show(stopped(REASON));
    expect(screen.getByText(REASON.text, { exact: false })).toBeTruthy();
    const quote = screen.getByText(REASON.quote);
    expect(quote.classList.contains("mono")).toBe(true);
    const marked = document.querySelector('[title="Read by Jev"], [aria-label="Read by Jev"]');
    expect(marked).not.toBeNull();
    expect(marked?.contains(quote)).toBe(true);
  });

  it("adds no line to a row without a reason", () => {
    const { container } = show(stopped(null));
    const main = container.querySelector(".inbox-item-main");
    expect(main?.children).toHaveLength(3);
    expect(screen.queryByText(/Read by/)).toBeNull();
    expect(container.querySelector("[title^='Read by'], [aria-label^='Read by']")).toBeNull();
  });
});
