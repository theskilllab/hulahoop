/**
 * The Routines screen as App draws it: the list and its filter, the detail
 * pane with its run history, and Stop, Start, Run now and Delete going to the
 * server. A small stand-in server answers `gql`, so a button press is seen
 * through a real reload of `useRoutines`.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { gql } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn(),
}));

import type { Routine, RoutineFiring } from "../routineApi";
import { useRoutines } from "../useRoutines";
import Routines from "./Routines";

// Saturday 12 December 2026, 10:00 UTC.
const NOW = new Date("2026-12-12T10:00:00Z");

const firing = (over: Partial<RoutineFiring>): RoutineFiring => ({
  id: "f",
  trigger: "schedule",
  status: "sent",
  reason: null,
  startedAt: "2026-12-12T08:15:00Z",
  messageId: null,
  ...over,
});

const recap = (): Routine => ({
  id: "r1",
  name: "Daily recap",
  prompt: "Recap the day's progress for the team.",
  schedule: "Daily at 18:00",
  timeZone: "UTC",
  active: true,
  nextRunAt: "2026-12-12T18:00:00Z",
  runs: [
    firing({ id: "f1", trigger: "run_now", status: "sent", startedAt: "2026-12-12T08:15:00Z", messageId: "m-sent" }),
    firing({ id: "f2", status: "failed", startedAt: "2026-12-11T18:00:00Z", reason: "The harness is not configured" }),
    firing({ id: "f3", status: "skipped", startedAt: "2026-12-10T18:00:00Z", reason: "The previous run was still going" }),
  ],
});

const digest = (): Routine => ({
  id: "r2",
  name: "Weekly digest",
  prompt: "Summarise the week's merged pull requests.",
  schedule: "Weekly on Monday at 09:00",
  timeZone: "UTC",
  active: false,
  nextRunAt: null,
  runs: [],
});

const standup = (): Routine => ({
  id: "r3",
  name: "Standup notes",
  prompt: "List what each agent did since yesterday.",
  schedule: "Daily at 09:00",
  timeZone: "Asia/Jakarta",
  active: true,
  nextRunAt: "2026-12-13T02:00:00Z",
  runs: [firing({ id: "f4", status: "running", startedAt: "2026-12-12T02:00:00Z" })],
});

/** What the stand-in server holds; the mutations change it. */
let stored: Routine[] = [];
/** What `runRoutineNow` answers: a firing, or an error to throw. */
let runNowAnswer: { status: string; reason: string | null } | Error = { status: "running", reason: null };

function serve(query: string, variables?: Record<string, unknown>): unknown {
  const id = variables?.id;
  if (query.includes("stopRoutine")) {
    stored = stored.map((r) => (r.id === id ? { ...r, active: false, nextRunAt: null } : r));
    return { stopRoutine: { id } };
  }
  if (query.includes("startRoutine")) {
    stored = stored.map((r) => (r.id === id ? { ...r, active: true, nextRunAt: "2026-12-14T09:00:00Z" } : r));
    return { startRoutine: { id } };
  }
  if (query.includes("deleteRoutine")) {
    stored = stored.filter((r) => r.id !== id);
    return { deleteRoutine: true };
  }
  if (query.includes("runRoutineNow")) {
    if (runNowAnswer instanceof Error) throw runNowAnswer;
    return { runRoutineNow: { id: "f-new", ...runNowAnswer } };
  }
  if (query.includes("routines")) return { routines: structuredClone(stored) };
  return {};
}

function Harness({ onOpenReport }: { onOpenReport: (messageId: string) => void }) {
  const { routines, reload } = useRoutines("w1");
  return <Routines routines={routines} onChanged={reload} onOpenReport={onOpenReport} />;
}

async function setup(routines: Routine[]) {
  stored = routines;
  const onOpenReport = vi.fn();
  const view = render(<Harness onOpenReport={onOpenReport} />);
  if (routines.length) await waitFor(() => expect(rows(view.container)).toHaveLength(routines.length));
  return { ...view, onOpenReport };
}

const rows = (container: HTMLElement) => [...container.querySelectorAll<HTMLElement>(".skills-roster .acard")];

function rowOf(container: HTMLElement, name: string): HTMLElement {
  const row = rows(container).find((entry) => entry.querySelector("strong")?.textContent === name);
  if (!row) throw new Error(`no row for ${name}`);
  return row;
}

function pane(container: HTMLElement): HTMLElement {
  const node = container.querySelector<HTMLElement>(".skills-pane");
  if (!node) throw new Error("no detail pane");
  return node;
}

const paneTitle = (container: HTMLElement) => pane(container).querySelector("h2")?.textContent ?? "";
const history = (container: HTMLElement) => within(pane(container)).getByRole("list", { name: "Run history" });
const filter = () => screen.getByRole("group", { name: "Which routines to show" });
const calls = (name: string) => vi.mocked(gql).mock.calls.filter(([query]) => query.includes(name));

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
  runNowAnswer = { status: "running", reason: null };
  vi.mocked(gql).mockReset();
  vi.mocked(gql).mockImplementation(async (query: string, variables?: Record<string, unknown>) =>
    serve(query, variables) as never,
  );
});

afterEach(() => {
  vi.useRealTimers();
});

describe("the routine list", () => {
  it("shows each routine's name, chip, schedule and next run", async () => {
    const { container } = await setup([recap(), digest(), standup()]);
    const first = rowOf(container, "Daily recap");
    expect(first.textContent).toContain("Active");
    expect(first.textContent).toContain("Daily at 18:00");
    expect(first.textContent).toContain("Next: Today, 18:00");
    const stopped = rowOf(container, "Weekly digest");
    expect(stopped.textContent).toContain("Stopped");
    expect(stopped.textContent).toContain("Weekly on Monday at 09:00");
    expect(stopped.textContent).toContain("Next: Stopped");
    // Standup keeps Jakarta time: 02:00 UTC on the 13th is 09:00 there.
    expect(rowOf(container, "Standup notes").textContent).toContain("Next: Tomorrow, 09:00");
  });

  it("counts the active routines in the header", async () => {
    await setup([recap(), digest(), standup()]);
    expect(screen.getByText("2 active routines")).toBeTruthy();
  });

  it("filters All, Active and Stopped", async () => {
    const { container } = await setup([recap(), digest(), standup()]);
    expect(within(filter()).getByRole("button", { name: "All" }).getAttribute("aria-pressed")).toBe("true");
    await userEvent.click(within(filter()).getByRole("button", { name: "Active" }));
    expect(rows(container).map((row) => row.querySelector("strong")?.textContent)).toEqual(["Daily recap", "Standup notes"]);
    await userEvent.click(within(filter()).getByRole("button", { name: "Stopped" }));
    expect(rows(container).map((row) => row.querySelector("strong")?.textContent)).toEqual(["Weekly digest"]);
  });

  it("says so when the filter leaves nothing", async () => {
    await setup([recap()]);
    await userEvent.click(within(filter()).getByRole("button", { name: "Stopped" }));
    expect(screen.getByText("No routines match this filter.")).toBeTruthy();
  });

  it("marks the selected row and opens it in the pane", async () => {
    const { container } = await setup([recap(), digest()]);
    expect(rowOf(container, "Daily recap").getAttribute("aria-selected")).toBe("true");
    expect(paneTitle(container)).toContain("Daily recap");
    await userEvent.click(rowOf(container, "Weekly digest"));
    expect(rowOf(container, "Weekly digest").getAttribute("aria-selected")).toBe("true");
    expect(rowOf(container, "Daily recap").getAttribute("aria-selected")).toBe("false");
    expect(paneTitle(container)).toContain("Weekly digest");
  });
});

describe("the detail pane", () => {
  it("shows the prompt, the chips, the last and next run and the zone, in order", async () => {
    const { container } = await setup([recap()]);
    const node = pane(container);
    const text = node.textContent ?? "";
    expect(text).toContain("Recap the day's progress for the team.");
    expect(text).toContain("Daily at 18:00");
    expect(text).toContain("Sent to Lumi");
    expect(text).toContain("Active");
    expect(text).toContain("Times are in UTC");
    const order = ["Last run", "Today, 08:15", "Next run", "Today, 18:00", "Times are in UTC", "Prompt", "Run history", "Delete routine"];
    const at = order.map((part) => text.indexOf(part));
    expect(at.every((index) => index >= 0), `missing one of ${order.join(", ")}`).toBe(true);
    expect([...at].sort((a, b) => a - b)).toEqual(at);
  });

  it("shows times in the routine's zone", async () => {
    const { container } = await setup([standup()]);
    const text = pane(container).textContent ?? "";
    expect(text).toContain("Times are in Asia/Jakarta");
    // 02:00 UTC is 09:00 in Jakarta.
    expect(text).toContain("Today, 09:00");
    expect(text).toContain("Tomorrow, 09:00");
  });

  it("says Not run yet and how to start, with no firings", async () => {
    const { container } = await setup([digest()]);
    const text = pane(container).textContent ?? "";
    expect(text).toContain("Not run yet");
    expect(text).toContain("No runs yet. Press Run now and Lumi will post the first report.");
  });

  it("never shows a report", async () => {
    const { container } = await setup([recap()]);
    expect(pane(container).querySelector(".as-md, .md")).toBeNull();
  });
});

describe("the run history", () => {
  it("labels each row with a word, and a failed or skipped row with its reason", async () => {
    const { container } = await setup([recap()]);
    const items = within(history(container)).getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items[0].textContent).toContain("Sent");
    expect(items[0].textContent).toContain("Today, 08:15");
    expect(items[1].textContent).toContain("Failed");
    expect(items[1].textContent).toContain("Yesterday, 18:00");
    expect(items[1].textContent).toContain("The harness is not configured");
    expect(items[2].textContent).toContain("Skipped");
    expect(items[2].textContent).toContain("Thu 10 Dec, 18:00");
    expect(items[2].textContent).toContain("The previous run was still going");
  });

  it("gives every status chip a glyph as well as a word", async () => {
    const { container } = await setup([recap()]);
    for (const item of within(history(container)).getAllByRole("listitem")) {
      expect(item.querySelector(".chip svg")).not.toBeNull();
    }
  });

  it("marks a firing a person started with Run now, and no other", async () => {
    const { container } = await setup([recap()]);
    const items = within(history(container)).getAllByRole("listitem");
    expect(items[0].textContent).toContain("Run now");
    expect(items[1].textContent).not.toContain("Run now");
  });

  it("shows a running firing as Running", async () => {
    const { container } = await setup([standup()]);
    expect(within(history(container)).getByRole("listitem").textContent).toContain("Running");
  });

  it("opens a sent row's report in Lumi", async () => {
    const { container, onOpenReport } = await setup([recap()]);
    await userEvent.click(within(history(container)).getByRole("button", { name: "Open the report of Today, 08:15 in Lumi" }));
    expect(onOpenReport).toHaveBeenCalledWith("m-sent");
  });

  it("makes only the sent row a button", async () => {
    const { container } = await setup([recap()]);
    const buttons = within(history(container)).getAllByRole("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0].getAttribute("aria-label")).toBe("Open the report of Today, 08:15 in Lumi");
  });

  it("makes no running row a button", async () => {
    const { container } = await setup([standup()]);
    expect(within(history(container)).queryAllByRole("button")).toHaveLength(0);
  });
});

describe("the actions", () => {
  it("stops a routine, and the button then reads Start", async () => {
    const { container } = await setup([recap()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Stop" }));
    expect(gql).toHaveBeenCalledWith(expect.stringContaining("stopRoutine"), { id: "r1" });
    expect(await within(pane(container)).findByRole("button", { name: "Start" })).toBeTruthy();
    expect(within(pane(container)).queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("starts a stopped routine", async () => {
    const { container } = await setup([digest()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Start" }));
    expect(gql).toHaveBeenCalledWith(expect.stringContaining("startRoutine"), { id: "r2" });
    expect(await within(pane(container)).findByRole("button", { name: "Stop" })).toBeTruthy();
  });

  it("keeps a routine stopped under the Active filter open in the pane", async () => {
    const { container } = await setup([recap(), standup()]);
    await userEvent.click(within(filter()).getByRole("button", { name: "Active" }));
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Stop" }));
    await within(pane(container)).findByRole("button", { name: "Start" });
    expect(paneTitle(container)).toContain("Daily recap");
    expect(rows(container).map((row) => row.querySelector("strong")?.textContent)).toEqual(["Standup notes"]);
  });

  it("runs a routine now", async () => {
    const { container } = await setup([recap()]);
    const loads = calls("routines(").length;
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Run now" }));
    expect(gql).toHaveBeenCalledWith(expect.stringContaining("runRoutineNow"), { id: "r1" });
    await waitFor(() => expect(calls("routines(").length).toBeGreaterThan(loads));
    expect(screen.queryByText(/still running/)).toBeNull();
  });

  it("shows a Run now refusal as the screen's error line", async () => {
    runNowAnswer = new Error("Daily recap is still running; wait for it to finish");
    const { container } = await setup([recap()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Run now" }));
    const line = await screen.findByText(/Daily recap is still running; wait for it to finish/);
    expect(line.closest("[role=alert]")).not.toBeNull();
  });

  it("shows why a run that came back failed sent nothing", async () => {
    runNowAnswer = { status: "failed", reason: "Lumi has no harness yet" };
    const { container } = await setup([recap()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Run now" }));
    const line = await screen.findByText(/Lumi has no harness yet/);
    expect(line.closest("[role=alert]")).not.toBeNull();
  });

  it("asks before deleting, and Keep cancels", async () => {
    const { container } = await setup([recap(), digest()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Delete routine" }));
    expect(screen.getByText(`Delete "Daily recap"? Its past reports stay in Lumi's panel.`)).toBeTruthy();
    expect(calls("deleteRoutine")).toHaveLength(0);
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    expect(screen.queryByText(/Its past reports stay in Lumi's panel/)).toBeNull();
    expect(calls("deleteRoutine")).toHaveLength(0);
    expect(paneTitle(container)).toContain("Daily recap");
  });

  it("deletes after the confirm and selects the first routine left", async () => {
    const { container } = await setup([recap(), digest()]);
    await userEvent.click(within(pane(container)).getByRole("button", { name: "Delete routine" }));
    await userEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(gql).toHaveBeenCalledWith(expect.stringContaining("deleteRoutine"), { id: "r1" });
    await waitFor(() => expect(rows(container)).toHaveLength(1));
    expect(paneTitle(container)).toContain("Weekly digest");
  });
});

describe("the empty screen", () => {
  it("says there are no routines and that Lumi sets them up", async () => {
    await setup([]);
    expect(await screen.findByText("No routines yet")).toBeTruthy();
    expect(
      screen.getByText(/A routine is something Lumi does on a schedule and reports in its panel\. Ask Lumi to set one up/),
    ).toBeTruthy();
    expect(screen.getByText(/send me a recap of the day's progress every day/)).toBeTruthy();
  });

  it("has no New routine button, empty or not", async () => {
    await setup([]);
    await screen.findByText("No routines yet");
    expect(screen.queryByRole("button", { name: /New routine/i })).toBeNull();
  });

  it("has no New routine button with routines listed", async () => {
    await setup([recap()]);
    expect(screen.queryByRole("button", { name: /New routine/i })).toBeNull();
  });
});

describe("opening the screen on a routine", () => {
  it("starts on the routine it is given", () => {
    const { container } = render(
      <Routines routines={[recap(), digest()]} onChanged={async () => {}} onOpenReport={() => {}} initialSelectedId="r2" />,
    );
    expect(paneTitle(container)).toContain("Weekly digest");
    expect(rowOf(container, "Weekly digest").getAttribute("aria-selected")).toBe("true");
  });

  it("falls back to the first routine for an id it does not have", () => {
    const { container } = render(
      <Routines routines={[recap(), digest()]} onChanged={async () => {}} onOpenReport={() => {}} initialSelectedId="gone" />,
    );
    expect(paneTitle(container)).toContain("Daily recap");
  });
});
