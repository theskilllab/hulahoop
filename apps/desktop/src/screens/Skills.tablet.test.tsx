/**
 * Skills at 820 on a tablet (iPad piece 3, D1, D2, T4): the first skill shows
 * beside the list in a pane titled Skill; its close button removes the detail,
 * sets `nodetail` and marks no row; picking a row brings it back; a closed
 * Skills stays closed after leaving the screen; an edit typed just before the
 * close is written at once, not left to the save timer; showing a skill and
 * letting the save timer run saves nothing.
 */
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Skill } from "../api";

const api = vi.hoisted(() => ({
  loadSkills: vi.fn(),
  loadSkillUsage: vi.fn(),
  loadAgentSkills: vi.fn(),
  updateSkill: vi.fn(),
  createSkill: vi.fn(),
  deleteSkill: vi.fn(),
  setAgentSkills: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { atTablet, leaveTablet } from "../test/tablet";
import Skills from "./Skills";

const skill = (id: string, name: string, description: string): Skill => ({
  id,
  name,
  description,
  source: `# ${name}`,
  updatedAt: "2026-01-01T00:00:00Z",
});

const tests = skill("s1", "tests-first", "Write the test before the code.");
const review = skill("s2", "careful-review", "Read the diff twice.");

const rows = () => Array.from(document.querySelectorAll<HTMLElement>(".skills-roster button.skill"));
const rowFor = (name: string) => rows().find((row) => row.textContent?.includes(name)) as HTMLElement;
const marked = () => rows().filter((row) => row.getAttribute("aria-selected") === "true");
const body = () => document.querySelector(".skills-body") as HTMLElement;
const pane = () => document.querySelector<HTMLElement>(".skills-pane");
const pause = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)));
const closeButton = () => screen.queryByRole("button", { name: "Close Skills detail" });

beforeEach(async () => {
  api.loadSkills.mockResolvedValue([tests, review]);
  api.loadSkillUsage.mockResolvedValue({});
  api.loadAgentSkills.mockResolvedValue([]);
  api.updateSkill.mockReset();
  api.updateSkill.mockResolvedValue(undefined);
  await atTablet();
});
afterEach(() => leaveTablet());

describe("Skills on a tablet", () => {
  it("shows the first skill beside the list, in a pane titled Skill with a close button", async () => {
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(pane()).toBeTruthy());
    const detail = document.querySelector(".detail-pane") as HTMLElement;
    expect(detail).toBeTruthy();
    expect(detail.querySelector(".detail-pane-title")?.textContent).toBe("Skill");
    expect(within(detail).getByRole("button", { name: "Close Skills detail" })).toBeTruthy();
    expect(detail.contains(pane())).toBe(true);
    expect(within(detail).getByRole("heading", { level: 2, name: "tests-first" })).toBeTruthy();
    expect(body().classList.contains("nodetail")).toBe(false);
    expect(marked().map((row) => row.textContent?.includes("tests-first"))).toEqual([true]);
  });

  it("removes the detail on close, sets nodetail and marks no row", async () => {
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(closeButton()).toBeTruthy());
    await userEvent.click(closeButton()!);
    expect(pane()).toBeNull();
    expect(document.querySelector(".detail-pane")).toBeNull();
    expect(body().classList.contains("nodetail")).toBe(true);
    expect(rows()).toHaveLength(2);
    expect(marked()).toHaveLength(0);
  });

  it("brings the detail back with the picked row", async () => {
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(closeButton()).toBeTruthy());
    await userEvent.click(closeButton()!);
    await userEvent.click(rowFor("careful-review"));
    expect(body().classList.contains("nodetail")).toBe(false);
    expect(within(pane()!).getByRole("heading", { level: 2, name: "careful-review" })).toBeTruthy();
    expect(closeButton()).toBeTruthy();
    expect(marked().map((row) => row.textContent?.includes("careful-review"))).toEqual([true]);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const first = render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(closeButton()).toBeTruthy());
    await userEvent.click(closeButton()!);
    first.unmount();
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(pane()).toBeNull();
    expect(body().classList.contains("nodetail")).toBe(true);
    expect(marked()).toHaveLength(0);
  });

  it("writes an edit typed just before the close at once, without waiting for the timer", async () => {
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(closeButton()).toBeTruthy());
    fireEvent.change(screen.getByPlaceholderText("one line: the task it fits"), {
      target: { value: "Write the failing test first." },
    });
    expect(api.updateSkill).not.toHaveBeenCalled();
    fireEvent.click(closeButton()!);
    expect(api.updateSkill).toHaveBeenCalledWith("s1", expect.objectContaining({ description: "Write the failing test first." }));
    expect(pane()).toBeNull();
  });

  it("saves nothing when a skill is only shown and the save timer runs", async () => {
    const { unmount } = render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(pane()).toBeTruthy());
    const detail = document.querySelector(".detail-pane") as HTMLElement;
    expect(within(detail).getByRole("heading", { level: 2, name: "tests-first" })).toBeTruthy();
    await waitFor(() => expect(detail.querySelector(".richtext-prose")).toBeTruthy());
    await pause(900);
    expect(api.updateSkill).not.toHaveBeenCalled();
    unmount();
    expect(api.updateSkill).not.toHaveBeenCalled();
  });
});
