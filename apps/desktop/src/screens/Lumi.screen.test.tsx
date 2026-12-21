/**
 * Lumi as a screen, as App draws it on a tablet (iPad plan D6): inside the
 * stage, a panel `as-panel as-screen` when open and nothing at all when
 * closed (never the pill); no Back, Larger or Collapse, and Escape does not
 * close it. Its unread count goes out through `onUnread`. Without
 * `onOpenSettings` the no-harness line sends the person to the Mac.
 */
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps, ComponentType } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ askLumi: vi.fn(), loadLumiMessages: vi.fn() }));
vi.mock("../api", () => api);
vi.mock("../lumiApi", () => ({ undoLumiAction: vi.fn() }));

import LumiPanel from "./Lumi";
import { writeSeen } from "../lumiUnread";

type ScreenProps = Omit<ComponentProps<typeof LumiPanel>, "onOpenSettings"> & {
  onOpenSettings?: () => void;
  screen?: boolean;
  onUnread?: (count: number) => void;
};
// The new props are not in Lumi's type yet; the contract is checked at run time.
const Lumi = LumiPanel as unknown as ComponentType<ScreenProps>;

const workspace = { id: "w", name: "Hulahoop", slug: "hulahoop", defaultPrefix: "HUL", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function report(id: string, createdAt: string) {
  return {
    id,
    role: "lumi",
    body: "Routine report",
    context: null,
    createdAt,
    askedBy: null,
    reading: null,
    sources: [],
    artifactSources: [],
    actions: [],
    chips: [],
    skipped: [],
    routineId: "r1",
    title: "Morning",
    createdRoutines: [],
  };
}

function renderScreen(over: Partial<ScreenProps> = {}) {
  const onToggle = vi.fn();
  const view = render(
    <Lumi
      workspace={workspace}
      context="the board"
      open
      screen
      onToggle={onToggle}
      onActed={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifact={() => {}}
      onOpenRoutine={() => {}}
      {...over}
    />,
  );
  return { onToggle, ...view };
}

beforeEach(() => {
  localStorage.clear();
  api.loadLumiMessages.mockReset();
  api.loadLumiMessages.mockResolvedValue([]);
});

describe("Lumi as a screen", () => {
  it("is a panel with the class as-panel as-screen", async () => {
    renderScreen();
    const panel = await screen.findByRole("complementary", { name: "Lumi" });
    expect(panel.classList.contains("as-panel")).toBe(true);
    expect(panel.classList.contains("as-screen")).toBe(true);
  });

  it("has no Back, Larger, Smaller or Collapse", async () => {
    renderScreen({ back: "Tasks" });
    await screen.findByRole("complementary", { name: "Lumi" });
    expect(screen.queryByRole("button", { name: /^Back/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Make Lumi larger" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Make Lumi smaller" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Collapse Lumi" })).toBeNull();
  });

  it("does not close from Escape", async () => {
    const { onToggle } = renderScreen();
    await screen.findByRole("complementary", { name: "Lumi" });
    await userEvent.type(screen.getByRole("textbox", { name: "Message Lumi" }), "{Escape}");
    expect(onToggle).not.toHaveBeenCalled();
  });

  it("draws nothing at all when closed: no pill", async () => {
    const { container } = renderScreen({ open: false });
    await waitFor(() => expect(api.loadLumiMessages).toHaveBeenCalled());
    expect(container.innerHTML).toBe("");
    expect(screen.queryByRole("button", { name: /Lumi/ })).toBeNull();
  });

  it("tells its unread reports through onUnread while closed", async () => {
    writeSeen(workspace.id, "2026-12-01T00:00:00Z");
    api.loadLumiMessages.mockResolvedValue([report("m1", "2026-12-02T08:00:00Z"), report("m2", "2026-12-03T08:00:00Z")]);
    const onUnread = vi.fn();
    const { container } = renderScreen({ open: false, onUnread });
    await waitFor(() => expect(onUnread).toHaveBeenLastCalledWith(2));
    // The count is the rail's to show: no pill and no peek in the stage.
    expect(container.innerHTML).toBe("");
  });
});

describe("Lumi with no harness and no settings to open", () => {
  it("sends the person to Workspace settings on the Mac, with no link", async () => {
    renderScreen({ workspace: { ...workspace, lumiHarness: null, lumiModel: null } });
    const panel = await screen.findByRole("complementary", { name: "Lumi" });
    await waitFor(() =>
      expect(panel.textContent).toContain(
        "Lumi has no harness yet, so there is nothing to answer with. Pick one in Workspace settings on your Mac.",
      ),
    );
    expect(panel.querySelector(".linkbtn")).toBeNull();
  });
});
