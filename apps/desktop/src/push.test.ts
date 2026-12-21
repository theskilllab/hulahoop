// The pure half of push notifications: when the app asks for permission, what
// it sends the server, and where a tapped notification leads.
import { describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "./api";
import { hasRunningTask, PUSH_ASKED_KEY, pushStep, registrationBody, tapTarget } from "./push";

const task = (number: number, status: string): IssueSummary =>
  ({ id: `t${number}`, key: `HUL-${number}`, number, title: `Task ${number}`, status, moves: [] }) as unknown as IssueSummary;

describe("PUSH_ASKED_KEY", () => {
  it("is the key the asked flag is kept under", () => {
    expect(PUSH_ASKED_KEY).toBe("hulahoop.push.asked");
  });
});

describe("pushStep", () => {
  it("does nothing at start with nothing running and never asked", () => {
    expect(pushStep({ granted: false, asked: false, running: false })).toBe("nothing");
  });

  it("asks when a task runs and the app never asked", () => {
    expect(pushStep({ granted: false, asked: false, running: true })).toBe("ask");
  });

  it("never asks again after a refusal", () => {
    expect(pushStep({ granted: false, asked: true, running: true })).toBe("nothing");
  });

  it("registers whenever permission is granted, running or not", () => {
    expect(pushStep({ granted: true, asked: false, running: false })).toBe("register");
    expect(pushStep({ granted: true, asked: true, running: true })).toBe("register");
  });
});

describe("hasRunningTask", () => {
  it.each(["in_progress", "in_review", "blocked"])("counts a task that is %s", (status) => {
    expect(hasRunningTask([task(1, "todo"), task(2, status)])).toBe(true);
  });

  it("does not count tasks to do, in the backlog, done or cancelled", () => {
    expect(hasRunningTask(["todo", "backlog", "done", "cancelled"].map((status, i) => task(i, status)))).toBe(false);
    expect(hasRunningTask([])).toBe(false);
  });
});

describe("registrationBody", () => {
  it("names the workspace, Apple, the token, the APNs host and the Sounds switch", () => {
    expect(registrationBody({ workspace: "w1", token: "ab12", environment: "sandbox", sound: true })).toEqual({
      workspace: "w1",
      platform: "apple",
      token: "ab12",
      environment: "sandbox",
      sound: true,
    });
    expect(registrationBody({ workspace: "w1", token: "ab12", environment: "production", sound: false })).toEqual({
      workspace: "w1",
      platform: "apple",
      token: "ab12",
      environment: "production",
      sound: false,
    });
  });

  it("leaves the environment out when the shell did not answer sandbox or production", () => {
    for (const environment of [null, undefined, "staging"]) {
      const body = registrationBody({ workspace: "w1", token: "ab12", environment: environment as never, sound: true });
      expect(body).toEqual({ workspace: "w1", platform: "apple", token: "ab12", sound: true });
      expect("environment" in body).toBe(false);
    }
  });
});

describe("tapTarget", () => {
  // The app's list as it is on the phone: finished tasks are left out.
  const issues = [task(1, "blocked")];
  const tap = (data?: Record<string, string>) => ({ id: 1, data });
  const known = (ids: string[]) => vi.fn(async (id: string) => ids.includes(id));

  it.each(["question", "stopped", "review"])("opens the Inbox on the item of a %s", async (kind) => {
    expect(await tapTarget(tap({ kind, item: "t1" }), issues, known([]))).toEqual({ view: "inbox", openId: "t1" });
  });

  it("opens the Inbox on Lumi's question by its ask: id", async () => {
    expect(await tapTarget(tap({ kind: "ask", item: "ask:t1" }), issues, known([]))).toEqual({ view: "inbox", openId: "ask:t1" });
  });

  it("opens a Done task the list holds without asking the server", async () => {
    const lookup = known([]);
    const listed = [...issues, task(2, "done")];
    expect(await tapTarget(tap({ kind: "done", item: "t2" }), listed, lookup)).toEqual({ view: "issue", id: "t2" });
    expect(lookup).not.toHaveBeenCalled();
  });

  it("opens a Done task the list leaves out when the server has it", async () => {
    const lookup = known(["t2"]);
    expect(await tapTarget(tap({ kind: "done", item: "t2" }), issues, lookup)).toEqual({ view: "issue", id: "t2" });
    expect(lookup).toHaveBeenCalledWith("t2");
  });

  it("opens the Inbox for a Done task the server does not know", async () => {
    expect(await tapTarget(tap({ kind: "done", item: "t9" }), issues, known([]))).toEqual({ view: "inbox", openId: null });
  });

  it("ignores a tap without a string kind and item", async () => {
    const lookup = known(["t1"]);
    expect(await tapTarget(tap(), issues, lookup)).toBeNull();
    expect(await tapTarget(tap({ kind: "done" }), issues, lookup)).toBeNull();
    expect(await tapTarget(tap({ item: "t1" }), issues, lookup)).toBeNull();
    expect(await tapTarget({ id: 1, data: { kind: 3, item: "t1" } } as never, issues, lookup)).toBeNull();
    expect(lookup).not.toHaveBeenCalled();
  });
});
