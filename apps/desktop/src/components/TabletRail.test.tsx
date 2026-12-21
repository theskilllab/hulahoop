/**
 * Contract: the iPad plan's `TabletRail` (HUL-235 piece 1, D2 to D5). An
 * `aside.tablet-rail` with a fold button, a navigation named "Main" with
 * five rows and a group named "Workspace" with ten, Settings last; the
 * current row is the page; only Inbox, Pull requests and Lumi carry counts,
 * as a hot tally when open and a corner badge when folded; the footer it is
 * given sits at its end.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentType, ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

type Props = {
  open: boolean;
  onToggle: () => void;
  current: string | null;
  counts: { inbox: number; prs: number; lumi: number };
  onPick: (name: string) => void;
  footer: ReactNode;
};
// Read through a glob, so the component's absence fails these tests and not the file.
const railModule = import.meta.glob<{ default: ComponentType<Props> }>("./TabletRail.tsx", { eager: true })["./TabletRail.tsx"];

const MAIN = ["Inbox", "Tasks", "Lumi", "Pull requests", "Cost control"];
const WORKSPACE = ["Projects", "Milestones", "Artifacts", "Agents", "Skills", "Routines", "Workflow", "Activity", "Connectors", "Settings"];

function setup(overrides: Partial<Props> = {}) {
  expect(railModule, "src/components/TabletRail.tsx").toBeTruthy();
  const TabletRail = railModule.default;
  const props: Props = {
    open: true,
    onToggle: vi.fn(),
    current: "tasks",
    counts: { inbox: 2, prs: 3, lumi: 1 },
    onPick: vi.fn(),
    footer: <footer data-testid="rail-footer">Acme</footer>,
    ...overrides,
  };
  const { container } = render(<TabletRail {...props} />);
  const aside = container.querySelector("aside.tablet-rail") as HTMLElement;
  const main = screen.getByRole("navigation", { name: "Main" });
  const workspace = screen.getByRole("group", { name: "Workspace" });
  return { props, aside, main, workspace };
}

/** A row's accessible name: its label, or "label, count" when it carries one. */
const names = (scope: HTMLElement) =>
  within(scope)
    .getAllByRole("button")
    .map((button) => button.getAttribute("aria-label") ?? button.getAttribute("title") ?? button.textContent?.trim());

describe("TabletRail", () => {
  it("is an aside.tablet-rail with the main rows, then a Workspace group of ten with Settings last", () => {
    const { aside, main, workspace } = setup();
    expect(aside).toBeTruthy();
    expect(names(main)).toEqual(["Inbox, 2", "Tasks", "Lumi, 1", "Pull requests, 3", "Cost control"]);
    expect(names(workspace)).toEqual(WORKSPACE);
    expect(main.compareDocumentPosition(workspace) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("names every row the same when folded, by label and count", () => {
    const { main, workspace } = setup({ open: false });
    expect(names(main)).toEqual(["Inbox, 2", "Tasks", "Lumi, 1", "Pull requests, 3", "Cost control"]);
    expect(names(workspace)).toEqual(WORKSPACE);
  });

  it("shows the brand, the labels and the Workspace label when open", () => {
    const { aside, main, workspace } = setup({ open: true });
    expect(aside.dataset.folded).not.toBe("true");
    expect(within(aside).getByText("Hulahoop")).toBeTruthy();
    for (const label of MAIN) expect(within(main).getByText(label)).toBeTruthy();
    expect(within(workspace).getByText("Workspace")).toBeTruthy();
    for (const label of WORKSPACE) expect(within(workspace).getByText(label)).toBeTruthy();
  });

  it("shows icons only when folded: no brand name, no labels, no Workspace label", () => {
    const { aside, main, workspace } = setup({ open: false });
    expect(aside.hasAttribute("data-folded")).toBe(true);
    expect(aside.dataset.folded).not.toBe("false");
    expect(within(aside).queryByText("Hulahoop")).toBeNull();
    for (const label of MAIN) expect(within(main).queryByText(label)).toBeNull();
    expect(within(workspace).queryByText("Workspace")).toBeNull();
    for (const button of within(main).getAllByRole("button")) expect(button.querySelector("svg")).toBeTruthy();
  });

  it("has a fold button that says what it does and whether the sidebar is open", async () => {
    const open = setup({ open: true });
    const fold = screen.getByRole("button", { name: "Fold sidebar" });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    await userEvent.click(fold);
    expect(open.props.onToggle).toHaveBeenCalledTimes(1);
  });

  it("names the button Unfold sidebar when folded", () => {
    setup({ open: false });
    expect(screen.getByRole("button", { name: "Unfold sidebar" }).getAttribute("aria-expanded")).toBe("false");
  });

  it("marks the current row as the page and no other", () => {
    const { main, workspace } = setup({ current: "settings" });
    const rows = [...within(main).getAllByRole("button"), ...within(workspace).getAllByRole("button")];
    expect(rows.filter((row) => row.getAttribute("aria-current") === "page").map((row) => row.getAttribute("aria-label") ?? row.textContent?.trim())).toEqual([
      "Settings",
    ]);
  });

  it("calls onPick with the screen's name", async () => {
    const { props, main, workspace } = setup();
    await userEvent.click(within(main).getByRole("button", { name: "Lumi, 1" }));
    await userEvent.click(within(workspace).getByRole("button", { name: "Settings" }));
    await userEvent.click(within(main).getByRole("button", { name: "Pull requests, 3" }));
    expect((props.onPick as ReturnType<typeof vi.fn>).mock.calls.map((call) => call[0])).toEqual(["lumi", "settings", "prs"]);
  });

  it("shows the three counts as hot tallies when open, and nothing for a zero", () => {
    const { aside } = setup({ open: true, counts: { inbox: 2, prs: 0, lumi: 5 } });
    expect([...aside.querySelectorAll(".tally.hot")].map((tally) => tally.textContent)).toEqual(["2", "5"]);
    expect(aside.querySelectorAll(".pip")).toHaveLength(0);
  });

  it("shows the counts as corner badges when folded", () => {
    const { aside } = setup({ open: false, counts: { inbox: 2, prs: 3, lumi: 1 } });
    expect([...aside.querySelectorAll(".pip")].map((pip) => pip.textContent)).toEqual(["2", "1", "3"]);
    expect(aside.querySelectorAll(".tally")).toHaveLength(0);
  });

  it("ends with the footer it is given", () => {
    const { aside, workspace } = setup();
    const footer = within(aside).getByTestId("rail-footer");
    expect(workspace.compareDocumentPosition(footer) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});
