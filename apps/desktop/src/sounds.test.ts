/**
 * The sounds' decision, in pieces: the setting on this device, what a list
 * held, what changed between two lists, which sound that calls for, and that
 * the sound is handed to the shell and to nothing else.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "./api";
import { changeBetween, playSound, seenIn, setSoundsOn, soundFor, soundsOn, SOUNDS_KEY } from "./sounds";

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

beforeEach(() => localStorage.clear());

describe("the Play sounds setting (Done when 3, 5)", () => {
  it("is on when nothing is stored", () => {
    expect(SOUNDS_KEY).toBe("hulahoop.sounds");
    expect(soundsOn()).toBe(true);
  });

  it("is off only when off is stored", () => {
    localStorage.setItem(SOUNDS_KEY, "off");
    expect(soundsOn()).toBe(false);
    localStorage.setItem(SOUNDS_KEY, "on");
    expect(soundsOn()).toBe(true);
    localStorage.setItem(SOUNDS_KEY, "something else");
    expect(soundsOn()).toBe(true);
  });

  it("is kept on this device", () => {
    setSoundsOn(false);
    expect(localStorage.getItem(SOUNDS_KEY)).toBe("off");
    expect(soundsOn()).toBe(false);
    setSoundsOn(true);
    expect(localStorage.getItem(SOUNDS_KEY)).toBe("on");
    expect(soundsOn()).toBe(true);
  });
});

describe("seenIn", () => {
  it("counts the Inbox and keeps each task's status", () => {
    const seen = seenIn([question(1), task(2, "in_review"), task(3, "in_progress"), task(4, "done")]);
    expect(seen.inbox).toBe(2);
    expect(seen.statuses.get("t3")).toBe("in_progress");
    expect(seen.statuses.get("t4")).toBe("done");
    expect(seen.statuses.size).toBe(4);
  });
});

describe("changeBetween (Done when 1, 2)", () => {
  it("sees the Inbox count go up", () => {
    const before = seenIn([task(1, "in_progress")]);
    expect(changeBetween(before, [task(1, "in_review")]).inboxUp).toBe(true);
  });

  it("does not see it go up when it goes down or stays", () => {
    const before = seenIn([task(1, "in_review"), question(2)]);
    expect(changeBetween(before, [task(1, "in_progress"), question(2)]).inboxUp).toBe(false);
    expect(changeBetween(before, [task(1, "in_review"), question(2)]).inboxUp).toBe(false);
  });

  it("sees a task that was unfinished and is done now", () => {
    const before = seenIn([task(1, "in_review"), task(2, "in_progress")]);
    const change = changeBetween(before, [task(1, "done"), task(2, "in_progress")]);
    expect(change.done).toBe(true);
    expect(change.gone).toEqual([]);
  });

  it("does not count a task that was done already, or one that is cancelled now", () => {
    const before = seenIn([task(1, "done"), task(2, "in_progress")]);
    const change = changeBetween(before, [task(1, "done"), task(2, "cancelled")]);
    expect(change.done).toBe(false);
    expect(change.gone).toEqual([]);
  });

  it("lists the unfinished tasks that are gone, and only those", () => {
    const before = seenIn([task(1, "in_review"), task(2, "done"), task(3, "cancelled"), task(4, "todo")]);
    const change = changeBetween(before, [task(4, "todo")]);
    expect(change.done).toBe(false);
    expect(change.gone).toEqual(["t1"]);
  });

  it("does not count done tasks that appear because the list started including them", () => {
    const before = seenIn([task(1, "in_progress")]);
    const change = changeBetween(before, [task(1, "in_progress"), task(2, "done"), task(3, "done")]);
    expect(change).toEqual({ inboxUp: false, done: false, gone: [] });
  });
});

describe("soundFor (Done when 1 to 4)", () => {
  const ask = (over: Partial<Parameters<typeof soundFor>[0]>) =>
    soundFor({ on: true, inboxUp: false, done: false, watchingInbox: false, ...over });

  it("is nothing when nothing changed", () => {
    expect(ask({})).toBeNull();
  });

  it("is the Inbox sound when the count went up", () => {
    expect(ask({ inboxUp: true })).toBe("inbox");
  });

  it("is the Done sound when a task reached Done", () => {
    expect(ask({ done: true })).toBe("done");
  });

  it("is both, as one sound, when both happened", () => {
    expect(ask({ inboxUp: true, done: true })).toBe("both");
  });

  it("is nothing with sounds off", () => {
    expect(ask({ on: false, inboxUp: true, done: true })).toBeNull();
  });

  it("skips the Inbox sound while the person watches the Inbox, and keeps the Done sound", () => {
    expect(ask({ inboxUp: true, watchingInbox: true })).toBeNull();
    expect(ask({ inboxUp: true, done: true, watchingInbox: true })).toBe("done");
    expect(ask({ done: true, watchingInbox: true })).toBe("done");
  });
});

describe("playSound", () => {
  type Bridge = { invoke: ReturnType<typeof vi.fn> };
  const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

  afterEach(() => {
    delete shellWindow.__TAURI_INTERNALS__;
  });

  it("hands the sound to the shell", () => {
    const bridge: Bridge = { invoke: vi.fn().mockResolvedValue(null) };
    shellWindow.__TAURI_INTERNALS__ = bridge;
    playSound("both");
    expect(bridge.invoke).toHaveBeenCalledWith("play_sound", { sound: "both" });
  });

  it("does nothing without a shell", () => {
    expect(() => playSound("inbox")).not.toThrow();
  });

  it("ignores a shell that cannot play", async () => {
    // Vitest fails the run on an unhandled rejection, so a refusal that escapes fails here.
    const bridge: Bridge = { invoke: vi.fn().mockRejectedValue(new Error("no player")) };
    shellWindow.__TAURI_INTERNALS__ = bridge;
    expect(() => playSound("done")).not.toThrow();
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(bridge.invoke).toHaveBeenCalledWith("play_sound", { sound: "done" });
  });
});
