// @vitest-environment node
/**
 * Settings on the phone, measured in WebKit: no "Done" button (M1), no theme
 * cards (M2), theme rows without a border (M3), rows from edge to edge (M4),
 * and nothing past the sides with the Workspace sheet open (M5).
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { expectNear, missingFixtures, openApp, press, read, showTab, W, waitFor, type MeasuredApp } from "./page";

let app: MeasuredApp;
const page = () => app.page;

describe.skipIf(!canMeasure)("the phone's Settings, laid out in WebKit", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
    await showTab(page(), "Settings", "Settings");
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  it("M1: shows no button named Done", async () => {
    const names = await read<string[]>(page(), "names", ".settings-dialog button");
    expect(names.filter((name) => name.startsWith("Done"))).toEqual([]);
  });

  it("M2: shows no theme card", async () => {
    expect(await read<Box[]>(page(), "boxes", ".th-card")).toEqual([]);
  });

  it("M3: draws no border round a theme row", async () => {
    const widths = await read<number[]>(page(), "borderWidths", '.group-row[role="radio"]');
    expect(widths.length, "theme rows").toBeGreaterThan(0);
    expect(widths.filter((width) => width !== 0)).toEqual([]);
  });

  it("M4: runs every row from the left edge to the right", async () => {
    const rows = await read<Box[]>(page(), "boxes", ".group-row");
    expect(rows.length, "rows").toBeGreaterThan(0);
    for (const row of rows) {
      expectNear(row.left, 0, "a row's left");
      expectNear(row.right, W, "a row's right");
    }
  });

  it("M5: with the Workspace sheet open, nothing is past the sides and every field asked has a fixture", async () => {
    await press(page(), ".group-row", "Northwind Studio");
    await waitFor(page(), "return !!document.querySelector('.bottom-sheet[open]')");
    expect(await read<string[]>(page(), "outside", W)).toEqual([]);
    expect(await missingFixtures(page())).toEqual([]);
  });
});
