// @vitest-environment node
/**
 * The app on an iPad, measured in WebKit under the mobile shell at 820x1180
 * (portrait, sidebar folded) and 1180x820 (landscape, sidebar open): the
 * sidebar's widths and rows, Inbox's list and detail before and after the
 * detail is closed, New task as a tall centred sheet, and every sidebar screen
 * held inside the stage with no sideways scroll.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { SCREEN_INFO, TABLET_RAIL } from "../devices";
import { canMeasure } from "./driver";
import type { Box } from "./inPage";
import { expectNear, missingFixtures, openApp, press, read, showRail, type MeasuredApp } from "./page";

const SIZES = [
  { w: 820, h: 1180, rail: 76, list: 340 },
  { w: 1180, h: 820, rail: 224, list: 360 },
];

describe.skipIf(!canMeasure).each(SIZES)("the iPad at $w x $h, laid out in WebKit", ({ w, h, rail, list }) => {
  let app: MeasuredApp;
  const page = () => app.page;
  const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);
  const boxes = (selector: string) => read<Box[]>(page(), "boxes", selector);

  beforeAll(async () => {
    app = await openApp(w, h, "mobile");
  }, 90_000);

  afterAll(async () => {
    await app?.close();
  });

  it(`draws the sidebar ${rail} wide, with rows 44 tall`, async () => {
    expectNear((await box(".tablet-rail"))?.width, rail, ".tablet-rail width");
    const rows = await boxes(".tablet-rail-row");
    expect(rows.length).toBe(TABLET_RAIL.main.length + TABLET_RAIL.workspace.length);
    for (const [index, row] of rows.entries()) expectNear(row.height, 44, `.tablet-rail-row ${index} height`);
  });

  it(`gives Inbox a ${list} list and a detail to the right edge, and the list the width once the detail closes`, async () => {
    await showRail(page(), SCREEN_INFO.inbox.label);
    if (!(await box(".split-pane-detail .detail-pane-close"))) await press(page(), ".inbox-item");
    expectNear((await box(".split-pane-list"))?.width, list, ".split-pane-list width");
    expectNear((await box(".split-pane-detail"))?.right, w, ".split-pane-detail right");
    await press(page(), ".detail-pane-close");
    expect(await box(".split-pane.nodetail"), ".split-pane.nodetail").not.toBeNull();
    expectNear((await box(".split-pane-list"))?.right, w, ".split-pane-list right after close");
  });

  it("opens New task as a tall sheet in the middle: 720 wide, 92% of the screen tall, 4% from the top", async () => {
    await showRail(page(), SCREEN_INFO.tasks.label);
    await press(page(), ".tasks-screen button.primary", "New task");
    const sheet = await box("dialog.new-task-dialog");
    expect(sheet, "dialog.new-task-dialog").not.toBeNull();
    expectNear(sheet!.width, Math.min(720, 0.94 * w), "New task width");
    expectNear(sheet!.height, 0.92 * h, "New task height");
    expectNear(sheet!.top, 0.04 * h, "New task top");
    expectNear(sheet!.left, w - sheet!.right, "New task left margin against its right margin");
    await press(page(), "dialog.new-task-dialog button", "Cancel");
    expect(await box("dialog.new-task-dialog"), "New task after Cancel").toBeNull();
  });

  for (const name of [...TABLET_RAIL.main, ...TABLET_RAIL.workspace]) {
    const label = SCREEN_INFO[name].label;
    it(`keeps ${label} inside the stage, with no sideways scroll`, async () => {
      await showRail(page(), label);
      expect(await read<string[]>(page(), "outside", w)).toEqual([]);
      const scroll = await read<{ scrollWidth: number; scrollX: number }>(page(), "page");
      // The harness's 1.042 pixel ratio makes the frame 1180.4 wide at 1180, so a page that fits reports 1181.
      expect(scroll.scrollWidth, `${label} page scrollWidth`).toBeLessThanOrEqual(w + 1);
      expect(scroll.scrollX, `${label} page scrollX`).toBe(0);
      const stage = await box(".stage");
      expectNear(stage?.left, rail, `${label} .stage left`);
      expectNear(stage?.right, w, `${label} .stage right`);
    });
  }

  it("asked for nothing the fixtures do not answer", async () => {
    expect(await missingFixtures(page())).toEqual([]);
  });
});
