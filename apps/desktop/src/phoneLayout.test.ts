/**
 * Layout rules of the phone screens and of the board's cards, checked as
 * stylesheet text: jsdom neither lays out nor scrolls. The phone's rules may
 * sit in `phone.css` or in `phone.<screen>.css` beside it, so every one of
 * those sheets is read; component sheets are read through a glob too, so a
 * sheet that does not exist yet fails its own checks and not the others.
 */
import { describe, expect, it } from "vitest";
import css from "./styles.css?raw";

const phoneSheets = import.meta.glob<string>("./phone*.css", { query: "?raw", import: "default", eager: true });
const phoneCss = Object.values(phoneSheets).join("\n");
const componentSheets = import.meta.glob<string>("./components/*.css", { query: "?raw", import: "default", eager: true });
const rawSheet = (name: string) => componentSheets[`./components/${name}.css`] ?? "";
/** A component's sheet as text; an empty one means it is missing or Vitest was not told to keep it. */
function sheet(name: string): string {
  const text = rawSheet(name);
  expect(text.trim().length, `components/${name}.css read as text (see css.include in vitest.config.ts)`).toBeGreaterThan(0);
  return text;
}
const onePane = import.meta.glob<{ PR_ONE_PANE: number }>("./onePane.ts", { eager: true })["./onePane.ts"];

const PHONE = '[data-device="phone"]';

interface Rule {
  selectors: string[];
  body: string;
}

/** Splits a selector list on its top-level commas only, so `:is(a, b)` stays whole. */
function splitSelectors(list: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let current = "";
  for (const char of list) {
    if (char === "(") depth += 1;
    if (char === ")") depth -= 1;
    if (char === "," && depth === 0) {
      parts.push(current);
      current = "";
    } else current += char;
  }
  parts.push(current);
  return parts.map((part) => part.trim().replace(/\s+/g, " ")).filter(Boolean);
}

function rules(text: string): Rule[] {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({ selectors: splitSelectors(match[1]), body: match[2] }));
}

/** Bodies of the rules that list exactly `selector`. */
const bodiesFor = (text: string, selector: string) =>
  rules(text).filter((rule) => rule.selectors.includes(selector)).map((rule) => rule.body);

/** Bodies of the phone rules whose selector is scoped to the phone and ends with `tail`. */
const phoneBodies = (tail: string) =>
  rules(phoneCss)
    .filter((rule) => rule.selectors.some((selector) => selector.startsWith(PHONE) && (selector === `${PHONE} ${tail}` || selector.endsWith(` ${tail}`))))
    .map((rule) => rule.body);

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property}:\\s*${value.replace(/[()+*.]/g, "\\$&")}\\s*(!important\\s*)?(;|$)`).test(body.trim());
const anyDeclares = (bodies: string[], property: string, value: string) => bodies.some((body) => declares(body, property, value));
const anyMatches = (bodies: string[], pattern: RegExp) => bodies.some((body) => pattern.test(body));

describe("a column's card area scrolls up and down only", () => {
  it("declares overflow-y auto and overflow-x hidden on `.task-col-body`", () => {
    const bodies = bodiesFor(css, ".task-col-body");
    expect(anyDeclares(bodies, "overflow-y", "auto")).toBe(true);
    expect(anyDeclares(bodies, "overflow-x", "hidden")).toBe(true);
  });
});

describe("nothing in a card's meta row is wider than the card", () => {
  const cut = (bodies: string[], name: string) => {
    expect(anyDeclares(bodies, "min-width", "0"), `${name} min-width`).toBe(true);
    expect(anyDeclares(bodies, "overflow", "hidden"), `${name} overflow`).toBe(true);
    expect(anyDeclares(bodies, "text-overflow", "ellipsis"), `${name} text-overflow`).toBe(true);
  };

  it("cuts the merge-order and pull request texts with an ellipsis", () => {
    cut(bodiesFor(css, ".task-order"), ".task-order");
    cut(bodiesFor(css, ".task-pr"), ".task-pr");
  });

  it("cuts the blocked chip with an ellipsis on one line, and lets it shrink", () => {
    const bodies = bodiesFor(sheet("SubTaskBlocked"), ".sub-blocked");
    cut(bodies, ".sub-blocked");
    expect(anyDeclares(bodies, "white-space", "nowrap")).toBe(true);
    expect(anyDeclares(bodies, "flex", "0 1 auto")).toBe(true);
  });

  it("lets the sub-task marker shrink, its tick bar being what is cut", () => {
    const marker = sheet("SubTaskMarker");
    const submark = bodiesFor(marker, ".submark");
    expect(anyDeclares(submark, "min-width", "0")).toBe(true);
    expect(anyDeclares(submark, "flex", "0 1 auto")).toBe(true);
    const bar = bodiesFor(marker, ".sm-bar");
    expect(anyDeclares(bar, "min-width", "0")).toBe(true);
    expect(anyDeclares(bar, "overflow", "hidden")).toBe(true);
    expect(anyDeclares(bar, "flex", "0 1 auto")).toBe(true);
  });

  it("makes no item of the row `flex: none` but the key, priority, due date, run dot and avatar", () => {
    const mayShrink: [string, string][] = [
      [css, ".task-order"],
      [css, ".task-pr"],
      [css, ".task-cancelled"],
      [sheet("SubTaskBlocked"), ".sub-blocked"],
      [sheet("SubTaskMarker"), ".submark"],
      [sheet("SubTaskMarker"), ".sm-bar"],
    ];
    for (const [text, selector] of mayShrink) {
      for (const body of bodiesFor(text, selector)) expect(declares(body, "flex", "none"), selector).toBe(false);
    }
  });
});

describe("the phone board shows one column at a time", () => {
  it("is a row that scrolls sideways and snaps", () => {
    const board = phoneBodies(".task-board");
    expect(anyDeclares(board, "display", "flex")).toBe(true);
    expect(anyDeclares(board, "overflow-x", "auto")).toBe(true);
    expect(anyDeclares(board, "scroll-snap-type", "x mandatory")).toBe(true);
  });

  it("snaps each column at its start, a column being most of the screen wide", () => {
    const column = phoneBodies(".task-col");
    expect(anyDeclares(column, "scroll-snap-align", "start")).toBe(true);
    expect(anyDeclares(column, "flex", "0 0 min(82%, 320px)")).toBe(true);
  });
});

describe("a pull request's detail on a phone", () => {
  it("covers the screen, the tab bar included", () => {
    const detail = phoneBodies(".prsplit.showdetail .prdetail");
    expect(anyDeclares(detail, "position", "fixed")).toBe(true);
    expect(anyDeclares(detail, "inset", "0")).toBe(true);
    expect(anyMatches(detail, /var\(--safe-top\)/)).toBe(true);
  });

  it("uses one width for Back's registration and the stylesheet's one-pane layout", () => {
    expect(onePane, "src/onePane.ts").toBeTruthy();
    const widths = [...css.matchAll(/@media\s*\(max-width:\s*(\d+)px\)\s*\{\s*\.prsplit\s*\{/g)].map((match) => Number(match[1]));
    expect(widths).toEqual([onePane?.PR_ONE_PANE]);
  });
});

describe("Cost on a phone is one scrolling column", () => {
  it("puts the paired panels and the budget in one column", () => {
    for (const tail of [".cost-two-columns", ".cost-budget"]) {
      expect(anyMatches(phoneBodies(tail), /grid-template-columns:\s*(minmax\(0,\s*1fr\)|1fr)\s*(;|$)/), tail).toBe(true);
    }
  });

  it("has nothing wider than a phone outside a `.cost-scroll`", () => {
    const wide = rules(css).flatMap((rule) =>
      rule.selectors
        .filter((selector) => selector.includes(".cost-") && !selector.includes(".cost-scroll"))
        .filter(() => [...rule.body.matchAll(/(^|[;\s])min-width:\s*(\d+)px/g)].some((match) => Number(match[2]) > 320))
        .map((selector) => selector),
    );
    expect(wide).toContain(".cost-scatter");
    for (const selector of wide) expect(anyDeclares(phoneBodies(selector), "min-width", "0"), selector).toBe(true);
  });
});

describe("Lumi on a phone", () => {
  it("fills the screen with no border, corners or shadow", () => {
    const panel = phoneBodies(".as-panel");
    expect(anyDeclares(panel, "inset", "0")).toBe(true);
    expect(anyDeclares(panel, "border-radius", "0")).toBe(true);
    expect(anyMatches(panel, /(^|[;\s])border:\s*0/)).toBe(true);
    expect(anyMatches(panel, /box-shadow:\s*none/)).toBe(true);
    expect(anyMatches(panel, /var\(--safe-top\)/)).toBe(true);
  });
});

describe("the new components' phone sheets", () => {
  it("dock the bottom sheet to the bottom, full width, above the home indicator", () => {
    const text = sheet("Sheet");
    const bottom = bodiesFor(text, ".bottom-sheet");
    expect(bottom.length).toBeGreaterThan(0);
    expect(anyMatches(bottom, /var\(--safe-bottom\)/)).toBe(true);
    expect(anyMatches(bottom, /border-(radius:\s*var\(--r-lg\)\s+var\(--r-lg\)\s+0\s+0|top-left-radius:\s*var\(--r-lg\))/)).toBe(true);
    expect(bodiesFor(text, ".bottom-sheet::backdrop").some((body) => declares(body, "background", "var(--scrim)"))).toBe(true);
  });

  it("do not reuse the `.sheet` class", () => {
    for (const name of ["Sheet", "TaskTools", "SubTaskSheet"]) {
      for (const rule of rules(rawSheet(name))) for (const selector of rule.selectors) expect(selector, name).not.toMatch(/(^|\s)\.sheet\b/);
    }
  });
});

/** Bodies of the rules in `text` that list exactly `selector` (whitespace folded). */
const exactBodies = (text: string, selector: string) => bodiesFor(text, selector.replace(/\s+/g, " "));
/** The whole text of every `@media (prefers-reduced-motion: reduce)` block. */
const reducedMotion = (text: string) =>
  [...text.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/@media\s*\(\s*prefers-reduced-motion:\s*reduce\s*\)\s*\{((?:[^{}]*\{[^{}]*\})*)[^{}]*\}/g)]
    .map((match) => match[1])
    .join("\n");

describe("the tab bar and the Lumi button sit 28 points from the bottom edge, above a banner", () => {
  it("defines --banner-h, --tabbar-gap, --tabbar-bottom and --tabbar-clear on the phone, the safe area left out", () => {
    const root = exactBodies(phoneCss, PHONE);
    expect(anyDeclares(root, "--banner-h", "0px")).toBe(true);
    expect(anyDeclares(root, "--tabbar-gap", "28px")).toBe(true);
    expect(anyDeclares(root, "--tabbar-bottom", "calc(var(--tabbar-gap) + var(--banner-h))")).toBe(true);
    expect(anyDeclares(root, "--tabbar-clear", "calc(var(--tabbar-h) + var(--tabbar-gap) + var(--s4) + var(--banner-h))")).toBe(true);
    expect(anyMatches(root, /--tabbar-bottom:[^;]*--safe-bottom/)).toBe(false);
    expect(anyMatches(root, /--tabbar-clear:[^;]*--safe-bottom/)).toBe(false);
  });

  it("raises --banner-h while a banner shows and the keyboard is down", () => {
    const raised = exactBodies(phoneCss, `${PHONE}:not([data-keyboard]):has(.conn-banner)`);
    expect(anyDeclares(raised, "--banner-h", "max(var(--h-tap), calc(var(--h-compact) + var(--safe-bottom)))")).toBe(true);
  });

  it("puts the tab bar and the Lumi button at --tabbar-bottom, moving with a transition", () => {
    const bar = bodiesFor(sheet("TabBar"), ".tab-bar");
    expect(anyDeclares(bar, "bottom", "var(--tabbar-bottom)")).toBe(true);
    expect(anyDeclares(bar, "transition", "bottom var(--t-med) ease")).toBe(true);
    const pill = phoneBodies(".as-pill");
    expect(anyDeclares(pill, "bottom", "var(--tabbar-bottom)")).toBe(true);
    expect(anyDeclares(pill, "transition", "bottom var(--t-med) ease")).toBe(true);
    for (const body of [...bar, ...pill]) expect(body).not.toMatch(/bottom:[^;]*--safe-bottom/);
  });

  it("turns the transition off for reduced motion", () => {
    expect(reducedMotion(sheet("TabBar"))).toMatch(/\.tab-bar\s*\{[^}]*transition:\s*none/);
    expect(reducedMotion(phoneCss)).toMatch(/\.as-pill\s*\{[^}]*transition:\s*none/);
  });

  it("hides the banner with the bar and the Lumi button while the keyboard is up", () => {
    const hidden = rules(phoneCss).filter((rule) => rule.selectors.includes(`${PHONE}[data-keyboard] .tab-bar`));
    expect(hidden.length).toBeGreaterThan(0);
    for (const tail of [".tab-bar", ".as-pill", ".conn-banner"]) {
      expect(hidden.some((rule) => rule.selectors.includes(`${PHONE}[data-keyboard] ${tail}`) && declares(rule.body, "display", "none")), tail).toBe(true);
    }
  });
});

describe("the connection banner on a phone", () => {
  const banner = () => sheet("ConnectionBanner");

  it("is one fixed line at the bottom edge, as tall as --banner-h, under the full-screen covers", () => {
    const box = exactBodies(banner(), `${PHONE} .conn-banner`);
    expect(anyDeclares(box, "position", "fixed")).toBe(true);
    expect(anyDeclares(box, "inset", "auto 0 0 0")).toBe(true);
    expect(anyDeclares(box, "z-index", "10")).toBe(true);
    expect(anyDeclares(box, "height", "var(--banner-h)")).toBe(true);
    expect(anyDeclares(box, "padding", "0 var(--s4) var(--safe-bottom)")).toBe(true);
  });

  it("is a line button with no border or background whose text is cut with an ellipsis", () => {
    const line = bodiesFor(banner(), ".conn-banner-line");
    expect(line.length).toBeGreaterThan(0);
    expect(anyMatches(line, /(^|[;\s])border:\s*0/)).toBe(true);
    expect(anyMatches(line, /(^|[;\s])background:\s*(none|transparent)/)).toBe(true);
    expect(anyDeclares(line, "font-size", "var(--fs-sm)")).toBe(true);
    const text = bodiesFor(banner(), ".conn-banner-line span").concat(bodiesFor(banner(), ".conn-banner-line > span"));
    expect(anyDeclares(text, "white-space", "nowrap")).toBe(true);
    expect(anyDeclares(text, "overflow", "hidden")).toBe(true);
    expect(anyDeclares(text, "text-overflow", "ellipsis")).toBe(true);
  });

  it("leaves the shell one row on the phone", () => {
    const shell = exactBodies(banner(), `${PHONE} .shell:has(> .conn-banner)`);
    expect(anyMatches(shell, /grid-template-rows:\s*(minmax\(0,\s*1fr\)|1fr)\s*(;|$)/)).toBe(true);
  });
});

describe("the board runs under the tab bar to the bottom edge", () => {
  it("leaves no clearance on the board, and gives it to each column's scroller", () => {
    expect(anyDeclares(phoneBodies(".task-board"), "padding", "var(--s2) var(--s4) 0")).toBe(true);
    expect(anyMatches(phoneBodies(".task-board"), /--tabbar-clear/)).toBe(false);
    const body = phoneBodies(".task-col-body");
    expect(anyDeclares(body, "padding-bottom", "var(--tabbar-clear)")).toBe(true);
    expect(anyMatches(body, /border-radius:\s*var\(--r-lg\)/)).toBe(false);
    expect(anyDeclares(phoneBodies(".task-col"), "border-radius", "var(--r-lg) var(--r-lg) 0 0")).toBe(true);
  });
});

describe("the project pill on a phone", () => {
  it("caps the chosen value at 140 points", () => {
    const pill = sheet("FilterPill");
    const capped = exactBodies(pill, `${PHONE} .fpill .sel-value`);
    const named = /--pill-max:\s*140px/.test(phoneCss) ? "var(--pill-max)" : "140px";
    expect(anyDeclares(capped, "max-width", named), `max-width: ${named}`).toBe(true);
  });
});

describe("a pushed detail keeps Back above what scrolls", () => {
  const split = () => sheet("SplitPane");

  it("does not scroll itself, and keeps only the safe top as padding", () => {
    const pushed = exactBodies(split(), `${PHONE} .split-pane-detail.pushed`);
    expect(anyDeclares(pushed, "overflow", "hidden")).toBe(true);
    expect(anyMatches(pushed, /overflow-y:\s*auto/)).toBe(false);
    expect(anyDeclares(pushed, "padding", "var(--safe-top) 0 0")).toBe(true);
  });

  it("keeps Back's row its own height", () => {
    expect(anyDeclares(exactBodies(split(), `${PHONE} .split-pane-nav`), "flex", "none")).toBe(true);
  });

  it("scrolls the detail in `.split-pane-scroll`, clear of the home indicator", () => {
    const scroll = bodiesFor(split(), ".split-pane-scroll").concat(exactBodies(split(), `${PHONE} .split-pane-scroll`));
    expect(anyDeclares(scroll, "display", "flex")).toBe(true);
    expect(anyDeclares(scroll, "flex-direction", "column")).toBe(true);
    expect(anyDeclares(scroll, "flex", "1 1 0")).toBe(true);
    expect(anyDeclares(scroll, "min-height", "0")).toBe(true);
    expect(anyDeclares(scroll, "overflow-y", "auto")).toBe(true);
    expect(anyDeclares(scroll, "padding-bottom", "var(--safe-bottom)")).toBe(true);
  });
});
