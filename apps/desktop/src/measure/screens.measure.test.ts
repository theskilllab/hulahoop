// @vitest-environment node
/**
 * Screen by screen, measured in WebKit: one left edge on the Inbox with a
 * proposal's text where a question's is (S1), Pull requests' pills under the
 * title (S2), Cost in one column (S3), Lumi's back link on a line of its own
 * above the title (S4).
 */
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { Box } from "./inPage";
import { canMeasure } from "./driver";
import { expectNear, openApp, openLumi, read, showTab, W, type MeasuredApp } from "./page";

let app: MeasuredApp;
const page = () => app.page;
const box = (selector: string, text = "") => read<Box | null>(page(), "box", selector, text);

describe.skipIf(!canMeasure)("the phone's screens, laid out in WebKit", { timeout: 30_000 }, () => {
  beforeAll(async () => {
    app = await openApp();
  }, 90_000);
  afterAll(async () => {
    await app?.close();
  });

  it("S1: on the Inbox the title, subtitle, filter, a question's icon and a proposal's checkbox share the 16pt edge", async () => {
    await showTab(page(), "Inbox", "Inbox");
    const edges: Record<string, Box | null> = {
      title: await box(".page-head h1"),
      subtitle: await box(".page-head h1 small"),
      filter: await box(".inbox-filter > *"),
      "question's icon": await box(".inbox-item:not(.proposal) .inbox-item-icon"),
      "proposal's checkbox": await box(".proposal-row-check"),
    };
    for (const [name, found] of Object.entries(edges)) expectNear(found?.left, 16, `${name}'s left`);
  });

  it("S1: a proposal's title starts where a question's does", async () => {
    const question = await box(".inbox-item:not(.proposal) .inbox-item-title");
    const proposal = await box(".inbox-item.proposal .inbox-item-title");
    expect(question).not.toBeNull();
    expectNear(proposal?.left, question!.left, "proposal title's left");
  });

  it("S2: on Pull requests the first filter pill starts at the title's left", async () => {
    await showTab(page(), "Pull requests", "Pull requests");
    const title = await box(".page-head h1");
    const pill = await box(".prs .fpill");
    expect(pill, "a filter pill").not.toBeNull();
    expectNear(pill!.left, title!.left, "first pill's left");
  });

  it("S3: Cost is one column, every tile from margin to margin", async () => {
    await showTab(page(), "Cost control", "Cost control");
    const tiles = await read<Box[]>(page(), "boxes", ".cost-tile");
    expect(tiles.length).toBeGreaterThan(0);
    for (const tile of tiles) {
      expectNear(tile.left, 16, "a tile's left");
      expectNear(tile.right, W - 16, "a tile's right");
    }
  });

  it("S4: Lumi's back link is on its own line above the title", async () => {
    await showTab(page(), "Inbox", "Inbox");
    await openLumi(page());
    const back = await box(".as-back");
    const title = await box(".as-who");
    expect(back).not.toBeNull();
    expect(back!.bottom).toBeLessThanOrEqual(title!.top);
  });
});
