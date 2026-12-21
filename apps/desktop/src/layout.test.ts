import { describe, expect, it } from "vitest";

import inboxCss from "./components/InboxList.css?raw";
import railBadgeCss from "./components/RailBadge.css?raw";
import sheetCss from "./components/Sheet.css?raw";
import splitPaneCss from "./components/SplitPane.css?raw";
import subTasksCss from "./components/SubTasksSection.css?raw";
import welcomeCss from "./components/Welcome.css?raw";
import css from "./styles.css?raw";

// Stylesheet text checks for the layout rules no jsdom render can measure:
// gutters, borders and which element scrolls.

interface Rule {
  selectors: string[];
  body: string;
}

function rules(sheet: string): Rule[] {
  const plain = sheet.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({
    selectors: match[1].split(",").map((selector) => selector.trim().replace(/\s+/g, " ")),
    body: match[2],
  }));
}

/** Bodies of the rules that list `selector` among their selectors. */
function bodiesFor(sheet: string, selector: string): string[] {
  return rules(sheet)
    .filter((rule) => rule.selectors.includes(selector))
    .map((rule) => rule.body);
}

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property}:\\s*${value.replace(/[()]/g, "\\$&")}\\s*(;|$)`).test(body.trim());

describe("full-width split panes", () => {
  it("the rule that drops the page gutter for Skills lists the split panes of filling screens", () => {
    const shared = rules(css).filter((rule) => rule.selectors.includes(".screen.fill > .skills-body"));
    expect(shared).toHaveLength(1);
    expect(shared[0].selectors).toContain(".screen.fill > .split-pane");
    expect(shared[0].selectors).toContain(".screen.fill > .split");
    expect(declares(shared[0].body, "padding-left", "0")).toBe(true);
    expect(declares(shared[0].body, "padding-right", "0")).toBe(true);
  });

  it("a screen stacks its header above its content", () => {
    // Without the column, every screen's content sits to the right of its header.
    expect(bodiesFor(css, ".screen").some((body) => declares(body, "flex-direction", "column"))).toBe(true);
  });

  it("SplitPane.css has no `.screen >` rule, which lost the cascade to the page gutter", () => {
    expect(splitPaneCss).toContain(".split-pane-list");
    for (const rule of rules(splitPaneCss)) {
      for (const selector of rule.selectors) expect(selector).not.toMatch(/^\.screen\s*>/);
    }
  });

  it("the Agents screen has no grid rule of its own and its split takes the remaining height", () => {
    expect(bodiesFor(css, ".agents-screen")).toEqual([]);
    expect(bodiesFor(css, ".split").some((body) => declares(body, "flex", "1 1 0"))).toBe(true);
  });

  it("a split directly under the page header has no top border, so the line under the header is one pixel", () => {
    for (const selector of [".page-head + .prsplit", ".page-head + .split-pane", ".page-head + .split"]) {
      const bodies = bodiesFor(css, selector);
      expect(bodies.length, selector).toBeGreaterThan(0);
      expect(bodies.some((body) => declares(body, "border-top", "0")), selector).toBe(true);
    }
  });

  it("an Inbox row has the prototype's padding", () => {
    expect(bodiesFor(inboxCss, ".inbox-item").some((body) => declares(body, "padding", "var(--s3) var(--s5)"))).toBe(true);
  });
});

describe("pull request pane buttons follow the pane", () => {
  it("no selector is scoped to the Pull requests screen alone", () => {
    for (const rule of rules(css)) {
      for (const selector of rule.selectors) {
        expect(selector).not.toMatch(/^\.prs \.btn/);
        expect(selector).not.toMatch(/^\.prs a\.btn/);
      }
    }
  });

  it("the merge button's green fill reaches `.pr-pane`, so the Inbox shows it too", () => {
    const filled = rules(css).filter(
      (rule) => rule.selectors.some((selector) => /\.pr-pane\b/.test(selector) && /\.btn\.ok$/.test(selector)) && declares(rule.body, "background", "var(--ok)"),
    );
    expect(filled.length).toBeGreaterThan(0);
  });
});

describe("small fixes", () => {
  it("a field label is a block, so a required mark stays on the label's line", () => {
    expect(bodiesFor(css, ".field-label").some((body) => declares(body, "display", "block"))).toBe(true);
  });

  it("no rule gives a danger button a top margin", () => {
    for (const selector of [".danger", "button.danger"]) {
      for (const body of bodiesFor(css, selector)) expect(body, selector).not.toMatch(/margin-top\s*:/);
    }
  });

  it("the Cost body is the flex child that scrolls", () => {
    const bodies = bodiesFor(css, ".cost-control .cost-body");
    expect(bodies.some((body) => declares(body, "flex", "1 1 0"))).toBe(true);
    expect(bodies.some((body) => /overflow(-y)?:\s*auto/.test(body))).toBe(true);
  });

  it("the New task sheet's title preview has no rule left", () => {
    expect(bodiesFor(css, ".new-task-preview")).toEqual([]);
  });

  it("the Activity table scrolls under a sticky header row", () => {
    const table = bodiesFor(css, ".activity-table");
    expect(table.some((body) => declares(body, "flex", "1 1 0") && /overflow-y:\s*auto/.test(body))).toBe(true);
    expect(bodiesFor(css, ".activity-row.head").some((body) => declares(body, "position", "sticky"))).toBe(true);
  });
});

describe("diffs scroll sideways without losing their look", () => {
  it("the diff code is a one-column grid that scrolls, so every row is as wide as the widest", () => {
    const bodies = bodiesFor(css, ".diff-code");
    expect(bodies.some((body) => declares(body, "display", "grid"))).toBe(true);
    expect(bodies.some((body) => declares(body, "overflow-x", "auto"))).toBe(true);
  });

  it("a diff row does not size itself to its own text, which cut its background short", () => {
    for (const body of bodiesFor(css, ".diff-line")) expect(body).not.toMatch(/(^|[;\s])width\s*:\s*max-content/);
  });

  it("the Live diff file list scrolls sideways and its rows do not wrap", () => {
    expect(bodiesFor(css, ".ftree").some((body) => declares(body, "overflow-x", "auto"))).toBe(true);
    for (const body of bodiesFor(css, ".ftree button")) expect(body).not.toMatch(/flex-wrap\s*:\s*wrap\b/);
  });
});

describe("a milestone's task list cannot widen past its pane", () => {
  // An `auto` grid track is never narrower than a row's min-content width, so one
  // unwrapped long title widened every row; a `minmax(0, 1fr)` track lets it shrink.
  it("the list is a one-column grid whose column can shrink to the pane", () => {
    expect(bodiesFor(css, ".mt-list").some((body) => declares(body, "grid-template-columns", "minmax(0, 1fr)"))).toBe(true);
  });

  it("a row's main button can shrink and its title ends in an ellipsis", () => {
    expect(bodiesFor(css, ".mt-main").some((body) => declares(body, "min-width", "0"))).toBe(true);
    expect(bodiesFor(css, ".ms-name").some((body) => declares(body, "text-overflow", "ellipsis"))).toBe(true);
  });
});

describe("a parent's sub-task rows fit the column", () => {
  // Only the title gives way in a row that is too narrow; everything else keeps its size.
  it("reads the Sub-tasks stylesheet as text", () => {
    expect(bodiesFor(subTasksCss, ".sub-row").length).toBeGreaterThan(0);
  });

  it("a sub-task key never shrinks and never breaks over two lines", () => {
    const bodies = bodiesFor(subTasksCss, ".sub-key");
    expect(bodies.some((body) => declares(body, "white-space", "nowrap"))).toBe(true);
    expect(bodies.some((body) => declares(body, "flex", "none"))).toBe(true);
  });

  it("the grip, the status text and the detach button never shrink", () => {
    for (const selector of [".sub-grip", ".sub-status", ".sub-row > .icon-btn"]) {
      expect(bodiesFor(subTasksCss, selector).some((body) => declares(body, "flex", "none")), selector).toBe(true);
    }
  });

  it("the status and priority icons and the avatar in a row never shrink", () => {
    for (const selector of [".sub-row .mt-main > svg", ".sub-row .mt-main > .av"]) {
      expect(bodiesFor(subTasksCss, selector).some((body) => declares(body, "flex", "none")), selector).toBe(true);
    }
  });

  it("the add field's left padding outweighs the global text-input rule, which loads later", () => {
    const bodies = bodiesFor(subTasksCss, '.sub-add input[type="text"]');
    expect(bodies.some((body) => declares(body, "padding-left", "var(--s5)"))).toBe(true);
    expect(bodies.some((body) => declares(body, "display", "block"))).toBe(true);
    expect(bodiesFor(subTasksCss, ".sub-add input")).toEqual([]);
  });
});

describe("the folded sidebar's count badge", () => {
  // The badge sits on the icon's corner, so the folded button is its positioning box.
  it("the folded nav button positions its badge", () => {
    const bodies = bodiesFor(railBadgeCss, ".rail.collapsed nav button");
    expect(bodies.some((body) => declares(body, "position", "relative"))).toBe(true);
  });

  it("the badge sits on the corner in the accent colour", () => {
    const bodies = bodiesFor(railBadgeCss, ".rail.collapsed nav button .pip");
    expect(bodies.some((body) => declares(body, "position", "absolute"))).toBe(true);
    expect(bodies.some((body) => declares(body, "background", "var(--accent)"))).toBe(true);
    expect(bodies.some((body) => declares(body, "color", "var(--accent-fg)"))).toBe(true);
  });
});

describe("safe areas on a phone", () => {
  const sides = ["top", "right", "bottom", "left"] as const;

  it("the viewport covers the whole screen, notch included", async () => {
    const { default: html } = await import("../index.html?raw");
    const viewport = html.match(/<meta\s+name="viewport"\s+content="([^"]*)"/)?.[1] ?? "";
    expect(viewport.split(",").map((part: string) => part.trim())).toContain("viewport-fit=cover");
    expect(viewport).toContain("width=device-width");
  });

  it("each safe-area token is its env() inset, zero where there is none", () => {
    const root = bodiesFor(css, ":root").join(";");
    for (const side of sides) {
      expect(root, side).toMatch(new RegExp(`--safe-${side}:\\s*env\\(safe-area-inset-${side},\\s*0px\\)`));
    }
  });

  it("#root is padded by the four tokens", () => {
    const paddings = bodiesFor(css, "#root")
      .flatMap((body) => body.split(";"))
      .filter((declaration) => /^\s*padding(-(top|right|bottom|left))?\s*:/.test(declaration))
      .join(";");
    for (const side of sides) expect(paddings, side).toContain(`var(--safe-${side})`);
  });

  it("the full-height frames fill #root instead of the viewport", () => {
    const frames: [string, string][] = [
      [css, ".shell"],
      [css, ".boot"],
      [welcomeCss, ".welcome"],
    ];
    for (const [sheet, selector] of frames) {
      const bodies = bodiesFor(sheet, selector);
      expect(bodies.length, selector).toBeGreaterThan(0);
      for (const body of bodies) expect(body, selector).not.toContain("100vh");
      expect(bodies.some((body) => declares(body, "height", "100%")), selector).toBe(true);
    }
  });

  it("the page paints its own surface on the mobile shell", () => {
    expect(bodiesFor(css, 'html[data-shell="mobile"] body').some((body) => declares(body, "background", "var(--bg)"))).toBe(true);
  });
});

describe("board cards run edge to edge in their column", () => {
  const boardRules = () => rules(css).filter((rule) => rule.selectors.some((selector) => selector.startsWith(".task-card")));

  it("the column body has no padding, so the cards touch its left, right and bottom edges", () => {
    const bodies = bodiesFor(css, ".task-col-body");
    expect(bodies.length).toBeGreaterThan(0);
    for (const body of bodies) expect(body).not.toMatch(/(^|[;\s])padding[\w-]*\s*:/);
  });

  it("a card is padded 8px all round and the column header 6px by 8px, with no fixed height", () => {
    expect(bodiesFor(css, ".task-card").some((body) => declares(body, "padding", "var(--s2)"))).toBe(true);
    const head = bodiesFor(css, ".task-col-head");
    expect(head.some((body) => declares(body, "padding", "var(--s1h) var(--s2)"))).toBe(true);
    for (const body of head) expect(body).not.toMatch(/(^|[;\s])height\s*:/);
  });

  it("the column body takes the column's bottom corners and clips the last card to them", () => {
    expect(bodiesFor(css, ".task-col").some((body) => declares(body, "border-radius", "var(--r-sm)"))).toBe(true);
    const body = bodiesFor(css, ".task-col-body");
    expect(body.some((b) => declares(b, "border-radius", "0 0 var(--r-sm) var(--r-sm)"))).toBe(true);
    expect(body.some((b) => declares(b, "overflow-y", "auto"))).toBe(true);
  });

  it("cards have no corners of their own: the first is square under the header", () => {
    expect(bodiesFor(css, ".task-card").some((body) => declares(body, "border-radius", "0"))).toBe(true);
    expect(bodiesFor(css, ".task-card:first-child")).toEqual([]);
    for (const rule of boardRules()) {
      for (const match of rule.body.matchAll(/([\w-]*radius[\w-]*)\s*:\s*([^;]+)/g)) {
        expect(`${rule.selectors.join(", ")} { ${match[1]}: ${match[2].trim()} }`).toBe(
          `${rule.selectors.join(", ")} { border-radius: 0 }`,
        );
      }
    }
  });
});

// Contract: the plan's `src/phone.css` (D2, D5) and the pushed Inbox detail.
// Read through a glob so the file's absence fails these tests, not the others.
const phoneSheets = import.meta.glob<string>("./phone.css", { query: "?raw", import: "default", eager: true });
const phoneCss = phoneSheets["./phone.css"] ?? "";
const PHONE = '[data-device="phone"]';

describe("the phone stylesheet", () => {
  it("exists and is read as text by the tests", () => {
    expect(phoneCss.trim().length).toBeGreaterThan(0);
  });

  it("scopes every selector to the phone, with no width media query", () => {
    const all = rules(phoneCss);
    expect(all.length).toBeGreaterThan(0);
    for (const rule of all) for (const selector of rule.selectors) expect(selector.startsWith(PHONE), selector).toBe(true);
    expect(phoneCss).not.toMatch(/@media[^{]*width/);
  });

  it("re-values the tokens for touch: 16px body text and 44px tap targets", () => {
    const tokens = bodiesFor(phoneCss, PHONE).join(";");
    expect(declares(tokens.split(";").find((part) => part.includes("--fs-body")) ?? "", "--fs-body", "16px")).toBe(true);
    expect(declares(tokens.split(";").find((part) => part.includes("--h-tap")) ?? "", "--h-tap", "44px")).toBe(true);
  });

  it("gives buttons and controls a tap floor of --h-tap", () => {
    const floor = rules(phoneCss).filter(
      (rule) => rule.selectors.some((selector) => selector.startsWith(`${PHONE} :is(`) && selector.includes("button")) && declares(rule.body, "min-height", "var(--h-tap)"),
    );
    expect(floor.length).toBeGreaterThan(0);
  });

  it("pads the full-screen task panel by the safe areas", () => {
    const panel = bodiesFor(phoneCss, `${PHONE} .side-panel`).join(";");
    expect(panel).toMatch(/var\(--safe-top\)/);
    expect(panel).toMatch(/var\(--safe-bottom\)/);
    expect(panel).toMatch(/position:\s*fixed/);
  });

  it("lets the lists scroll under the floating tab bar, their ends clear of it", () => {
    expect(bodiesFor(phoneCss, `${PHONE} .stage`).some((body) => /padding-bottom/.test(body))).toBe(false);
    for (const list of [".split-pane-list", ".task-list", ".pr-rows", ".cost-body", ".settings-content"]) {
      expect(bodiesFor(phoneCss, `${PHONE} ${list}`).some((body) => declares(body, "padding-bottom", "var(--tabbar-clear)")), list).toBe(true);
    }
  });
});

describe("the pushed Inbox detail", () => {
  it("covers the screen and pads by the safe areas, on the phone only", () => {
    const bodies = bodiesFor(splitPaneCss, `${PHONE} .split-pane-detail.pushed`).join(";");
    expect(bodies).toMatch(/position:\s*fixed/);
    expect(bodies).toMatch(/var\(--safe-top\)/);
    // What scrolls inside it ends clear of the home indicator.
    expect(bodiesFor(splitPaneCss, ".split-pane-scroll").join(";")).toMatch(/var\(--safe-bottom\)/);
  });
});

// Contract: the iPad plan's `src/tablet.css` (D8) and the grid it gives the sidebar.
// Read through a glob so the file's absence fails these tests, not the others.
const tabletSheets = import.meta.glob<string>("./tablet.css", { query: "?raw", import: "default", eager: true });
const tabletCss = tabletSheets["./tablet.css"] ?? "";
const mainSources = import.meta.glob<string>("./main.tsx", { query: "?raw", import: "default", eager: true });
const mainTsx = mainSources["./main.tsx"] ?? "";
const TABLET = '[data-device="tablet"]';

describe("the tablet stylesheet", () => {
  it("exists and is read as text by the tests", () => {
    expect(tabletCss.trim().length).toBeGreaterThan(0);
  });

  it("scopes every selector to the tablet, with one width media query: the list's width from 1000px", () => {
    const all = rules(tabletCss);
    expect(all.length).toBeGreaterThan(0);
    for (const rule of all) for (const selector of rule.selectors) expect(selector.startsWith(TABLET), selector).toBe(true);
    expect(tabletCss).not.toMatch(/@media[^{]*max-width/);
    const queries = [...tabletCss.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/@media([^{]*width[^{]*)\{/g)].map((match) => match[1].trim());
    expect(queries).toEqual(["(min-width: 1000px)"]);
  });

  it("re-values the tokens for touch: 16px body text and 44px tap targets, without the tab bar's", () => {
    const tokens = bodiesFor(tabletCss, TABLET).join(";");
    expect(declares(tokens.split(";").find((part) => part.includes("--fs-body")) ?? "", "--fs-body", "16px")).toBe(true);
    expect(declares(tokens.split(";").find((part) => part.includes("--h-tap")) ?? "", "--h-tap", "44px")).toBe(true);
    expect(tokens).not.toMatch(/--tabbar-/);
    expect(tokens).toMatch(/(^|[;\s])text-size-adjust:\s*100%/);
  });

  it("gives buttons and controls a tap floor of --h-tap", () => {
    const floor = rules(tabletCss).filter(
      (rule) => rule.selectors.some((selector) => selector.startsWith(`${TABLET} :is(`) && selector.includes("button")) && declares(rule.body, "min-height", "var(--h-tap)"),
    );
    expect(floor.length).toBeGreaterThan(0);
  });

  it("sets fields at 16px, so iOS does not zoom into them", () => {
    const fields = rules(tabletCss).filter(
      (rule) => rule.selectors.some((selector) => selector.startsWith(`${TABLET} input`)) && declares(rule.body, "font-size", "var(--fs-body)"),
    );
    expect(fields.length).toBeGreaterThan(0);
  });

  it("hides keyboard hints, since the mobile shell has no shortcuts", () => {
    expect(bodiesFor(tabletCss, `${TABLET} kbd`).some((body) => declares(body, "display", "none"))).toBe(true);
  });

  it("never scrolls the page", () => {
    expect(bodiesFor(tabletCss, `${TABLET} body`).some((body) => declares(body, "overflow", "hidden"))).toBe(true);
  });

  it("gives the sidebar a 224px column open and a 76px column folded", () => {
    const open = bodiesFor(tabletCss, `${TABLET} .shell.tablet`).join(";");
    const folded = bodiesFor(tabletCss, `${TABLET} .shell.tablet.rail-folded`).join(";");
    expect(open).toMatch(/grid-template-columns:[^;]*\b224px\b/);
    expect(folded).toMatch(/grid-template-columns:[^;]*\b76px\b/);
  });

  it("gives the five list-and-detail containers a --pane-list-w list beside the detail", () => {
    const containers = [".split-pane", ".prsplit", ".split", ".msplit", ".skills-body"].map((name) => `${TABLET} ${name}`);
    const grid = rules(tabletCss).filter((rule) => rule.selectors.includes(containers[0]) && rule.body.includes("grid-template-columns"));
    expect(grid).toHaveLength(1);
    expect([...grid[0].selectors].sort()).toEqual([...containers].sort());
    expect(declares(grid[0].body, "grid-template-columns", "var(--pane-list-w) minmax(0, 1fr)")).toBe(true);
  });

  it("makes each container one column with .nodetail", () => {
    for (const name of [".split-pane", ".prsplit", ".split", ".msplit", ".skills-body"]) {
      const selector = `${TABLET} ${name}.nodetail`;
      expect(
        bodiesFor(tabletCss, selector).some((body) => declares(body, "grid-template-columns", "minmax(0, 1fr)")),
        selector,
      ).toBe(true);
    }
  });

  it("drops the list's divider when a wired screen's detail is closed, in the rule that does it for Inbox", () => {
    const divider = rules(tabletCss).find((rule) => rule.selectors.includes(`${TABLET} .split-pane.nodetail .split-pane-list`));
    expect(divider, "the closed Inbox divider rule").toBeTruthy();
    expect(declares(divider?.body ?? "", "border-right", "0")).toBe(true);
    for (const selector of [
      `${TABLET} .split.nodetail .roster`,
      `${TABLET} .msplit.nodetail .mslist`,
      `${TABLET} .skills-body.nodetail .skills-roster`,
    ]) {
      expect(divider?.selectors ?? [], selector).toContain(selector);
    }
  });

  it("makes --pane-list-w 340px, and 360px inside the one (min-width: 1000px) query, which holds nothing else", () => {
    const plain = tabletCss.replace(/\/\*[\s\S]*?\*\//g, "");
    const wide = /@media\s*\(min-width:\s*1000px\)\s*\{((?:[^{}]*\{[^{}]*\})*)[^{}]*\}/.exec(plain);
    expect(wide, "a (min-width: 1000px) block").not.toBeNull();
    const inside = rules(wide?.[1] ?? "");
    expect(inside).toHaveLength(1);
    expect(inside[0].selectors).toEqual([TABLET]);
    expect(inside[0].body.trim().replace(/;$/, "")).toMatch(/^--pane-list-w:\s*360px$/);
    const outside = plain.replace(wide?.[0] ?? "", "");
    const tokens = bodiesFor(outside, TABLET).join(";");
    expect(declares(tokens.split(";").find((part) => part.includes("--pane-list-w")) ?? "", "--pane-list-w", "340px")).toBe(true);
  });

  it("shows a pull request's list and detail together, whatever the window's width", () => {
    expect(bodiesFor(tabletCss, `${TABLET} .prsplit .prlist`).some((body) => declares(body, "display", "flex"))).toBe(true);
    expect(bodiesFor(tabletCss, `${TABLET} .prsplit .prdetail`).some((body) => declares(body, "display", "flex"))).toBe(true);
  });

  it("lays an open task beside the board, the board --pane-list-w wide", () => {
    const work = `${TABLET} .tasks-screen > .tasks-work:has(> .side-panel.docked)`;
    expect(bodiesFor(tabletCss, work).some((body) => declares(body, "flex-direction", "row"))).toBe(true);
    expect(bodiesFor(tabletCss, `${work} > :not(.side-panel)`).some((body) => declares(body, "width", "var(--pane-list-w)"))).toBe(true);
  });

  it("makes every form but Link tasks a tall centred sheet: min(720px, 94vw) wide, 92% tall above the keyboard", () => {
    const body = bodiesFor(tabletCss, `${TABLET} dialog.settings-dialog:not(.link-tasks-dialog)`).join(";");
    for (const [property, value] of [
      ["width", "min(720px, 94vw)"],
      ["height", "calc(92% - var(--keyboard-h))"],
      ["inset", "4% 0 auto 0"],
      ["max-height", "none"],
      ["border-radius", "var(--r-lg)"],
    ]) {
      expect(body.split(";").some((part) => declares(part, property, value)), `${property}: ${value}`).toBe(true);
    }
  });

  it("is imported after the phone sheets", () => {
    const at = mainTsx.indexOf("./tablet.css");
    expect(at, "main.tsx imports ./tablet.css").toBeGreaterThan(-1);
    expect(at).toBeGreaterThan(mainTsx.indexOf("./phone.cost.css"));
  });
});

describe("the sheet on a tablet", () => {
  it("is a centred card: min(560px, 92vw) wide, 8% from the top, at most 84% tall, rounded, no home-indicator padding", () => {
    const body = bodiesFor(sheetCss, `${TABLET} .bottom-sheet`).join(";");
    for (const [property, value] of [
      ["width", "min(560px, 92vw)"],
      ["inset", "8% 0 auto 0"],
      ["max-height", "calc(84% - var(--keyboard-h))"],
      ["padding", "0"],
      ["border-radius", "var(--r-lg)"],
    ]) {
      expect(body.split(";").some((part) => declares(part, property, value)), `${property}: ${value}`).toBe(true);
    }
  });

  it("keeps the phone's sheet clear of the home indicator", () => {
    expect(bodiesFor(sheetCss, ".bottom-sheet").some((body) => body.includes("var(--safe-bottom)"))).toBe(true);
  });
});
