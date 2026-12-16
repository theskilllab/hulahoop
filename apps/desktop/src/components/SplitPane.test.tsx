import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { atPhoneWidth, resetWidth } from "../test/device";
import SplitPane from "./SplitPane";

// Contract: the plan's `SplitPane.pushed`. On a phone the detail is pushed over
// the list with a Back button, and only while it is open; elsewhere, or with
// no `pushed`, the pane renders exactly as today.

afterEach(() => resetWidth());

function setup(open: boolean) {
  const onBack = vi.fn();
  render(
    <SplitPane
      label="Inbox items"
      list={<p>The list</p>}
      detail={<p>The detail</p>}
      pushed={{ open, onBack, back: "Inbox" }}
    />,
  );
  return onBack;
}

describe("SplitPane at the Mac width", () => {
  it("renders list and detail side by side, with no Back, even when given `pushed`", () => {
    setup(false);
    expect(document.querySelector(".split-pane")?.className).toBe("split-pane");
    expect(screen.getByText("The list")).toBeTruthy();
    expect(screen.getByText("The detail")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Inbox/ })).toBeNull();
  });
});

describe("SplitPane on a phone", () => {
  it("without `pushed` renders as today", () => {
    atPhoneWidth();
    render(<SplitPane label="Items" list={<p>The list</p>} detail={<p>The detail</p>} />);
    expect(document.querySelector(".split-pane")?.className).toBe("split-pane");
    expect(screen.getByText("The detail")).toBeTruthy();
  });

  it("shows only the list while the detail is closed", () => {
    atPhoneWidth();
    setup(false);
    expect(document.querySelector(".split-pane")?.classList.contains("pushes")).toBe(true);
    expect(screen.getByText("The list")).toBeTruthy();
    expect(screen.queryByText("The detail")).toBeNull();
    expect(document.querySelector(".split-pane-detail")).toBeNull();
  });

  it("pushes the detail with a Back button that has focus, and keeps the list mounted", () => {
    atPhoneWidth();
    setup(true);
    const detail = document.querySelector(".split-pane-detail.pushed");
    expect(detail).toBeTruthy();
    expect(detail?.textContent).toContain("The detail");
    const back = screen.getByRole("button", { name: /Inbox/ });
    expect(back.closest(".split-pane-nav")).toBeTruthy();
    expect(back.classList.contains("split-pane-back")).toBe(true);
    expect(document.activeElement).toBe(back);
    expect(screen.getByText("The list")).toBeTruthy();
  });

  it("calls onBack from the Back button", async () => {
    atPhoneWidth();
    const onBack = setup(true);
    await userEvent.click(screen.getByRole("button", { name: /Inbox/ }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });
});

describe("a pushed detail on a phone keeps Back out of what scrolls", () => {
  it("wraps the detail in `.split-pane-scroll`, with Back's header beside it", () => {
    atPhoneWidth();
    setup(true);
    const pushedDetail = document.querySelector(".split-pane-detail.pushed");
    const scroll = pushedDetail?.querySelector(":scope > .split-pane-scroll");
    expect(scroll, "a .split-pane-scroll inside the pushed detail").toBeTruthy();
    expect(scroll?.textContent).toContain("The detail");
    const back = screen.getByRole("button", { name: /Inbox/ });
    expect(scroll?.contains(back)).toBe(false);
    const nav = back.closest(".split-pane-nav");
    expect(nav?.parentElement).toBe(pushedDetail);
    expect(nav?.nextElementSibling).toBe(scroll);
  });

  it("adds no `.split-pane-scroll` at the Mac width", () => {
    setup(true);
    expect(document.querySelector(".split-pane-scroll")).toBeNull();
  });
});
