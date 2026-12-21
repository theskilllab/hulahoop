/**
 * `useOnePane` on a tablet (iPad plan D13): an iPad always shows a pull
 * request's list and detail together, while a narrow Mac window still shows
 * one at a time.
 */
import { renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useOnePane } from "./onePane";
import { atWidth, TABLET_WIDTH } from "./test/device";
import { atTablet, leaveTablet } from "./test/tablet";

afterEach(() => leaveTablet());

describe("useOnePane", () => {
  it("is false on a tablet at 820", async () => {
    await atTablet();
    expect(renderHook(() => useOnePane()).result.current).toBe(false);
  });

  it("stays true for a Mac window as narrow as an iPad", () => {
    atWidth(TABLET_WIDTH);
    expect(renderHook(() => useOnePane()).result.current).toBe(true);
  });
});
