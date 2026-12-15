// @vitest-environment node
/**
 * The phone's text sizes, measured in WebKit. T1: iOS zooms the page into a
 * field whose text is under 16pt and does not zoom back, so every text field
 * the phone shows is at least 16. T2: the sizes the prototype's scale gives
 * the titles, subtitles, pills, card titles and row titles.
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { canMeasure } from "./driver";
import { openApp, press, read, showTab, waitFor, type MeasuredApp } from "./page";

let app: MeasuredApp;
const page = () => app.page;

async function expectFieldsAtLeast16(state: string, showsOne = true) {
  const fields = await read<{ field: string; size: number }[]>(page(), "fieldSizes");
  if (showsOne) expect(fields.length, `${state} shows a text field`).toBeGreaterThan(0);
  expect(fields.filter((field) => field.size < 16), state).toEqual([]);
}

async function fontSize(selector: string, text = ""): Promise<number | null> {
  const size = await read<string | null>(page(), "style", selector, "font-size", text);
  return size === null ? null : parseFloat(size);
}

describe.skipIf(!canMeasure)("text sizes on the phone, laid out in WebKit", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  describe("T2: the type scale", () => {
    for (const [tab, title] of [
      ["Inbox", "Inbox"],
      ["Tasks", "Tasks"],
      ["Pull requests", "Pull requests"],
      ["Cost control", "Cost control"],
    ]) {
      it(`${title}'s title is 30 and its subtitle 13`, async () => {
        await showTab(page(), tab, title);
        expect(await fontSize(".page-head h1")).toBe(30);
        expect(await fontSize(".page-head h1 small")).toBe(13);
      });
    }

    it("a filter pill is 13, a card title 15", async () => {
      await showTab(page(), "Tasks", "Tasks");
      expect(await fontSize(".fpill")).toBe(13);
      expect(await fontSize(".card-title")).toBe(15);
    });

    it("a task row's title is 16", async () => {
      await press(page(), ".seg button", "List");
      try {
        expect(await fontSize(".task-row-title")).toBe(16);
      } finally {
        await press(page(), ".seg button", "Board");
      }
    });

    it("an Inbox row's title is 16", async () => {
      await showTab(page(), "Inbox", "Inbox");
      expect(await fontSize(".inbox-item-title")).toBe(16);
    });
  });

  describe("T1: every text field is at least 16", () => {
    it("on the tab screens", async () => {
      for (const [tab, title] of [
        ["Inbox", "Inbox"],
        ["Tasks", "Tasks"],
        ["Pull requests", "Pull requests"],
        ["Cost control", "Cost control"],
      ]) {
        await showTab(page(), tab, title);
        await expectFieldsAtLeast16(title, false);
      }
    });

    it("on Lumi", async () => {
      await showTab(page(), "Inbox", "Inbox");
      await press(page(), ".as-pill");
      await waitFor(page(), "return !!document.querySelector('.as-in textarea')");
      try {
        await expectFieldsAtLeast16("Lumi");
      } finally {
        await press(page(), ".as-back");
      }
    });

    it("on an Inbox question's answer", async () => {
      await showTab(page(), "Inbox", "Inbox");
      await press(page(), ".inbox-item", "");
      await waitFor(page(), "return !!document.querySelector('.split-pane-detail textarea')");
      await expectFieldsAtLeast16("an Inbox answer");
    });

    it("on Cost's budget edit", async () => {
      await showTab(page(), "Cost control", "Cost control");
      await press(page(), "button", "Edit targets");
      await expectFieldsAtLeast16("Cost's budget edit");
    });

    it("on a task's page, its comment box included", async () => {
      await showTab(page(), "Tasks", "Tasks");
      await press(page(), ".task-col-body > *, .task-row");
      await waitFor(page(), "return !!document.querySelector('[contenteditable=\"true\"]')");
      await expectFieldsAtLeast16("a task's page");
    });

    it("on the new task sheet", async () => {
      await showTab(page(), "Tasks", "Tasks");
      await press(page(), ".task-tools button", "New task");
      await waitFor(page(), "return !!document.querySelector('.new-task-dialog [contenteditable=\"true\"]')");
      await expectFieldsAtLeast16("the new task sheet");
    });

    it("on Settings", async () => {
      await page().run("document.querySelector('.new-task-dialog')?.close()");
      await showTab(page(), "Settings", "Settings");
      await expectFieldsAtLeast16("Settings", false);
    });
  });
});
