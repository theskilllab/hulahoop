/**
 * Lumi with a `back` screen, as App opens it on a phone: a full-screen chat
 * whose header starts with Back to that screen and has no Larger or Collapse.
 * Without `back`, as on the Mac, the header is as it was.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ askLumi: vi.fn(), loadLumiMessages: vi.fn() }));
vi.mock("../api", () => api);
vi.mock("../lumiApi", () => ({ undoLumiAction: vi.fn() }));

import Lumi from "./Lumi";

const workspace = { id: "w", name: "Hulahoop", slug: "hulahoop", defaultPrefix: "HUL", lumiHarness: "pi", lumiModel: "m1", timeZone: null };

function renderLumi(over: { open?: boolean; back?: string } = {}) {
  const onToggle = vi.fn();
  render(
    <Lumi
      workspace={workspace}
      context="the board"
      open={over.open ?? true}
      onToggle={onToggle}
      onActed={() => {}}
      onOpenSettings={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifact={() => {}}
      onOpenRoutine={() => {}}
      back={over.back}
    />,
  );
  return onToggle;
}

beforeEach(() => {
  localStorage.clear();
  api.loadLumiMessages.mockResolvedValue([]);
});

describe("Lumi with a screen to go back to", () => {
  it("starts its header with Back to that screen, and has no Larger or Collapse", async () => {
    renderLumi({ back: "Tasks" });
    const panel = await screen.findByRole("complementary", { name: "Lumi" });
    const back = screen.getByRole("button", { name: "Back to Tasks" });
    expect(panel.querySelector(".as-h")?.firstElementChild).toBe(back);
    expect(back.textContent).toContain("Tasks");
    expect(screen.queryByRole("button", { name: "Make Lumi larger" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Collapse Lumi" })).toBeNull();
  });

  it("names the screen it was opened from", async () => {
    renderLumi({ back: "Cost control" });
    expect(await screen.findByRole("button", { name: "Back to Cost control" })).toBeTruthy();
  });

  it("closes from Back", async () => {
    const onToggle = renderLumi({ back: "Tasks" });
    await userEvent.click(await screen.findByRole("button", { name: "Back to Tasks" }));
    expect(onToggle).toHaveBeenCalledWith(false);
  });

  it("still closes from Escape", async () => {
    const onToggle = renderLumi({ back: "Tasks" });
    await screen.findByRole("complementary", { name: "Lumi" });
    await userEvent.type(screen.getByRole("textbox", { name: "Message Lumi" }), "{Escape}");
    expect(onToggle).toHaveBeenCalledWith(false);
  });

  it("draws no Lumi button while it is open", async () => {
    renderLumi({ back: "Tasks" });
    await screen.findByRole("complementary", { name: "Lumi" });
    expect(screen.queryByRole("button", { name: /^Open Lumi/ })).toBeNull();
  });
});

describe("Lumi at the Mac width", () => {
  it("has Larger and Collapse and no Back", async () => {
    renderLumi();
    await screen.findByRole("complementary", { name: "Lumi" });
    expect(screen.getByRole("button", { name: "Make Lumi larger" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Collapse Lumi" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Back/ })).toBeNull();
  });
});
