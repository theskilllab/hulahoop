// @vitest-environment node
/**
 * The measuring check: the app laid out by WebKit at an iPhone's size, with its
 * safe areas, and each tab screen and Lumi measured. Stylesheet tests passed
 * while the phone did not fit; this one reads the boxes the browser drew.
 *
 * F1 the page never scrolls; F2 nothing is past the sides; F3 the tab bar and
 * Lumi button float at the bottom; F4 nothing but the safe area is above the
 * title; F5 the last row scrolls clear of the tab bar; F6 one scroller.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import {
  expectNear,
  H,
  missingFixtures,
  openApp,
  openLumi,
  press,
  read,
  SAFE_BOTTOM,
  SAFE_TOP,
  showTab,
  W,
  type MeasuredApp,
} from "./page";

/** A tab screen: its tab, its title, and the element its scrollers must sit in when it has several. */
interface TabScreen {
  name: string;
  tab: string;
  title: string;
  titleSelector: string;
  list?: boolean;
  columns?: string;
}

const SCREENS: TabScreen[] = [
  { name: "Inbox", tab: "Inbox", title: "Inbox", titleSelector: ".page-head h1" },
  { name: "Tasks, board", tab: "Tasks", title: "Tasks", titleSelector: ".page-head h1", columns: ".task-board" },
  { name: "Tasks, list", tab: "Tasks", title: "Tasks", titleSelector: ".page-head h1", list: true },
  { name: "Pull requests", tab: "Pull requests", title: "Pull requests", titleSelector: ".page-head h1" },
  { name: "Cost", tab: "Cost control", title: "Cost control", titleSelector: ".page-head h1" },
];
// Settings is last: on today's code it is a modal that a tab does not close.
const SETTINGS: TabScreen = { name: "Settings", tab: "Settings", title: "Settings", titleSelector: "#settings-title" };

const TAB_BOTTOM = H - SAFE_BOTTOM - 16;

let app: MeasuredApp;
const page = () => app.page;

async function floatingBar(): Promise<{ bar: Box | null; lumi: Box | null; position: string | null }> {
  return {
    bar: await read<Box | null>(page(), "box", ".tab-bar"),
    lumi: await read<Box | null>(page(), "box", ".as-pill"),
    position: await read<string | null>(page(), "style", ".tab-bar", "position"),
  };
}

function expectFloating({ bar, lumi, position }: Awaited<ReturnType<typeof floatingBar>>) {
  expect(position).toBe("fixed");
  expect(bar).not.toBeNull();
  expect(lumi).not.toBeNull();
  expectNear(bar!.left, 16, "tab bar left");
  expectNear(bar!.bottom, TAB_BOTTOM, "tab bar bottom");
  expectNear(bar!.height, 52, "tab bar height");
  expectNear(lumi!.right, W - 16, "Lumi button right");
  expectNear(lumi!.bottom, TAB_BOTTOM, "Lumi button bottom");
  expectNear(lumi!.width, 52, "Lumi button width");
  expectNear(lumi!.height, 52, "Lumi button height");
  expect(bar!.right).toBeLessThanOrEqual(lumi!.left);
}

/** F1 and F2, which hold for every screen Lumi included. */
function itFits() {
  it("F1: the page is no larger than the screen and does not scroll", async () => {
    expect(await missingFixtures(page())).toEqual([]);
    const reading = await read<{ scrollWidth: number; scrollHeight: number; scrollX: number; scrollY: number }>(page(), "page");
    expect(reading.scrollWidth).toBeLessThanOrEqual(W);
    expect(reading.scrollHeight).toBeLessThanOrEqual(H);
    expect({ x: reading.scrollX, y: reading.scrollY }).toEqual({ x: 0, y: 0 });
  });

  it("F2: nothing is past the left or right edge outside a sideways row", async () => {
    expect(await read<string[]>(page(), "outside", W)).toEqual([]);
  });
}

function itMeasuresTabScreen(screen: TabScreen) {
  itFits();

  it("F3: the tab bar and the Lumi button float at the bottom, before and after scrolling", async () => {
    expectFloating(await floatingBar());
    await read(page(), "scrollToEnd");
    expectFloating(await floatingBar());
  });

  it("F4: the title starts below the safe area, and nothing with text is under the status bar", async () => {
    const title = await read<Box | null>(page(), "box", screen.titleSelector);
    expect(title).not.toBeNull();
    expect(title!.top).toBeGreaterThanOrEqual(SAFE_TOP);
    expect(title!.top).toBeLessThanOrEqual(SAFE_TOP + 16);
    expect(await read<string[]>(page(), "textAt", W / 2, SAFE_TOP / 2)).toEqual([]);
  });

  it("F5: at the end of its scroller, the last row is clear of the tab bar", async () => {
    await read(page(), "scrollToEnd");
    const bar = await read<Box | null>(page(), "box", ".tab-bar");
    const ends = await read<{ name: string; bottom: number }[]>(page(), "contentEnds");
    expect(ends.length).toBeGreaterThan(0);
    for (const end of ends) expect(end.bottom, end.name).toBeLessThanOrEqual(bar!.top);
  });

  it(screen.columns ? "F6: only the board's columns scroll" : "F6: exactly one element scrolls", async () => {
    const scrollers = await read<{ name: string; inside: boolean }[]>(page(), "scrollers", screen.columns ?? "");
    if (screen.columns) {
      expect(scrollers.length).toBeGreaterThan(0);
      expect(scrollers.filter((scroller) => !scroller.inside).map((scroller) => scroller.name)).toEqual([]);
    } else {
      expect(scrollers.map((scroller) => scroller.name)).toHaveLength(1);
    }
  });
}

describe.skipIf(!canMeasure)("the iPhone frame, laid out in WebKit at 390 by 844", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  for (const screen of SCREENS) {
    describe(screen.name, () => {
      beforeAll(async () => {
        await showTab(page(), screen.tab, screen.title);
        if (screen.list) await press(page(), ".seg button", "List");
      });
      itMeasuresTabScreen(screen);
    });
  }

  describe("Lumi", () => {
    beforeAll(async () => {
      await showTab(page(), "Inbox", "Inbox");
      await openLumi(page());
    });

    itFits();

    it("F4: its header starts below the safe area, and nothing with text is under the status bar", async () => {
      const header = await read<Box | null>(page(), "box", ".as-h");
      expect(header!.top).toBeGreaterThanOrEqual(SAFE_TOP);
      expect(header!.top).toBeLessThanOrEqual(SAFE_TOP + 16);
      expect(await read<string[]>(page(), "textAt", W / 2, SAFE_TOP / 2)).toEqual([]);
    });

    it("has no tab bar and no Lumi button", async () => {
      expect(await read<Box | null>(page(), "box", ".tab-bar")).toBeNull();
      expect(await read<Box | null>(page(), "box", ".as-pill")).toBeNull();
    });

    it("keeps the message box 12 above the bottom safe area", async () => {
      const box = await read<Box | null>(page(), "box", ".as-in textarea");
      expectNear(box!.bottom, H - SAFE_BOTTOM - 12, "message box bottom");
    });

    it("scrolls only the conversation", async () => {
      // The screen Lumi was opened from is still under it, and keeps its own list.
      const scrollers = await read<{ name: string; inside: boolean }[]>(page(), "scrollers", ".as-panel");
      const inLumi = scrollers.filter((scroller) => scroller.inside);
      expect(inLumi.map((scroller) => scroller.name.split(" ")[0])).toEqual(["div.as-body"]);
    });

    it("with the keyboard up, keeps the message box above it and the page still", async () => {
      await page().run(
        "document.documentElement.style.setProperty('--keyboard-h', '300px'); document.documentElement.dataset.keyboard = '';",
      );
      try {
        const box = await read<Box | null>(page(), "box", ".as-in textarea");
        expect(box!.bottom).toBeLessThanOrEqual(H - 300);
        const reading = await read<{ scrollWidth: number; scrollHeight: number; scrollX: number; scrollY: number }>(page(), "page");
        expect(reading.scrollHeight).toBeLessThanOrEqual(H);
        expect({ x: reading.scrollX, y: reading.scrollY }).toEqual({ x: 0, y: 0 });
      } finally {
        await page().run(
          "document.documentElement.style.removeProperty('--keyboard-h'); delete document.documentElement.dataset.keyboard;",
        );
      }
    });

    afterAll(async () => {
      await press(page(), ".as-back");
    });
  });

  describe(SETTINGS.name, () => {
    beforeAll(async () => {
      await showTab(page(), SETTINGS.tab, SETTINGS.title);
    });
    itMeasuresTabScreen(SETTINGS);
  });
});
