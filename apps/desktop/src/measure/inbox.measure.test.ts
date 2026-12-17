// @vitest-environment node
/**
 * Every Inbox detail on an iPhone, measured in WebKit at 390 (a standard
 * iPhone) and 420 (iPhone Air): none scrolls sideways (I1, I2), and the
 * proposed-task detail follows the v4 prototype's task-update item, with a
 * header, a wrapping meta line, a "Description" heading and prose at its sizes
 * (I3–I7). The fixtures in data.ts hold one item of each kind; the proposal,
 * the question, the stopped note and Lumi's question carry a long code path
 * and a 160-character code block (details.ts).
 *
 * Inline code is 15 (`--fs-md`) with 1×4 padding rather than the prototype's
 * 0.92em and 1×5: the plan keeps to the tokens. WebKitGTK never inflates text,
 * so whether iOS still draws code at 16 is for a device to show.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { expectNear, openApp, press, read, showTab, type MeasuredApp } from "./page";

const SCROLLER = ".split-pane-detail.pushed .split-pane-scroll";
const PROPOSAL = ".inbox-task.proposal-pane";
const ORIGIN = `${PROPOSAL} .proposal-pane-origin`;
const HEADING = `${PROPOSAL} .proposal-pane-desc > h3`;
const BODY = `${PROPOSAL} .proposal-pane-desc .md`;
const INLINE_CODE = `${BODY} :not(pre) > code`;
const SIDE = 16;

/** Each Inbox kind: the row that opens it and the root of the pane it opens. */
const KINDS = [
  { kind: "question", row: ".inbox-item.question", text: "", pane: ".inbox-task" },
  { kind: "Lumi ask", row: ".inbox-item.ask", text: "", pane: ".lumi-ask" },
  { kind: "stopped", row: ".inbox-item.stopped", text: "", pane: ".inbox-task" },
  { kind: "review with a pull request", row: ".inbox-item.review", text: "", pane: ".pr-pane" },
  { kind: "proposal", row: ".inbox-item.proposal", text: "Rework the quarterly", pane: ".inbox-task" },
];

describe.skipIf(!canMeasure).each([390, 420])("the Inbox's details at %ipt, laid out in WebKit", (width) => {
  let app: MeasuredApp;
  const page = () => app.page;
  const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);
  const boxes = (selector: string) => read<Box[]>(page(), "boxes", selector);
  const style = (selector: string, property: string, text = "") => read<string | null>(page(), "style", selector, property, text);
  const scrollSideways = (selector: string, left: number) => read<number | null>(page(), "scrollSideways", selector, left);
  const tokenColour = (token: string) => read<string>(page(), "tokenColour", token);

  /** Opens one Inbox item from the list, its pane drawn. */
  async function open(row: string, text: string, pane: string) {
    await showTab(page(), "Inbox", "Inbox");
    if (await box(".split-pane-back")) await press(page(), ".split-pane-back");
    await press(page(), row, text);
    await drawn(`${SCROLLER} ${pane}`);
  }

  /** Waits until `selector` is drawn; the selector reaches the page as an argument, never as script text. */
  async function drawn(selector: string) {
    const deadline = Date.now() + 20_000;
    while (!(await box(selector))) {
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${selector}`);
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
  }

  /** The box starts at the 16pt side and ends at or before the other one. */
  function expectInsideSides(found: Box | null, what: string) {
    expect(found, `${what} is drawn`).not.toBeNull();
    expectNear(found!.left, SIDE, `${what}'s left edge`);
    expect(found!.right, `${what}'s right edge`).toBeLessThanOrEqual(width - SIDE + 0.5);
  }

  beforeAll(async () => {
    app = await openApp(width);
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  describe.each(KINDS)("I1, I2: the $kind detail", { timeout: 30_000 }, ({ row, text, pane }) => {
    beforeAll(async () => {
      await open(row, text, pane);
    }, 30_000);

    it("does not scroll sideways: no box past the edges, and neither the scroller nor the pane moves sideways", async () => {
      expect(await read<string[]>(page(), "outside", width)).toEqual([]);
      expect((await read<{ scrollX: number }>(page(), "page")).scrollX).toBe(0);
      // Pushed rather than sized: at 420 the harness's 1.042 pixel ratio reports scrollWidth 421 on 420.
      for (const selector of [SCROLLER, `${SCROLLER} ${pane}`]) {
        expect(await scrollSideways(selector, 100_000), `${selector} cannot be scrolled sideways`).toBe(0);
      }
      const root = await box(`${SCROLLER} ${pane}`);
      expect(root!.right, "the pane's right edge").toBeLessThanOrEqual(width + 0.5);
    });

    it("draws every inline code inside the screen, the long path included", async () => {
      for (const code of await boxes(`${SCROLLER} ${pane} :not(pre) > code`)) {
        expect(code.right, "an inline code's right edge").toBeLessThanOrEqual(width + 0.5);
      }
    });
  });

  describe.each(KINDS.filter(({ pane }) => pane !== ".pr-pane"))("I4, I6: the $kind header", { timeout: 30_000 }, ({ row, text, pane }) => {
    beforeAll(async () => {
      await open(row, text, pane);
    }, 30_000);

    it("has 16pt side padding and a 22px bold title starting at it", async () => {
      expect(await style(`${SCROLLER} ${pane}`, "padding-left")).toBe("16px");
      expect(await style(`${SCROLLER} ${pane}`, "padding-right")).toBe("16px");
      expect(await style(`${SCROLLER} ${pane} h2`, "font-size")).toBe("22px");
      expect(await style(`${SCROLLER} ${pane} h2`, "font-weight")).toBe("700");
      expect(await style(`${SCROLLER} ${pane} h2`, "line-height")).toBe("27.5px");
      expectInsideSides(await box(`${SCROLLER} ${pane} h2`), "the title");
    });
  });

  describe("the proposed task's detail", { timeout: 30_000 }, () => {
    beforeAll(async () => {
      await open(".inbox-item.proposal", "Rework the quarterly", ".inbox-task");
    }, 30_000);

    it("I3: the long code path wraps inside the screen and the code block scrolls in its own box", async () => {
      const codes = await boxes(INLINE_CODE);
      expect(codes.length, "the body has inline code").toBeGreaterThan(1);
      for (const code of codes) expect(code.right, "an inline code's right edge").toBeLessThanOrEqual(width - SIDE + 0.5);
      const block = await read<{ overflowX: string; scrollWidth: number; clientWidth: number } | null>(page(), "sideways", `${BODY} pre`);
      expect(block, "the code block is drawn").not.toBeNull();
      expect(block!.scrollWidth, "the 160-character line is wider than its box").toBeGreaterThan(block!.clientWidth);
      expect((await box(`${BODY} pre`))!.right, "the code block's right edge").toBeLessThanOrEqual(width - SIDE + 0.5);
    });

    it("I4: the title, meta line, heading and body all sit between the 16pt sides", async () => {
      expectInsideSides(await box(`${PROPOSAL} h2`), "the title");
      expectInsideSides(await box(ORIGIN), "the meta line");
      expectInsideSides(await box(HEADING), "the Description heading");
      expectInsideSides(await box(BODY), "the body");
    });

    it("I5: the meta line is one wrapping 13px muted block that reads as a sentence", async () => {
      expect(await style(ORIGIN, "display")).toBe("block");
      expect(await style(ORIGIN, "font-size")).toBe("13px");
      expect(await style(ORIGIN, "color")).toBe(await mutedColour());
      const origin = await box(ORIGIN);
      expect(origin!.height, "the long from-task title wraps onto a second line").toBeGreaterThan(26);
      const [text] = await read<string[]>(page(), "names", ORIGIN);
      expect(text.replace(/\s+/g, " ")).toMatch(/^Proposed by Reviewer while working on LAN-5 Keep the reviewer's reply/);
    });

    it("I6: the title is 22/700/1.25, the heading 13/600 muted, the body 16 on 1.55", async () => {
      expect(await style(`${PROPOSAL} h2`, "font-size")).toBe("22px");
      expect(await style(`${PROPOSAL} h2`, "font-weight")).toBe("700");
      expect(await style(`${PROPOSAL} h2`, "line-height")).toBe("27.5px");
      expect(await read<string[]>(page(), "names", HEADING)).toEqual(["Description"]);
      expect(await style(HEADING, "font-size")).toBe("13px");
      expect(await style(HEADING, "font-weight")).toBe("600");
      expect(await style(HEADING, "color")).toBe(await mutedColour());
      expect(await style(BODY, "font-size")).toBe("16px");
      // WebKit reports 16 × 1.55 as 24.799999px.
      expect(parseFloat((await style(BODY, "line-height")) ?? ""), "the body's line height").toBeCloseTo(24.8, 2);
    });

    it("I6: inline code is 15px monospace on --bg-3 with small corners", async () => {
      expect(await style(INLINE_CODE, "font-size")).toBe("15px");
      expect(await style(INLINE_CODE, "font-family")).toMatch(/mono/i);
      expect(await style(INLINE_CODE, "background-color")).toBe(await tokenColour("--bg-3"));
      expect(await style(INLINE_CODE, "border-top-left-radius")).toBe("4px");
    });

    it("I6: the order is title, meta line, reason, Description, body, then the buttons", async () => {
      const order = [`${PROPOSAL} h2`, ORIGIN, `${PROPOSAL} .proposal-pane-reason`, HEADING, BODY, `${PROPOSAL} .inbox-task-moves`];
      const tops: Box[] = [];
      for (const selector of order) {
        const found = await box(selector);
        expect(found, `${selector} is drawn`).not.toBeNull();
        tops.push(found!);
      }
      for (let index = 1; index < tops.length; index += 1) {
        expect(tops[index].top, `${order[index]} below ${order[index - 1]}`).toBeGreaterThanOrEqual(tops[index - 1].bottom - 0.5);
      }
    });

    it("I7: the body is rendered as markdown: paragraphs, a three-item list and a code block", async () => {
      expect((await boxes(`${BODY} p`)).length, "paragraphs").toBeGreaterThanOrEqual(2);
      expect((await boxes(`${BODY} li`)).length, "list items").toBe(3);
      expect((await boxes(`${BODY} pre`)).length, "code block").toBe(1);
    });
  });

  /** The colour `--muted` text is drawn in, read from the probe as a background. */
  function mutedColour() {
    return tokenColour("--muted");
  }
});
