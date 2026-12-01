import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commandForKey, GO_VIEWS, hasShell, syncThemeMenu, themeMenuEntries } from "./menu";
import { THEMES } from "./theme";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

function key(key: string, mods: { meta?: boolean; ctrl?: boolean; alt?: boolean; shift?: boolean } = {}) {
  return new KeyboardEvent("keydown", {
    key,
    metaKey: mods.meta ?? false,
    ctrlKey: mods.ctrl ?? false,
    altKey: mods.alt ?? false,
    shiftKey: mods.shift ?? false,
  });
}

/** Lets a swallowed promise rejection settle before the test ends. */
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
  localStorage.clear();
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("GO_VIEWS", () => {
  it("lists the ⌘1–⌘9 destinations in menu order", () => {
    expect([...GO_VIEWS]).toEqual([
      "inbox",
      "tasks",
      "projects",
      "milestones",
      "artifacts",
      "agents",
      "cost",
      "prs",
      "activity",
    ]);
  });
});

describe("commandForKey", () => {
  it("maps the app and View shortcuts", () => {
    expect(commandForKey(key(",", { meta: true }))).toBe("settings");
    expect(commandForKey(key("k", { meta: true }))).toBe("view.search");
    expect(commandForKey(key("n", { meta: true }))).toBe("new.task");
    expect(commandForKey(key("j", { meta: true }))).toBe("view.lumi");
    expect(commandForKey(key("s", { meta: true, alt: true }))).toBe("view.sidebar");
  });

  it("treats Ctrl like ⌘", () => {
    expect(commandForKey(key("k", { ctrl: true }))).toBe("view.search");
    expect(commandForKey(key("3", { ctrl: true }))).toBe("go.projects");
  });

  it("compares letters case-insensitively", () => {
    expect(commandForKey(key("K", { meta: true }))).toBe("view.search");
    expect(commandForKey(key("S", { meta: true, alt: true }))).toBe("view.sidebar");
  });

  it("maps ⌘1…⌘9 to Inbox, Tasks, Projects, Milestones, Artifacts, Agents, Cost, PRs, Activity", () => {
    const got = ["1", "2", "3", "4", "5", "6", "7", "8", "9"].map((digit) => commandForKey(key(digit, { meta: true })));
    expect(got).toEqual([
      "go.inbox",
      "go.tasks",
      "go.projects",
      "go.milestones",
      "go.artifacts",
      "go.agents",
      "go.cost",
      "go.prs",
      "go.activity",
    ]);
  });

  it("returns null for keys the menu does not own", () => {
    expect(commandForKey(key("0", { meta: true }))).toBeNull();
    expect(commandForKey(key("n", { meta: true, shift: true }))).toBeNull();
    expect(commandForKey(key("1", { meta: true, alt: true }))).toBeNull();
    expect(commandForKey(key("1"))).toBeNull();
    expect(commandForKey(key("k"))).toBeNull();
    expect(commandForKey(key("s", { meta: true, alt: true, shift: true }))).toBeNull();
    expect(commandForKey(key("s", { meta: true }))).toBeNull();
    expect(commandForKey(key("x", { meta: true }))).toBeNull();
  });
});

describe("themeMenuEntries", () => {
  it("has one entry per theme, in order, with the menu labels", () => {
    const entries = themeMenuEntries();
    expect(entries.map((entry) => entry.id)).toEqual(THEMES.map((theme) => theme.id));
    expect(entries.map((entry) => entry.group)).toEqual(THEMES.map((theme) => theme.group));
    expect(entries.map((entry) => entry.label)).toEqual([
      "Default Light",
      "Default Dark",
      "Match System",
      "Rosé Pine Dawn",
      "Rosé Pine",
      "Rosé Pine Moon",
      "Catppuccin Latte",
      "Catppuccin Frappé",
      "Catppuccin Macchiato",
      "Catppuccin Mocha",
    ]);
  });
});

describe("hasShell", () => {
  it("is false in a browser tab and true under the desktop shell", () => {
    expect(hasShell()).toBe(false);
    shellWindow.__TAURI_INTERNALS__ = { invoke: vi.fn() };
    expect(hasShell()).toBe(true);
  });
});

describe("syncThemeMenu", () => {
  it("does not throw without a shell", async () => {
    expect(() => syncThemeMenu()).not.toThrow();
    await tick();
  });

  it("swallows a failing shell call", async () => {
    shellWindow.__TAURI_INTERNALS__ = { invoke: vi.fn().mockRejectedValue(new Error("no such command")) };
    expect(() => syncThemeMenu()).not.toThrow();
    await tick();
  });

  it("sends every theme and the saved one to the shell", async () => {
    localStorage.setItem("hh-palette", "rose-moon");
    const invoke = vi.fn().mockResolvedValue(null);
    shellWindow.__TAURI_INTERNALS__ = { invoke };
    syncThemeMenu();
    await tick();
    const call = invoke.mock.calls.find(([command]) => command === "set_theme_menu");
    expect(call).toBeTruthy();
    expect(call?.[1]).toEqual({ themes: themeMenuEntries(), current: "rose-moon" });
  });
});
