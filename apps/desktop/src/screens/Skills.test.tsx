/**
 * Skills at the desktop width: showing a skill saves nothing. Its body is a
 * RichText field, and a field that is only shown reports no change, so the
 * save timer has nothing to write, while the screen is open or when it closes.
 */
import { act, render, screen, waitFor } from "@testing-library/react";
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

const pause = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)));

beforeEach(() => {
  api.loadSkills.mockResolvedValue([tests, review]);
  api.loadSkillUsage.mockResolvedValue({});
  api.loadAgentSkills.mockResolvedValue([]);
  api.updateSkill.mockResolvedValue(undefined);
});

describe("Skills at the desktop width", () => {
  it("saves nothing when a skill is only shown and the save timer runs", async () => {
    const { unmount } = render(<Skills workspaceId="w1" appSkills={[tests, review]} />);
    await waitFor(() => expect(screen.getByRole("heading", { level: 2, name: "tests-first" })).toBeTruthy());
    await waitFor(() => expect(document.querySelector(".richtext-prose")).toBeTruthy());
    await pause(900);
    expect(api.updateSkill).not.toHaveBeenCalled();
    unmount();
    expect(api.updateSkill).not.toHaveBeenCalled();
  });
});
