// @vitest-environment node
/**
 * A pull request's detail on an iPhone, at the v4 prototype's sizes, measured
 * in WebKit at 390 (a standard iPhone) and 420 (iPhone Air). P1–P10 follow the
 * task's "Done when" list in order; P11 keeps a comment on screen when its file
 * is scrolled sideways.
 *
 * WebKitGTK never inflates text, so the iOS inflation behind the 20pt diff is
 * checked as sheet text in phonePulls.test.ts, not here.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { BIG_FILE_PATH, LONG_LINE_PATH } from "./details";
import { expectNear, expectTapArea, openApp, press, read, showTab, waitFor, type MeasuredApp } from "./page";

const LONG_FILE = `.diff-file[aria-label="${LONG_LINE_PATH}"]`;
const LONG_CODE = `${LONG_FILE} .diff-code`;
const OTHER_CODE = '.diff-file[aria-label="src/statement/export.ts"] .diff-code';
const MODIFIED_HEAD = '.diff-file[aria-label="src/statement/export.ts"] .diff-file-head';
const BIG_FILE = `.diff-file[aria-label="${BIG_FILE_PATH}"]`;
const DETAIL = ".prsplit.showdetail .prdetail";

describe.skipIf(!canMeasure).each([390, 420])("a pull request's detail at %ipt, laid out in WebKit", (width) => {
  let app: MeasuredApp;
  const page = () => app.page;
  const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);
  const boxes = (selector: string) => read<Box[]>(page(), "boxes", selector);
  const style = (selector: string, property: string, text = "") => read<string | null>(page(), "style", selector, property, text);
  const scrollLeft = (selector: string) => read<number | null>(page(), "scrollLeft", selector);
  const scrollSideways = (selector: string, left: number) => read<number | null>(page(), "scrollSideways", selector, left);
  const tokenColour = (token: string) => read<string>(page(), "tokenColour", token);

  async function expectMono(selector: string, size: number) {
    expect(await style(selector, "font-size"), `${selector} font size`).toBe(`${size}px`);
    expect(await style(selector, "font-family"), `${selector} font family`).toMatch(/monospace/);
  }

  beforeAll(async () => {
    app = await openApp(width);
    await showTab(page(), "Pull requests", "Pull requests");
    await press(page(), ".prrow");
    await waitFor(page(), "return !!document.querySelector('.prsplit.showdetail .pr-body .diff-code')");
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  describe("unscrolled", { timeout: 30_000 }, () => {
    beforeAll(async () => {
      await scrollSideways(LONG_CODE, 0);
    });

    it("P1: diff lines and the hunk header are 12px monospace on 20px rows, on an open pull request", async () => {
      await expectMono(".diff-line.add .diff-text", 12);
      await expectMono(".diff-line.hunk .diff-text", 12);
      expect(await box(".diff-cbtn"), "an open pull request draws each line's comment button").not.toBeNull();
      const rows = await boxes(".diff-line");
      expect(rows.length).toBeGreaterThan(10);
      for (const row of rows) expectNear(row.height, 20, "a diff row's height");
    });

    it("P4: the page does not scroll sideways; the detail scrolls up and down and the diff does not trap it", async () => {
      expect(await read<string[]>(page(), "outside", width)).toEqual([]);
      expect((await read<{ scrollX: number }>(page(), "page")).scrollX).toBe(0);
      for (const selector of [DETAIL, ".prsplit.showdetail .pr-body"]) {
        const sideways = await read<{ scrollWidth: number; clientWidth: number } | null>(page(), "sideways", selector);
        expect(sideways, selector).not.toBeNull();
        expect(sideways!.scrollWidth, `${selector} is no wider than its box`).toBeLessThanOrEqual(sideways!.clientWidth);
      }
      const scrollers = await read<{ name: string }[]>(page(), "scrollers");
      expect(scrollers.some((scroller) => scroller.name.startsWith("div.pr-body")), "the detail's body scrolls vertically").toBe(true);
      expect(scrollers.filter((scroller) => scroller.name.includes("diff-code")), "a file's code scrolls vertically").toEqual([]);
    });

    it("P5: a file header is 12px monospace, line height 1.3, padding 8/16, on --bg-2, its name cut and counts on the right", async () => {
      await expectMono(".diff-fold", 12);
      expect(await style(".diff-fold", "line-height")).toBe("15.6px");
      expect(await style(".diff-fold", "padding-top")).toBe("8px");
      expect(await style(".diff-fold", "padding-bottom")).toBe("8px");
      expect(await style(".diff-fold", "padding-left")).toBe("16px");
      expect(await style(".diff-fold", "padding-right")).toBe("16px");
      expect(await style(".diff-fold", "background-color")).toBe(await tokenColour("--bg-2"));
      const head = await box(MODIFIED_HEAD);
      expect(head!.height, "a modified file's header height").toBeGreaterThanOrEqual(31);
      expect(head!.height, "a modified file's header height").toBeLessThanOrEqual(34);
      expect(await style(`${LONG_FILE} .diff-path`, "text-overflow")).toBe("ellipsis");
      const longHead = await box(`${LONG_FILE} .diff-fold`);
      const path = await box(`${LONG_FILE} .diff-path`);
      const stat = await box(`${LONG_FILE} .diff-stat`);
      expect(longHead!.right, "the header inside its card").toBeLessThanOrEqual((await box(LONG_FILE))!.right + 0.5);
      expectNear(stat!.right, longHead!.right - 16, "the counts' right edge");
      expect(path!.right, "the name stops before the counts").toBeLessThanOrEqual(stat!.left);
    });

    it("P6: the review, repository and task badges are 24px tall; the task badge is still pressed 9px above and below", async () => {
      const chips = await boxes(".pr-head .pr-cluster:not(.pr-actions) .chip");
      expect(chips.length, "review, CI, repository and task badges").toBeGreaterThanOrEqual(4);
      for (const chip of chips) expectNear(chip.height, 24, "a badge's height");
      await expectTapArea(page(), ".pr-cluster > button.chip", 24, 9);
    });

    it("P7: Back, Open on GitHub and Show diff are 36px tall with 15px text, each pressed 3px above and below", async () => {
      const buttons: [string, string][] = [
        [`${BIG_FILE} .diff-show`, "Show diff"],
        [".prback", ""],
        [".pr-actions a.btn", "Open on GitHub"],
      ];
      for (const [selector, text] of buttons) {
        await page().run("document.querySelector(arguments[0]).scrollIntoView({ block: 'center' })", selector);
        expect(await style(selector, "font-size", text), `${selector} font size`).toBe("15px");
        await expectTapArea(page(), selector, 36, 3, text);
      }
    });

    it("P8: the title is still 17px, not the prototype's 22", async () => {
      expect(await style(".pr-head h2", "font-size")).toBe("17px");
    });

    it("P9: the author line, the branch and the Files changed label keep their sizes", async () => {
      expect(await style(".pr-by", "font-size")).toBe("12px");
      expect(await style(".pr-branch", "font-size")).toBe("12px");
      expect(await style(".pr-filesbar .field-label", "font-size")).toBe("13px");
    });
  });

  describe("with the long-line file scrolled to its end", { timeout: 30_000 }, () => {
    let headBefore: Box | null;

    beforeAll(async () => {
      await page().run("document.querySelector(arguments[0]).scrollIntoView({ block: 'center' })", LONG_FILE);
      await scrollSideways(OTHER_CODE, 0);
      headBefore = await box(`${LONG_FILE} .diff-file-head`);
      await scrollSideways(LONG_CODE, 100_000);
    });

    it("P2: the long line is whole and scrolls in its file only; the header, the other files and the page stay", async () => {
      const code = await read<{ overflowX: string; scrollWidth: number; clientWidth: number } | null>(page(), "sideways", LONG_CODE);
      expect(code?.overflowX).toBe("auto");
      expect(code!.scrollWidth, "the long line is wider than the screen").toBeGreaterThan(code!.clientWidth);
      expect(await scrollLeft(LONG_CODE), "the file scrolled sideways").toBeGreaterThan(0);
      expect(await box(`${LONG_FILE} .diff-file-head`), "the file's header stays").toEqual(headBefore);
      expect(await scrollLeft(OTHER_CODE), "another file stays").toBe(0);
      expect(await scrollLeft(DETAIL), "the detail stays").toBe(0);
      expect((await read<{ scrollX: number }>(page(), "page")).scrollX).toBe(0);
    });

    it("P3: added, removed and hunk rows reach the end of the longest line, the hunk row on --hunk-bg", async () => {
      const code = await box(LONG_CODE);
      for (const kind of ["add", "del", "hunk"]) {
        const row = await box(`${LONG_CODE} .diff-line.${kind}`);
        expect(row, kind).not.toBeNull();
        expect(row!.right, `a ${kind} row's right edge`).toBeGreaterThanOrEqual(code!.right - 1);
      }
      const widths = (await boxes(`${LONG_CODE} .diff-line`)).map((row) => row.width);
      for (const rowWidth of widths) expectNear(rowWidth, widths[0], "a row's width");
      const context = await style(`${LONG_CODE} .diff-line.context`, "background-color");
      for (const kind of ["add", "del", "hunk"]) {
        expect(await style(`${LONG_CODE} .diff-line.${kind}`, "background-color"), `${kind} background`).not.toBe(context);
      }
      const hunk = await tokenColour("--hunk-bg");
      expect(hunk, "--hunk-bg is a colour").not.toBe("rgba(0, 0, 0, 0)");
      expect(await style(`${LONG_CODE} .diff-line.hunk`, "background-color")).toBe(hunk);
    });

    it("P11: the saved comment under the long line stays inside the screen", async () => {
      const comment = await box(`${LONG_FILE} .diff-cmt`);
      expect(comment, "the saved comment is drawn").not.toBeNull();
      expect(comment!.left, "the comment's left edge").toBeGreaterThanOrEqual(-0.5);
      expect(comment!.right, "the comment's right edge").toBeLessThanOrEqual(width + 0.5);
    });
  });
});
