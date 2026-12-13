import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import TabBar from "./TabBar";

// Contract: the plan's `TabBar` — a navigation named "Tabs", one icon-only
// button per tab named by its label (and count), the current one marked as the
// page, and the rail's corner pip for a count above 0.

const tabs = [
  { name: "inbox", label: "Inbox", icon: "inbox", count: 2 },
  { name: "tasks", label: "Tasks", icon: "tasks" },
  { name: "prs", label: "Pull requests", icon: "pr", count: 3 },
  { name: "cost", label: "Cost control", icon: "coin" },
  { name: "settings", label: "Settings", icon: "gear", count: 0 },
];

function setup(current: string | null = "inbox") {
  const onPick = vi.fn();
  render(<TabBar tabs={tabs} current={current} onPick={onPick} />);
  const bar = screen.getByRole("navigation", { name: "Tabs" });
  return { onPick, bar, buttons: within(bar).getAllByRole("button") };
}

describe("TabBar", () => {
  it("has one button per tab, in order, named by its label and count", () => {
    const { buttons } = setup();
    expect(buttons.map((button) => button.getAttribute("aria-label"))).toEqual([
      "Inbox, 2",
      "Tasks",
      "Pull requests, 3",
      "Cost control",
      "Settings",
    ]);
  });

  it("shows icons only, no label text", () => {
    const { buttons } = setup();
    for (const button of buttons) {
      expect(button.querySelector("svg"), button.getAttribute("aria-label") ?? "").toBeTruthy();
      expect(button.textContent?.replace(/\d+\+?/g, "").trim()).toBe("");
    }
  });

  it("puts a pip on a tab with a count above 0 and on no other", () => {
    const { bar, buttons } = setup();
    expect(buttons[0].querySelector(".pip")?.textContent).toBe("2");
    expect(buttons[2].querySelector(".pip")?.textContent).toBe("3");
    expect(bar.querySelectorAll(".pip")).toHaveLength(2);
  });

  it("marks the current tab as the page", () => {
    const { buttons } = setup("prs");
    expect(buttons.map((button) => button.getAttribute("aria-current"))).toEqual([null, null, "page", null, null]);
  });

  it("marks no tab when nothing current is in the bar", () => {
    const { buttons } = setup(null);
    expect(buttons.every((button) => !button.hasAttribute("aria-current"))).toBe(true);
  });

  it("reports the picked tab by its name", async () => {
    const { onPick } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Cost control" }));
    expect(onPick).toHaveBeenCalledWith("cost");
  });
});
