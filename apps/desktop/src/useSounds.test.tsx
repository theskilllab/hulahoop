/**
 * When the app plays a sound, judged by what reaches the shell's `play_sound`:
 * each list App loads is compared with the one before it in the same
 * workspace. None of this listens to audio; the shell is a stand-in.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "./api";

const lookup = vi.hoisted(() => ({ loadIssueStatus: vi.fn() }));
vi.mock("./issueStatus", () => lookup);

import { SOUNDS_KEY } from "./sounds";
import { useSounds } from "./useSounds";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

const task = (number: number, status: string, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status,
    pinnedComment: null,
    assignee: null,
    updatedAt: "2026-12-01T00:00:00Z",
    ...over,
  }) as IssueSummary;

const question = (number: number) =>
  task(number, "blocked", {
    pinnedComment: { id: `c${number}`, author: "Architect", authorType: "agent", body: "?", pinned: true, createdAt: "" },
  } as Partial<IssueSummary>);

interface Props {
  workspaceId: string | null;
  issues: IssueSummary[];
  onInbox: boolean;
}

let bridge: Bridge;
let focused = true;

const played = () => bridge.invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => (args as { sound: string }).sound);
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));

/** Mounts the hook with a first list, then lets the test hand it the next ones. */
async function mount(issues: IssueSummary[], over: Partial<Props> = {}) {
  const view = renderHook((props: Props) => useSounds(props), {
    initialProps: { workspaceId: "w1", issues, onInbox: false, ...over },
  });
  await settle();
  const next = async (more: IssueSummary[], change: Partial<Props> = {}) => {
    view.rerender({ workspaceId: "w1", issues: more, onInbox: false, ...change });
    await settle();
  };
  return next;
}

beforeEach(() => {
  localStorage.clear();
  focused = true;
  vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
  bridge = { invoke: vi.fn().mockResolvedValue(null) };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  lookup.loadIssueStatus.mockReset();
  lookup.loadIssueStatus.mockResolvedValue("in_progress");
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
  vi.restoreAllMocks();
});

describe("loading the app (Done when 1, 2)", () => {
  it("plays nothing for the first list, even with Inbox items and done tasks in it", async () => {
    await mount([question(1), task(2, "in_review"), task(3, "done"), task(4, "done")]);
    expect(played()).toEqual([]);
    expect(lookup.loadIssueStatus).not.toHaveBeenCalled();
  });

  it("plays nothing when the workspace changes, or comes back after none", async () => {
    const view = renderHook((props: Props) => useSounds(props), {
      initialProps: { workspaceId: "w1" as string | null, issues: [task(1, "in_progress")], onInbox: false },
    });
    await settle();
    view.rerender({ workspaceId: "w2", issues: [question(5), task(6, "in_review")], onInbox: false });
    await settle();
    view.rerender({ workspaceId: null, issues: [], onInbox: false });
    await settle();
    view.rerender({ workspaceId: "w2", issues: [question(5), task(6, "in_review"), question(7)], onInbox: false });
    await settle();
    expect(played()).toEqual([]);
  });
});

describe("the Inbox sound (Done when 1)", () => {
  it("plays once when the Inbox count goes up", async () => {
    const next = await mount([task(1, "in_progress")]);
    await next([question(1)]);
    expect(played()).toEqual(["inbox"]);
  });

  it("plays nothing when the count goes down or stays", async () => {
    const next = await mount([question(1), task(2, "in_review")]);
    await next([task(1, "in_progress"), task(2, "in_progress")]);
    await next([task(1, "in_progress"), task(2, "in_progress")]);
    expect(played()).toEqual([]);
  });
});

describe("the Done sound (Done when 2)", () => {
  it("plays when a task in the list reaches done", async () => {
    const next = await mount([task(1, "in_progress"), task(2, "todo")]);
    await next([task(1, "done"), task(2, "todo")]);
    expect(played()).toEqual(["done"]);
  });

  it("plays once when three tasks reach done together", async () => {
    const next = await mount([task(1, "in_progress"), task(2, "todo"), task(3, "in_review")]);
    await next([task(1, "done"), task(2, "done"), task(3, "done")]);
    expect(played()).toEqual(["done"]);
  });

  it("plays when an unfinished task vanishes and the server says it is done", async () => {
    lookup.loadIssueStatus.mockResolvedValue("done");
    const next = await mount([task(1, "in_review"), task(2, "todo")]);
    await next([task(2, "todo")]);
    expect(lookup.loadIssueStatus).toHaveBeenCalledWith("t1");
    expect(played()).toEqual(["done"]);
  });

  it("plays once when several vanished tasks are done", async () => {
    lookup.loadIssueStatus.mockResolvedValue("done");
    const next = await mount([task(1, "in_review"), task(2, "in_review"), task(3, "todo")]);
    await next([task(3, "todo")]);
    expect(played()).toEqual(["done"]);
  });

  it("plays nothing when the vanished task was cancelled, deleted or cannot be looked up", async () => {
    const answers = [() => Promise.resolve("cancelled"), () => Promise.resolve(null), () => Promise.reject(new Error("offline"))];
    for (const answer of answers) {
      bridge.invoke.mockClear();
      lookup.loadIssueStatus.mockReset();
      lookup.loadIssueStatus.mockImplementation(answer);
      const next = await mount([task(1, "in_progress"), task(2, "todo")]);
      await next([task(2, "todo")]);
      expect(lookup.loadIssueStatus).toHaveBeenCalledWith("t1");
      expect(played()).toEqual([]);
    }
  });

  it("does not look up done tasks that left the list, nor play for done tasks that joined it", async () => {
    const next = await mount([task(1, "in_progress"), task(2, "done"), task(3, "cancelled")]);
    await next([task(1, "in_progress")]);
    await next([task(1, "in_progress"), task(2, "done"), task(4, "done")]);
    expect(lookup.loadIssueStatus).not.toHaveBeenCalled();
    expect(played()).toEqual([]);
  });
});

describe("both together", () => {
  it("plays one sound, both, when the Inbox grows and a task reaches done in the same list", async () => {
    const next = await mount([task(1, "in_progress"), task(2, "in_progress")]);
    await next([question(1), task(2, "done")]);
    expect(played()).toEqual(["both"]);
  });

  it("plays both when the done task is one that vanished", async () => {
    lookup.loadIssueStatus.mockResolvedValue("done");
    const next = await mount([task(1, "in_progress"), task(2, "in_progress")]);
    await next([question(1)]);
    expect(played()).toEqual(["both"]);
  });
});

describe("with Play sounds off (Done when 3)", () => {
  it("plays nothing and looks nothing up", async () => {
    localStorage.setItem(SOUNDS_KEY, "off");
    const next = await mount([task(1, "in_progress"), task(2, "in_review"), task(3, "todo")]);
    await next([question(1), task(3, "done")]);
    expect(played()).toEqual([]);
    expect(lookup.loadIssueStatus).not.toHaveBeenCalled();
  });

  it("plays again once it is switched back on", async () => {
    localStorage.setItem(SOUNDS_KEY, "off");
    const next = await mount([task(1, "in_progress")]);
    await next([question(1)]);
    localStorage.setItem(SOUNDS_KEY, "on");
    await next([question(1), question(2)]);
    expect(played()).toEqual(["inbox"]);
  });
});

describe("the Inbox screen in front (Done when 4)", () => {
  it("skips the Inbox sound while the Inbox screen is in front", async () => {
    const next = await mount([task(1, "in_progress")], { onInbox: true });
    await next([question(1)], { onInbox: true });
    expect(played()).toEqual([]);
  });

  it("still plays the Done sound there, without the Inbox notes", async () => {
    const next = await mount([task(1, "in_progress"), task(2, "in_progress")], { onInbox: true });
    await next([question(1), task(2, "done")], { onInbox: true });
    expect(played()).toEqual(["done"]);
  });

  it("plays the Inbox sound on the Inbox screen when the app is in the background", async () => {
    focused = false;
    const next = await mount([task(1, "in_progress")], { onInbox: true });
    await next([question(1)], { onInbox: true });
    expect(played()).toEqual(["inbox"]);
  });

  it("plays the Inbox sound on any other screen", async () => {
    const next = await mount([task(1, "in_progress")]);
    await next([question(1)], { onInbox: false });
    expect(played()).toEqual(["inbox"]);
  });
});
