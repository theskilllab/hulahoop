// @vitest-environment node
/**
 * The phone's controls as the mobile prototype draws them, measured in WebKit:
 * a filter pill 32 tall and a segmented control 36 tall, each still a 44pt tap
 * (C1, C2); the Tasks toolbar's two rows (C3); the sub-task marker's 16px box
 * with a larger tap area (C4).
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { expectNear, openApp, press, read, showTab, W, type MeasuredApp } from "./page";

let app: MeasuredApp;
const page = () => app.page;
const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);
const hits = (selector: string, x: number, y: number, text = "") => read<boolean>(page(), "hits", selector, x, y, text);
const centre = (found: Box) => (found.top + found.bottom) / 2;

/** The drawn box is `height`; points `reach` beyond it, above and below, still press it. */
async function expectTapArea(selector: string, height: number, reach: number, text = "") {
  const found = await box(selector, text);
  expect(found, `${selector} "${text}"`).not.toBeNull();
  expectNear(found!.height, height, `${selector} height`);
  const x = (found!.left + found!.right) / 2;
  expect(await hits(selector, x, found!.top - reach, text), `${reach}px above ${selector}`).toBe(true);
  expect(await hits(selector, x, found!.bottom + reach, text), `${reach}px below ${selector}`).toBe(true);
}

describe.skipIf(!canMeasure)("the phone's controls, laid out in WebKit", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
    await showTab(page(), "Tasks", "Tasks");
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  describe("Tasks, board", () => {
    it("C1: a filter pill is drawn 32 tall with no border, and a 44pt tap", async () => {
      expect(await read<string | null>(page(), "style", ".fpill", "border-top-width")).toBe("0px");
      await expectTapArea(".fpill", 32, 5);
    });

    it("C2: the segmented control is drawn 36 tall with no border, and its buttons a 44pt tap", async () => {
      const seg = await box(".task-tools .seg");
      expect(seg).not.toBeNull();
      expectNear(seg!.height, 36, "segmented control height");
      expect(await read<string | null>(page(), "style", ".task-tools .seg", "border-top-width")).toBe("0px");
      const button = await box(".task-tools .seg button");
      const x = (button!.left + button!.right) / 2;
      expect(await hits(".task-tools .seg button", x, button!.top - 5), "5px above a segment").toBe(true);
      expect(await hits(".task-tools .seg button", x, button!.bottom + 5), "5px below a segment").toBe(true);
    });

    it("C3: row 1 holds Board | List, Filters and New task on one line, New task at the right margin", async () => {
      const seg = await box(".task-tools .seg");
      const filters = await box(".task-tools .fpill", "Filters");
      const add = await box(".task-tools .fpill", "New task");
      expect(filters, "a Filters pill").not.toBeNull();
      expect(add, "a New task pill").not.toBeNull();
      expectNear(centre(filters!), centre(seg!), "Filters on the control's line");
      expectNear(centre(add!), centre(seg!), "New task on the control's line");
      expectNear(add!.right, W - 16, "New task's right edge");
    });

    it("C3: row 2 is one line of pills starting at the 16pt margin", async () => {
      const pills = await read<Box[]>(page(), "boxes", ".task-tools .fpill-row .fpill");
      expect(pills.length).toBeGreaterThan(0);
      expectNear(pills[0].left, 16, "first pill's left");
      for (const pill of pills) expectNear(pill.top, pills[0].top, "a pill's top");
    });

    it("C4: the sub-task marker is drawn 16 tall and still pressed 9px above it", async () => {
      await expectTapArea(".submark", 16, 9);
    });
  });

  describe("Tasks, list", () => {
    beforeAll(async () => {
      await press(page(), ".seg button", "List");
    });

    it("C3: row 2 holds the status pills with counts, Active pressed, and scrolls sideways", async () => {
      const names = await read<string[]>(page(), "names", ".task-tools .fpill-row .fpill");
      expect(names.length).toBeGreaterThan(2);
      expect(names.some((name) => name.startsWith("Active"))).toBe(true);
      expect(await read<string | null>(page(), "style", ".task-tools .fpill-row .fpill .fpill-n", "opacity")).not.toBeNull();
      expect(await box(".task-tools .fpill-row .fpill[aria-pressed='true']", "Active")).not.toBeNull();
      const row = await read<{ overflowX: string; scrollWidth: number; clientWidth: number } | null>(
        page(),
        "sideways",
        ".task-tools .fpill-row",
      );
      expect(row?.overflowX).toBe("auto");
      expect(row!.scrollWidth).toBeGreaterThan(row!.clientWidth);
    });
  });
});
