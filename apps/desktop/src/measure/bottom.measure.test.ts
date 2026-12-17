// @vitest-environment node
/**
 * The iPhone's bottom edge, measured in WebKit at 390 by 844 with a 34pt home
 * indicator: the tab bar and Lumi button 28pt from the edge (B1); the banner
 * a one-line strip in the gap under the bar, the bar not moving (B2, B3); the keyboard hiding all
 * three (B4); the board's columns under the bar (B5); every tab's scroller to
 * the edge (B6); the project pill capped at 140 (B7); Back where a finger
 * finds it after a long detail is scrolled (B8).
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { expectNear, H, openApp, press, read, SAFE_TOP, showTab, stage, waitFor, type MeasuredApp } from "./page";

/** The gap under the bar, matching TestFlight's search bar on the same iPhone. */
const BAR_GAP = 28;
/** The bar's bottom with no banner: 28 above the screen's edge, the safe area under it. */
const BAR_BOTTOM = H - BAR_GAP;
/** The banner fills the gap under the bar, so the two meet and never overlap. */
const BANNER_H = BAR_GAP;
const BANNER_TOP = H - BANNER_H;
/** The screen's width. */
const W = 390;

/** The chosen value in the project picker's pill. */
const PROJECT_VALUE = '.sel-pill[aria-label="Project"] .sel-value';

let app: MeasuredApp;
const page = () => app.page;
const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);

/** A banner state, raised through the app's own stores. */
interface Raised {
  name: string;
  raise: () => Promise<void>;
}

const BANNERS: Raised[] = [
  { name: "down", raise: () => stage(page(), "connection", "down") },
  { name: "refused", raise: () => stage(page(), "connection", "refused") },
  {
    name: "older",
    raise: async () => {
      await stage(page(), "connection", "ok");
      await stage(page(), "outdated", ["Inbox", "Tasks"]);
    },
  },
];

/** Raises the banner and waits for it; raised again before each reading, since a good request lowers the flag. */
async function showBanner(state: Raised): Promise<void> {
  await state.raise();
  await waitFor(page(), "return !!document.querySelector('.conn-banner')");
}

async function clearBanner(): Promise<void> {
  await stage(page(), "connection", "ok");
  await stage(page(), "clear");
  await waitFor(page(), "return !document.querySelector('.conn-banner')");
}

async function expectBarBottom(bottom: number): Promise<void> {
  expectNear((await box(".tab-bar"))?.bottom, bottom, "tab bar bottom");
  expectNear((await box(".as-pill"))?.bottom, bottom, "Lumi button bottom");
}

/** At the end of every scroller, the last row is at or above the bar's top. */
async function expectEndsClearOfBar(what: string): Promise<void> {
  await read(page(), "scrollToEnd");
  const bar = await box(".tab-bar");
  expect(bar, "the tab bar").not.toBeNull();
  const ends = await read<{ name: string; bottom: number }[]>(page(), "contentEnds");
  expect(ends.length, `${what}: something scrolls`).toBeGreaterThan(0);
  for (const end of ends) expect(end.bottom, `${what}: ${end.name}, bar top ${bar!.top}`).toBeLessThanOrEqual(bar!.top + 0.5);
}

/** The tabs a person moves between; Settings last, since today a tab does not close it. */
const TABS = [
  { name: "Inbox", tab: "Inbox", title: "Inbox" },
  { name: "Tasks, list", tab: "Tasks", title: "Tasks", list: true },
  { name: "Pull requests", tab: "Pull requests", title: "Pull requests" },
  { name: "Cost", tab: "Cost control", title: "Cost control" },
  { name: "Settings", tab: "Settings", title: "Settings" },
];

async function openTab(tab: (typeof TABS)[number]): Promise<void> {
  await showTab(page(), tab.tab, tab.title);
  if (tab.list) await press(page(), ".seg button", "List");
}

async function showBoard(): Promise<void> {
  await showTab(page(), "Tasks", "Tasks");
  await press(page(), ".seg button", "Board");
}

/** B5: each column reaches the bottom edge, and its last card scrolls clear of the bar. */
async function expectBoardUnderBar(what: string): Promise<void> {
  const columns = await read<Box[]>(page(), "boxes", ".task-col");
  expect(columns.length).toBeGreaterThan(0);
  for (const column of columns) expect(column.bottom, `${what}: a column's bottom`).toBeGreaterThanOrEqual(H - 0.5);
  await expectEndsClearOfBar(what);
  const cards = await read<Box[]>(page(), "boxes", ".task-col-body .task-card");
  const bar = await box(".tab-bar");
  console.info(`B5 ${what}: columns end at ${columns.map((c) => c.bottom).join(", ")}; bar top ${bar?.top}; lowest card ${Math.max(...cards.map((c) => c.bottom))}`);
}

/** B8: Back is on the screen below the safe top, and a tap at its centre reaches it. */
async function expectBackReachable(selector: string, what: string): Promise<void> {
  const scrollers = await read<{ name: string; inside: boolean }[]>(page(), "scrollers", ".split-pane-detail.pushed, .prdetail");
  expect(scrollers.filter((scroller) => scroller.inside).length, `${what}: the detail is long enough to scroll`).toBeGreaterThan(0);
  await read(page(), "scrollToEnd");
  const back = await box(selector);
  expect(back, `${what}: ${selector}`).not.toBeNull();
  expect(back!.top, `${what}: Back's top`).toBeGreaterThanOrEqual(SAFE_TOP);
  expect(back!.bottom, `${what}: Back's bottom`).toBeLessThanOrEqual(H);
  const x = (back!.left + back!.right) / 2;
  const y = (back!.top + back!.bottom) / 2;
  expect(await read<boolean>(page(), "hits", selector, x, y), `${what}: a tap on Back's centre reaches it`).toBe(true);
  console.info(`B8 ${what}: Back at ${back!.top}–${back!.bottom}`);
}

describe.skipIf(!canMeasure)("the iPhone's bottom edge, laid out in WebKit at 390 by 844", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
    await showTab(page(), "Inbox", "Inbox");
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  it("B1: with no banner the tab bar and the Lumi button end 28 above the bottom edge", async () => {
    expect(await box(".conn-banner")).toBeNull();
    await expectBarBottom(BAR_BOTTOM);
  });

  describe.each(BANNERS)("B2, B3: with the banner for $name", (state) => {
    beforeAll(async () => {
      await showTab(page(), "Inbox", "Inbox");
      await showBanner(state);
    });
    afterAll(async () => {
      await clearBanner();
    });

    it("B2: the banner is one line in the strip under the bar, the bar and the Lumi button where they were", async () => {
      await showBanner(state);
      const banner = await box(".conn-banner");
      expect(banner, "the banner").not.toBeNull();
      expectNear(banner?.top, BANNER_TOP, "banner top");
      expectNear(banner?.bottom, H, "banner bottom");
      await expectBarBottom(BAR_BOTTOM);
      const bar = await box(".tab-bar");
      const pill = await box(".as-pill");
      expect(banner!.top, "banner top against the tab bar's bottom").toBeGreaterThanOrEqual(bar!.bottom - 0.5);
      expect(banner!.top, "banner top against the Lumi button's bottom").toBeGreaterThanOrEqual(pill!.bottom - 0.5);
      const button = await box(".conn-banner-line");
      expect(button, "the banner's line button").not.toBeNull();
      expect(button!.top, "the line button's top").toBeGreaterThanOrEqual(BANNER_TOP - 0.5);
      expect(button!.bottom, "the line button's bottom").toBeLessThanOrEqual(H + 0.5);
      const text = await box(".conn-banner-line span");
      expect(text, "the banner's line").not.toBeNull();
      expect(text!.height, "the line's height").toBeLessThanOrEqual(20);
      expect(text!.top, "the line's top").toBeGreaterThanOrEqual(banner!.top);
      expect(text!.bottom, "the line's bottom").toBeLessThanOrEqual(banner!.bottom);
      expect(text!.left, "the line's left").toBeGreaterThanOrEqual(0);
      expect(text!.right, "the line's right").toBeLessThanOrEqual(W);
      const middle = (text!.top + text!.bottom) / 2;
      expect(Math.abs(middle - (banner!.top + banner!.bottom) / 2), "the line is centred in the strip").toBeLessThanOrEqual(1.5);
      const sideways = await read<{ scrollWidth: number; clientWidth: number } | null>(page(), "sideways", ".conn-banner-line span");
      expect(sideways, "the line's scroll widths").not.toBeNull();
      expect(sideways!.scrollWidth, "the line is not cut").toBeLessThanOrEqual(sideways!.clientWidth);
      console.info(`B2 ${state.name}: banner ${banner!.top}–${banner!.bottom}, line ${text!.top}–${text!.bottom}, bar bottom ${bar?.bottom}, Lumi button bottom ${pill?.bottom}`);
    });

    it("B3: at the end of each tab's scroller the last row is above the bar", async () => {
      for (const tab of TABS) {
        await openTab(tab);
        await showBanner(state);
        await expectEndsClearOfBar(`${tab.name}, banner ${state.name}`);
      }
    });
  });

  it("B2b: the tab bar and the Lumi button do not move when the banner shows or goes", async () => {
    await showTab(page(), "Inbox", "Inbox");
    const before = { bar: await box(".tab-bar"), pill: await box(".as-pill") };
    expect(await box(".conn-banner"), "no banner to begin with").toBeNull();
    await showBanner(BANNERS[0]);
    const during = { bar: await box(".tab-bar"), pill: await box(".as-pill") };
    await clearBanner();
    const after = { bar: await box(".tab-bar"), pill: await box(".as-pill") };
    for (const [name, reading] of [["with the banner", during], ["after the banner", after]] as const) {
      for (const part of ["bar", "pill"] as const) {
        expect(reading[part], `${part} ${name}`).not.toBeNull();
        expectNear(reading[part]?.top, before[part]!.top, `${part} top ${name}`);
        expectNear(reading[part]?.bottom, before[part]!.bottom, `${part} bottom ${name}`);
      }
    }
    console.info(`B2b: bar ${before.bar?.top}–${before.bar?.bottom} / ${during.bar?.top}–${during.bar?.bottom} / ${after.bar?.top}–${after.bar?.bottom}; Lumi button bottom ${before.pill?.bottom} / ${during.pill?.bottom} / ${after.pill?.bottom}`);
  });

  it("B4: with the keyboard up there is no banner, no tab bar and no Lumi button", async () => {
    await showTab(page(), "Inbox", "Inbox");
    await showBanner(BANNERS[0]);
    await page().run("document.documentElement.style.setProperty('--keyboard-h', '300px'); document.documentElement.dataset.keyboard = '';");
    try {
      await showBanner(BANNERS[0]);
      expect(await box(".conn-banner"), "banner").toBeNull();
      expect(await box(".tab-bar"), "tab bar").toBeNull();
      expect(await box(".as-pill"), "Lumi button").toBeNull();
    } finally {
      await page().run("document.documentElement.style.removeProperty('--keyboard-h'); delete document.documentElement.dataset.keyboard;");
      await clearBanner();
    }
  });

  it("B5: the board's columns reach the bottom edge and their last card scrolls clear of the bar", async () => {
    await showBoard();
    await expectBoardUnderBar("no banner");
  });

  it("B5: the same with the banner showing", async () => {
    await showBoard();
    await showBanner(BANNERS[0]);
    try {
      await showBanner(BANNERS[0]);
      await expectBoardUnderBar("banner down");
    } finally {
      await clearBanner();
    }
  });

  it("B7: the project pill holding a long project name is at most 140 wide and cut", async () => {
    await showBoard();
    await press(page(), ".sel-pill", "Project");
    // The picker names a project after its prefix: "LAN · Lantern billing and invoicing".
    await press(page(), '[role="option"]', "LAN · Lantern billing and invoicing");
    if (await box(".sel-pop")) await press(page(), ".sel-scrim");
    const value = await box(PROJECT_VALUE);
    expect(value, "the chosen project in the pill").not.toBeNull();
    expect(await read<string[]>(page(), "names", PROJECT_VALUE)).toEqual([expect.stringContaining("Lantern billing and invoicing")]);
    expect(value!.width).toBeLessThanOrEqual(140.5);
    const sideways = await read<{ scrollWidth: number; clientWidth: number } | null>(page(), "sideways", PROJECT_VALUE);
    expect(sideways!.clientWidth).toBeLessThan(sideways!.scrollWidth);
    console.info(`B7: the pill's value is ${value!.width} wide, its text ${sideways!.scrollWidth}`);
  });

  describe("B8: Back after a long detail is scrolled to its end", () => {
    it("on a long Inbox task", async () => {
      await showTab(page(), "Inbox", "Inbox");
      await press(page(), ".inbox-item:not(.proposal):not(.review)");
      await expectBackReachable(".split-pane-back", "Inbox task");
      await press(page(), ".split-pane-back");
    });

    it("on a pull request opened from an Inbox review entry", async () => {
      await showTab(page(), "Inbox", "Inbox");
      await press(page(), ".inbox-item.review");
      await waitFor(page(), "return !!document.querySelector('.split-pane-detail.pushed .pr-body')");
      await expectBackReachable(".split-pane-back", "Inbox pull request");
      await press(page(), ".split-pane-back");
    });

    it("on a pull request opened on the Pull requests tab", async () => {
      await showTab(page(), "Pull requests", "Pull requests");
      await press(page(), ".prrow");
      await waitFor(page(), "return !!document.querySelector('.prsplit.showdetail .pr-body')");
      await expectBackReachable(".prback", "Pull requests tab");
      await press(page(), ".prback");
    });
  });

  // Settings is last: on today's code it is a modal that a tab does not close.
  describe.each(TABS)("B6: $name", (tab) => {
    it("every vertical scroller reaches the bottom edge", async () => {
      await openTab(tab);
      const scrollers = await read<{ name: string; box: Box }[]>(page(), "scrollerBoxes");
      expect(scrollers.length).toBeGreaterThan(0);
      for (const scroller of scrollers) expect(scroller.box.bottom, scroller.name).toBeGreaterThanOrEqual(H - 1);
      console.info(`B6 ${tab.name}: scrollers end at ${scrollers.map((s) => `${s.name.split(" ")[0]} ${s.box.bottom}`).join(", ")}`);
    });
  });
});
