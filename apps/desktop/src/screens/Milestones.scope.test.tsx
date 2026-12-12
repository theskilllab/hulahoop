import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Milestone } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn(),
  uploadArtifact: vi.fn(),
}));

import Milestones from "./Milestones";

const milestone = (over: Partial<Milestone>): Milestone => ({
  id: "m1",
  projectId: null,
  title: "Beta launch",
  body: "",
  status: "open",
  targetDate: null,
  createdAt: "2026-01-01T00:00:00Z",
  ...over,
});

function view(milestones: Milestone[]) {
  return (
    <Milestones
      onNewArtifact={() => {}}
      workspaceId="w1"
      projects={[]}
      milestones={milestones}
      issues={[]}
      artifacts={[]}
      onChanged={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifacts={() => {}}
    />
  );
}

const setup = (milestones: Milestone[]) => render(view(milestones));

const switchGroup = () => screen.getByRole("group", { name: "Which milestones to show" });
const activeButton = () => within(switchGroup()).getByRole("button", { name: /^Active$/ });
const allButton = () => within(switchGroup()).getByRole("button", { name: /^All/ });

function rowTitles(container: HTMLElement): string[] {
  return [...container.querySelectorAll(".mslist .msrow .ms-name")]
    .filter((node) => node.tagName === "STRONG")
    .map((node) => node.textContent ?? "");
}

function rowOf(container: HTMLElement, title: string): HTMLElement {
  const row = [...container.querySelectorAll<HTMLElement>(".mslist .msrow")].find(
    (entry) => entry.querySelector("strong.ms-name")?.textContent === title,
  );
  if (!row) throw new Error(`no row for ${title}`);
  return row;
}

const detailTitle = (container: HTMLElement) => container.querySelector(".msdetail h2")?.textContent ?? null;

const alpha = milestone({ id: "a", title: "Alpha", targetDate: "2999-01-01" });
const bravo = milestone({ id: "b", title: "Bravo", targetDate: "2999-02-01" });
const shipped = milestone({ id: "c", title: "Shipped", status: "closed", targetDate: "2026-01-01" });
const archived = milestone({ id: "d", title: "Archived", status: "closed", targetDate: "2026-02-01" });

beforeEach(() => {
  sessionStorage.clear();
  vi.mocked(gql).mockReset();
  vi.mocked(gql).mockResolvedValue({} as never);
});

describe("Milestones Active | All switch", () => {
  it("opens on Active and lists no closed milestone", () => {
    const { container } = setup([alpha, shipped]);
    expect(activeButton().getAttribute("aria-pressed")).toBe("true");
    expect(allButton().getAttribute("aria-pressed")).toBe("false");
    expect(rowTitles(container)).toEqual(["Alpha"]);
  });

  it("sits in the toolbar before New milestone", () => {
    setup([alpha, shipped]);
    const newButton = screen.getByRole("button", { name: "New milestone" });
    expect(switchGroup().compareDocumentPosition(newButton) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("All says how many are hidden while on Active, and lists every milestone once chosen", async () => {
    const { container } = setup([alpha, shipped, archived]);
    expect(allButton().textContent).toBe("All +2");
    await userEvent.click(allButton());
    expect(allButton().getAttribute("aria-pressed")).toBe("true");
    expect(allButton().textContent).toBe("All");
    expect(rowTitles(container).sort()).toEqual(["Alpha", "Archived", "Shipped"]);
  });

  it("All reads a bare All when no milestone is closed", () => {
    setup([alpha, bravo]);
    expect(allButton().textContent).toBe("All");
  });

  it("hiding the selected milestone selects the first visible one", async () => {
    const { container } = setup([alpha, bravo, shipped]);
    await userEvent.click(allButton());
    await userEvent.click(rowOf(container, "Shipped"));
    expect(detailTitle(container)).toBe("Shipped");
    await userEvent.click(activeButton());
    expect(detailTitle(container)).toBe("Alpha");
    expect(rowOf(container, "Alpha").getAttribute("aria-current")).toBe("true");
    // The selection was rewritten, not only masked: All does not jump back to the closed one.
    await userEvent.click(allButton());
    expect(detailTitle(container)).toBe("Alpha");
  });

  it("closing a milestone on Active removes it from the list and selects the next; Reopen is reached from All", async () => {
    const { container, rerender } = setup([alpha, bravo]);
    expect(detailTitle(container)).toBe("Alpha");
    await userEvent.click(screen.getByRole("button", { name: "Close milestone" }));
    expect(gql).toHaveBeenCalledWith(expect.stringContaining("updateMilestone"), { id: "a", status: "closed" });
    rerender(view([{ ...alpha, status: "closed" }, bravo]));
    expect(rowTitles(container)).toEqual(["Bravo"]);
    expect(detailTitle(container)).toBe("Bravo");
    expect(rowOf(container, "Bravo").getAttribute("aria-current")).toBe("true");
    expect(allButton().textContent).toBe("All +1");

    await userEvent.click(allButton());
    expect(rowTitles(container)).toContain("Alpha");
    expect(detailTitle(container)).toBe("Bravo");
    await userEvent.click(rowOf(container, "Alpha"));
    expect(screen.getByRole("button", { name: "Reopen milestone" })).toBeTruthy();
  });

  it("closing a milestone on All keeps its row and offers Reopen", async () => {
    const { container, rerender } = setup([alpha, bravo]);
    await userEvent.click(allButton());
    await userEvent.click(screen.getByRole("button", { name: "Close milestone" }));
    rerender(view([{ ...alpha, status: "closed" }, bravo]));
    expect(rowTitles(container).sort()).toEqual(["Alpha", "Bravo"]);
    expect(detailTitle(container)).toBe("Alpha");
    expect(screen.getByRole("button", { name: "Reopen milestone" })).toBeTruthy();
  });

  it("with only closed milestones, Active shows an empty state pointing at All", async () => {
    const { container } = setup([shipped, archived]);
    const list = container.querySelector(".mslist") as HTMLElement;
    expect(rowTitles(container)).toEqual([]);
    expect(within(list).getByText("No open milestones")).toBeTruthy();
    expect(list.textContent).toContain("Switch to All to see them.");
    expect(list.textContent).not.toContain("No milestones yet");
    expect(detailTitle(container)).toBeNull();
    expect(allButton().textContent).toBe("All +2");

    await userEvent.click(allButton());
    expect(list.textContent).not.toContain("No open milestones");
    expect(rowTitles(container).sort()).toEqual(["Archived", "Shipped"]);
  });

  it("an empty workspace still says No milestones yet", () => {
    const { container } = setup([]);
    const list = container.querySelector(".mslist") as HTMLElement;
    expect(list.textContent).toContain("No milestones yet");
    expect(list.textContent).not.toContain("No open milestones");
  });

  it("keeps the choice for the session, and starts on Active in a new one", async () => {
    const first = setup([alpha, shipped]);
    await userEvent.click(allButton());
    first.unmount();

    const second = setup([alpha, shipped]);
    expect(allButton().getAttribute("aria-pressed")).toBe("true");
    expect(rowTitles(second.container).sort()).toEqual(["Alpha", "Shipped"]);
    second.unmount();

    sessionStorage.clear();
    const third = setup([alpha, shipped]);
    expect(activeButton().getAttribute("aria-pressed")).toBe("true");
    expect(rowTitles(third.container)).toEqual(["Alpha"]);
  });

  it("does not remember the choice across restarts", async () => {
    setup([alpha, shipped]);
    await userEvent.click(allButton());
    expect(localStorage.getItem("hulahoop.milestones.all")).toBeNull();
    expect(sessionStorage.getItem("hulahoop.milestones.all")).toBe("1");
  });
});
