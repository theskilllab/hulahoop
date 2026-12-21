/**
 * Routines at 820 on a tablet (iPad piece 3, D1 and D2): the first routine
 * shows beside the list in a detail pane titled Routine; its close button
 * removes the routine and sets `nodetail`, with no card marked; picking a card
 * brings it back; a closed Routines screen stays closed after leaving it, and
 * an arrival on a named routine opens it.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn(),
}));

import type { Routine } from "../routineApi";
import { atTablet, leaveTablet } from "../test/tablet";
import Routines from "./Routines";

const routine = (id: string, name: string): Routine => ({
  id,
  name,
  prompt: `Prompt of ${name}.`,
  schedule: "Daily at 18:00",
  timeZone: "UTC",
  active: true,
  nextRunAt: "2026-12-12T18:00:00Z",
  runs: [],
});

const routines = [routine("r1", "Daily recap"), routine("r2", "Weekly digest")];

function open(initialSelectedId: string | null = null) {
  return render(
    <Routines routines={routines} onChanged={async () => {}} onOpenReport={vi.fn()} initialSelectedId={initialSelectedId} />,
  );
}

const cards = () => [...document.querySelectorAll<HTMLElement>(".skills-roster .acard")];
const cardFor = (name: string) => cards().find((card) => card.querySelector("strong")?.textContent === name) as HTMLElement;
const marked = () => cards().filter((card) => card.getAttribute("aria-selected") === "true");
const body = () => document.querySelector(".skills-body") as HTMLElement;
const routinePane = () => document.querySelector<HTMLElement>(".skills-pane");
const paneTitle = () => routinePane()?.querySelector("h2")?.textContent ?? null;
const closeButton = () => screen.queryByRole("button", { name: "Close Routines detail" });

beforeEach(async () => {
  await atTablet();
});
afterEach(() => leaveTablet());

describe("Routines on a tablet", () => {
  it("shows the first routine beside the list, in a pane titled Routine with a close button", async () => {
    open();
    await waitFor(() => expect(cards()).toHaveLength(2));
    expect(body().classList.contains("nodetail")).toBe(false);
    const pane = document.querySelector(".skills-body .detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Routine");
    expect(within(pane).getByRole("button", { name: "Close Routines detail" })).toBeTruthy();
    expect(pane.querySelector(".skills-pane h2")?.textContent).toBe("Daily recap");
    expect(marked().map((card) => card.textContent?.includes("Daily recap"))).toEqual([true]);
  });

  it("removes the routine on close, sets nodetail and marks no card", async () => {
    open();
    await userEvent.click(screen.getByRole("button", { name: "Close Routines detail" }));
    expect(routinePane()).toBeNull();
    expect(document.querySelector(".detail-pane")).toBeNull();
    expect(body().classList.contains("nodetail")).toBe(true);
    expect(cards()).toHaveLength(2);
    expect(marked()).toHaveLength(0);
  });

  it("brings the pane back with the picked routine", async () => {
    open();
    await userEvent.click(screen.getByRole("button", { name: "Close Routines detail" }));
    await userEvent.click(cardFor("Weekly digest"));
    expect(body().classList.contains("nodetail")).toBe(false);
    expect(paneTitle()).toBe("Weekly digest");
    expect(closeButton()).toBeTruthy();
    expect(marked().map((card) => card.textContent?.includes("Weekly digest"))).toEqual([true]);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const first = open();
    await userEvent.click(screen.getByRole("button", { name: "Close Routines detail" }));
    first.unmount();
    open();
    await waitFor(() => expect(cards()).toHaveLength(2));
    expect(routinePane()).toBeNull();
    expect(body().classList.contains("nodetail")).toBe(true);
    expect(marked()).toHaveLength(0);
  });

  it("opens the pane on arrival at a named routine, even after a close", async () => {
    const first = open();
    await userEvent.click(screen.getByRole("button", { name: "Close Routines detail" }));
    first.unmount();
    open("r2");
    await waitFor(() => expect(paneTitle()).toBe("Weekly digest"));
    expect(body().classList.contains("nodetail")).toBe(false);
    expect(closeButton()).toBeTruthy();
  });
});
