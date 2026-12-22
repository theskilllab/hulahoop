/**
 * Skills starts from App's list (Done when 2 and 3): opening it with App's
 * skills makes no `skills` request but still loads usage and each agent's
 * skills; a later list from App never replaces unsaved text; a write hands the
 * screen's list back to App.
 */
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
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
const TYPED = "Write the failing test first, then the code.";

const pause = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)));
const rowNames = () =>
  Array.from(document.querySelectorAll(".skills-roster button.skill strong")).map((row) => row.textContent);
const description = () =>
  document.querySelector<HTMLInputElement>("input[placeholder='one line: the task it fits']")!;

beforeEach(() => {
  for (const mock of Object.values(api)) mock.mockReset();
  api.loadSkills.mockResolvedValue([skill("s9", "loaded-by-the-screen", "Not App's.")]);
  api.loadSkillUsage.mockResolvedValue({});
  api.loadAgentSkills.mockResolvedValue([]);
  api.updateSkill.mockResolvedValue(undefined);
});

describe("Skills with App's list", () => {
  it("lists App's skills, makes no skills request, and loads usage and agents' skills", async () => {
    render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(api.loadAgentSkills).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(api.loadSkillUsage).toHaveBeenCalledTimes(1));
    await pause(50);
    expect(api.loadSkills).not.toHaveBeenCalled();
    expect(api.loadSkillUsage).toHaveBeenCalledWith("w1");
    expect(api.loadAgentSkills).toHaveBeenCalledWith("w1");
    expect(rowNames()).toEqual(["tests-first", "careful-review"]);
    expect(screen.getByRole("heading", { level: 2, name: "tests-first" })).toBeTruthy();
  });

  it("takes App's list when it arrives after the screen opened", async () => {
    const view = render(<Skills workspaceId="w1" appSkills={null} />);
    view.rerender(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(rowNames()).toEqual(["tests-first", "careful-review"]));
    expect(api.loadSkills).not.toHaveBeenCalled();
  });

  it("keeps unsaved text and its list when App sends a new list", async () => {
    const view = render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await screen.findByRole("heading", { level: 2, name: "tests-first" });
    fireEvent.change(description(), { target: { value: TYPED } });
    const newer = [
      { ...tests, description: "Changed somewhere else." },
      { ...review, description: "Also changed." },
      skill("s3", "third-skill", "One more."),
    ];
    view.rerender(<Skills workspaceId="w1" appSkills={newer} />);
    await pause(50);
    expect(description().value).toBe(TYPED);
    expect(rowNames()).toEqual(["tests-first", "careful-review"]);
  });

  it("hands its list, with the typed text, to onList when the save timer writes", async () => {
    const onList = vi.fn();
    render(<Skills workspaceId="w1" appSkills={[tests, review]} onList={onList} />);
    await screen.findByRole("heading", { level: 2, name: "tests-first" });
    fireEvent.change(description(), { target: { value: TYPED } });
    await pause(900);
    await waitFor(() => expect(api.updateSkill).toHaveBeenCalled());
    await waitFor(() =>
      expect(onList).toHaveBeenCalledWith([expect.objectContaining({ id: "s1", description: TYPED }), review]),
    );
  });
});
