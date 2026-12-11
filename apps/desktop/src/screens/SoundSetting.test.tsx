/**
 * The one setting for the sounds, in Personal settings: on unless this device
 * stored "off", kept across a restart, and ticking it plays the Inbox sound
 * once so the person hears what they switched on.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SOUNDS_KEY } from "../sounds";
import SoundSetting from "./SoundSetting";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

let bridge: Bridge;
const played = () => bridge.invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => args);
const box = () => screen.getByRole("checkbox", { name: "Play sounds" }) as HTMLInputElement;

beforeEach(() => {
  localStorage.clear();
  bridge = { invoke: vi.fn().mockResolvedValue(null) };
  shellWindow.__TAURI_INTERNALS__ = bridge;
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("Play sounds (Done when 3, 5)", () => {
  it("is ticked when nothing is stored", () => {
    render(<SoundSetting />);
    expect(box().checked).toBe(true);
  });

  it("starts from what this device stored, as after a restart", () => {
    localStorage.setItem(SOUNDS_KEY, "off");
    const { unmount } = render(<SoundSetting />);
    expect(box().checked).toBe(false);
    unmount();
    localStorage.setItem(SOUNDS_KEY, "on");
    render(<SoundSetting />);
    expect(box().checked).toBe(true);
  });

  it("unticked, stores off and plays nothing", async () => {
    render(<SoundSetting />);
    await userEvent.click(box());
    expect(box().checked).toBe(false);
    expect(localStorage.getItem(SOUNDS_KEY)).toBe("off");
    expect(played()).toEqual([]);
  });

  it("ticked, stores on and plays the Inbox sound once", async () => {
    localStorage.setItem(SOUNDS_KEY, "off");
    render(<SoundSetting />);
    await userEvent.click(box());
    expect(box().checked).toBe(true);
    expect(localStorage.getItem(SOUNDS_KEY)).toBe("on");
    expect(played()).toEqual([{ sound: "inbox" }]);
  });

  it("survives a restart after being switched off", async () => {
    const { unmount } = render(<SoundSetting />);
    await userEvent.click(box());
    unmount();
    render(<SoundSetting />);
    expect(box().checked).toBe(false);
  });
});

describe("the block (task items 7, 8)", () => {
  it("explains itself in one line and has no Try buttons", () => {
    const { container } = render(<SoundSetting />);
    expect(screen.getByText("We notify you when tasks reach your Inbox or when they are done.")).toBeTruthy();
    expect(within(container).queryAllByRole("button")).toEqual([]);
  });
});
