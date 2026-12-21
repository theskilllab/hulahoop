/**
 * The detail pane store (iPad plan D9, P2): a screen's detail can be closed
 * only on a tablet, the closed screens are remembered across mounts until the
 * app restarts, and every hook on the same screen sees a change.
 */
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { resetDetailPanes, useDetailPane } from "./detailPane";
import { atPhoneWidth } from "./test/device";
import { atTablet, leaveTablet } from "./test/tablet";

afterEach(() => leaveTablet());

describe("useDetailPane", () => {
  it("is closable on a tablet only", async () => {
    expect(renderHook(() => useDetailPane("inbox")).result.current.closable).toBe(false);
    atPhoneWidth();
    expect(renderHook(() => useDetailPane("inbox")).result.current.closable).toBe(false);
    await atTablet();
    expect(renderHook(() => useDetailPane("inbox")).result.current.closable).toBe(true);
  });

  it("starts open, closes and shows again on a tablet", async () => {
    await atTablet();
    const { result } = renderHook(() => useDetailPane("inbox"));
    expect(result.current.open).toBe(true);
    act(() => result.current.close());
    expect(result.current.open).toBe(false);
    act(() => result.current.show());
    expect(result.current.open).toBe(true);
  });

  it("is always open where it cannot close, even after close()", () => {
    const { result } = renderHook(() => useDetailPane("prs"));
    act(() => result.current.close());
    expect(result.current.closable).toBe(false);
    expect(result.current.open).toBe(true);
  });

  it("is shared by every hook on the same screen and by the next mount", async () => {
    await atTablet();
    const first = renderHook(() => useDetailPane("inbox"));
    const second = renderHook(() => useDetailPane("inbox"));
    act(() => first.result.current.close());
    expect(second.result.current.open).toBe(false);
    first.unmount();
    second.unmount();
    expect(renderHook(() => useDetailPane("inbox")).result.current.open).toBe(false);
  });

  it("keeps each screen apart", async () => {
    await atTablet();
    const inbox = renderHook(() => useDetailPane("inbox"));
    const prs = renderHook(() => useDetailPane("prs"));
    act(() => inbox.result.current.close());
    expect(inbox.result.current.open).toBe(false);
    expect(prs.result.current.open).toBe(true);
  });

  it("gives stable close and show for a screen", async () => {
    await atTablet();
    const { result, rerender } = renderHook(() => useDetailPane("inbox"));
    const { close, show } = result.current;
    rerender();
    expect(result.current.close).toBe(close);
    expect(result.current.show).toBe(show);
  });

  it("opens every pane again on resetDetailPanes()", async () => {
    await atTablet();
    const { result } = renderHook(() => useDetailPane("inbox"));
    act(() => result.current.close());
    act(() => resetDetailPanes());
    expect(result.current.open).toBe(true);
  });
});
