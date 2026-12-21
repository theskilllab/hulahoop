/**
 * useRailFold (iPad plan D4): the sidebar is open from 1000px and folded
 * below; it follows the width until the button is pressed, and then holds
 * the choice for the session, storing nothing.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { atWidth, resetWidth, TABLET_WIDE, TABLET_WIDTH } from "./test/device";

type Fold = { open: boolean; toggle: () => void };
// Read through a glob, so the module's absence fails these tests and not the file.
const foldModule = import.meta.glob<{ useRailFold: () => Fold }>("./railFold.ts", { eager: true })["./railFold.ts"];

function mount() {
  expect(foldModule, "src/railFold.ts").toBeTruthy();
  return renderHook(() => foldModule.useRailFold());
}

beforeEach(() => localStorage.clear());
afterEach(() => resetWidth());

describe("useRailFold", () => {
  it("starts folded below 1000px and open from 1000px", () => {
    act(() => atWidth(TABLET_WIDTH));
    expect(mount().result.current.open).toBe(false);
    act(() => atWidth(999));
    expect(mount().result.current.open).toBe(false);
    act(() => atWidth(1000));
    expect(mount().result.current.open).toBe(true);
    act(() => atWidth(TABLET_WIDE));
    expect(mount().result.current.open).toBe(true);
  });

  it("follows a resize across 1000px until the button is pressed", () => {
    act(() => atWidth(TABLET_WIDTH));
    const { result } = mount();
    act(() => atWidth(TABLET_WIDE));
    expect(result.current.open).toBe(true);
    act(() => atWidth(TABLET_WIDTH));
    expect(result.current.open).toBe(false);
  });

  it("flips on toggle, and then a resize no longer changes it", () => {
    act(() => atWidth(TABLET_WIDTH));
    const { result } = mount();
    act(() => result.current.toggle());
    expect(result.current.open).toBe(true);
    act(() => atWidth(TABLET_WIDE));
    act(() => atWidth(TABLET_WIDTH));
    expect(result.current.open).toBe(true);
    act(() => result.current.toggle());
    expect(result.current.open).toBe(false);
    act(() => atWidth(TABLET_WIDE));
    expect(result.current.open).toBe(false);
  });

  it("stores nothing, so a fresh mount follows the width again", () => {
    act(() => atWidth(TABLET_WIDE));
    const first = mount();
    act(() => first.result.current.toggle());
    expect(first.result.current.open).toBe(false);
    first.unmount();
    expect(localStorage.length).toBe(0);
    expect(mount().result.current.open).toBe(true);
  });
});
