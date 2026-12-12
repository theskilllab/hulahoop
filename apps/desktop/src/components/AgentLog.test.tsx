import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ActivityLine } from "../api";
import { announce } from "../changes";
import AgentLog from "./AgentLog";

const api = vi.hoisted(() => ({ loadAgentActivity: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  ...api,
}));

/** A local time today, or `daysAgo` days before, as the server sends it. */
const time = (hours: number, minutes: number, daysAgo = 0) => {
  const day = new Date();
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() - daysAgo, hours, minutes).toISOString();
};

const line = (over: Partial<ActivityLine>): ActivityLine => ({
  id: "r1:start",
  at: time(9, 5),
  kind: "picked_up",
  text: "Picked up EX-1: Build the site",
  failed: false,
  runId: "r1",
  runStatus: "succeeded",
  issueKey: "EX-1",
  ...over,
});

const TODAY = [
  line({ id: "pull:j1", at: time(9, 40), kind: "pull_request", text: "Opened pull request #1" }),
  line({ id: "r1:end", at: time(9, 30), kind: "finished", text: "Finished: Built the site" }),
  line({}),
];
const YESTERDAY = line({ id: "r0:end", at: time(17, 2, 1), kind: "failed", text: "Failed: a network request failed", failed: true, runId: "r0", runStatus: "failed" });

function setup(pages: { lines: ActivityLine[]; more: boolean }[]) {
  for (const page of pages) api.loadAgentActivity.mockResolvedValueOnce(page);
  const onOpen = vi.fn();
  render(<AgentLog workspaceId="w1" agentId="a1" onOpen={onOpen} />);
  return onOpen;
}

const log = () => screen.findByRole("list");
const button = (text: string) => screen.findByRole("button", { name: new RegExp(text) });

describe("AgentLog", () => {
  it("draws the lines newest first, each with its time, under day labels", async () => {
    setup([{ lines: [...TODAY, YESTERDAY], more: false }]);

    const items = within(await log()).getAllByRole("listitem");

    expect(api.loadAgentActivity).toHaveBeenCalledWith("w1", "a1", undefined, 50);
    expect(items.map((item) => item.textContent)).toEqual([
      "Today",
      "09:40Opened pull request #1",
      "09:30Finished: Built the site",
      "09:05Picked up EX-1: Build the site",
      expect.not.stringMatching(/Today|\d\d:\d\d/),
      "17:02Failed: a network request failed",
    ]);
    expect(within(items[1]).getByText("09:40").tagName).toBe("TIME");
  });

  it("puts a failed line in the error colour and no other", async () => {
    setup([{ lines: [...TODAY, YESTERDAY], more: false }]);

    expect((await screen.findByText("Failed: a network request failed")).classList).toContain("bad");
    expect(screen.getByText("Finished: Built the site").classList).not.toContain("bad");
  });

  it("shows what the agent wrote as text, not Markdown or HTML", async () => {
    setup([{ lines: [line({ text: "Finished: **bold** <b>loud</b> [link](x)" })], more: false }]);

    expect(await screen.findByText("Finished: **bold** <b>loud</b> [link](x)")).toBeTruthy();
    expect(document.querySelector("strong, b, a")).toBeNull();
  });

  it("opens the line's run when a line is clicked", async () => {
    const onOpen = setup([{ lines: [...TODAY, YESTERDAY], more: false }]);

    await userEvent.click(await button("Failed: a network request failed"));

    expect(onOpen).toHaveBeenCalledWith(YESTERDAY);
  });

  it("shows the empty state for an agent with no runs", async () => {
    setup([{ lines: [], more: false }]);

    expect(await screen.findByText("No runs yet")).toBeTruthy();
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("asks for earlier lines with the oldest line's time, only while there are more", async () => {
    setup([
      { lines: TODAY, more: true },
      { lines: [YESTERDAY], more: false },
    ]);

    await userEvent.click(await button("Show earlier"));

    expect(api.loadAgentActivity).toHaveBeenLastCalledWith("w1", "a1", TODAY[2].at, 50);
    expect(await screen.findByText("Failed: a network request failed")).toBeTruthy();
    expect(screen.getByText("Picked up EX-1: Build the site")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Show earlier/ })).toBeNull();
  });

  it("reloads the newest page when the agent's runs change", async () => {
    setup([
      { lines: TODAY.slice(1), more: false },
      { lines: TODAY, more: false },
    ]);
    await screen.findByText("Finished: Built the site");

    act(() => announce({ tables: ["runner_jobs"], issueIds: [], runIds: [], reloadAll: false }));

    await waitFor(() => expect(screen.getByText("Opened pull request #1")).toBeTruthy());
    expect(within(await log()).getAllByRole("listitem")).toHaveLength(4);
  });
});
