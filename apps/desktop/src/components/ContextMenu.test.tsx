import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import globalCss from "../styles.css?raw";
import ContextMenu, { type MenuItem } from "./ContextMenu";

// Contract (plan "long labels in the shared context menu end in an ellipsis"):
// a row is `span.ctx-text > (span.ctx-lead?) + span.ctx-label`, then `kbd?`;
// the lead is never cut, the label shrinks with an ellipsis, and an item's
// `title` is the row's tooltip. jsdom does no layout, so the one-line look is
// pinned by the stylesheet text.

// Read through a glob so a missing stylesheet fails these tests one by one
// instead of the whole file.
const sheets = import.meta.glob<string>("./ContextMenu.css", { query: "?raw", import: "default", eager: true });
const css = () => sheets["./ContextMenu.css"] ?? "";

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

/** Every declaration body of the rules that list `selector`, joined. */
const bodyFor = (sheet: string, selector: string) =>
  rules(sheet)
    .filter((rule) => rule.selectors.includes(selector))
    .map((rule) => rule.body)
    .join(";");

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property}:\\s*${value.replace(/[()]/g, "\\$&")}\\s*(;|$)`).test(body.trim());

const LEAD = "SUB-7 · In progress · Ada · ";
const LONG_TITLE = `Make the invented widget ${"very ".repeat(36)}long`.slice(0, 200);

function open(items: MenuItem[], wide = false) {
  return render(<ContextMenu x={10} y={10} items={items} onClose={() => {}} label="Sub-tasks" wide={wide} />);
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("a long sub-task title (Done when 1)", () => {
  it("is 200 characters in the fixture", () => {
    expect(LONG_TITLE).toHaveLength(200);
  });

  it("puts the full title in the row's tooltip and the label in .ctx-label", () => {
    open([{ lead: LEAD, label: LONG_TITLE, title: LONG_TITLE, onSelect: () => {} }], true);
    const row = screen.getByRole("menuitem");
    expect(row.getAttribute("title")).toBe(LONG_TITLE);
    expect(row.querySelector(".ctx-text .ctx-label")?.textContent).toBe(LONG_TITLE);
  });

  it("has no title attribute when the item has none", () => {
    open([{ lead: LEAD, label: "Short", onSelect: () => {} }]);
    expect(screen.getByRole("menuitem").hasAttribute("title")).toBe(false);
  });

  it("keeps the row's text and accessible name the whole line", () => {
    open([{ lead: LEAD, label: LONG_TITLE, title: LONG_TITLE, onSelect: () => {} }]);
    const row = screen.getByRole("menuitem", { name: `${LEAD}${LONG_TITLE}`.trim() });
    expect(row.textContent).toBe(`${LEAD}${LONG_TITLE}`);
  });

  it("the label clips with an ellipsis and may shrink below its text", () => {
    const body = bodyFor(css(), ".ctx-label");
    expect(declares(body, "overflow", "hidden")).toBe(true);
    expect(declares(body, "text-overflow", "ellipsis")).toBe(true);
    expect(declares(body, "min-width", "0")).toBe(true);
  });

  it("the text stays on one line and may shrink inside the row", () => {
    const body = bodyFor(css(), ".ctx-text");
    expect(declares(body, "white-space", "pre")).toBe(true);
    expect(declares(body, "min-width", "0")).toBe(true);
  });

  it("the menu has a maximum width", () => {
    expect(declares(bodyFor(css(), ".ctx-menu"), "max-width", "min(480px, calc(100vw - 8px))")).toBe(true);
  });

  it("the heading stays on one line with an ellipsis", () => {
    const body = bodyFor(css(), ".ctx-head");
    expect(declares(body, "white-space", "nowrap")).toBe(true);
    expect(declares(body, "overflow", "hidden")).toBe(true);
    expect(declares(body, "text-overflow", "ellipsis")).toBe(true);
  });

  it("the stylesheet is imported by the component", () => {
    const sources = import.meta.glob<string>("./ContextMenu.tsx", { query: "?raw", import: "default", eager: true });
    expect(sources["./ContextMenu.tsx"]).toContain('import "./ContextMenu.css";');
  });
});

describe("the key and status of a long row (Done when 2)", () => {
  it("sit whole in their own .ctx-lead before the label", () => {
    open([{ lead: LEAD, label: LONG_TITLE, title: LONG_TITLE, onSelect: () => {} }]);
    const text = screen.getByRole("menuitem").querySelector(".ctx-text");
    const lead = text?.querySelector(".ctx-lead");
    expect(lead?.textContent).toBe(LEAD);
    expect(lead?.nextElementSibling?.classList.contains("ctx-label")).toBe(true);
  });

  it(".ctx-lead never shrinks and never clips", () => {
    const body = bodyFor(css(), ".ctx-lead");
    expect(declares(body, "flex", "none")).toBe(true);
    expect(body).not.toMatch(/(^|[;\s])overflow\s*:/);
    expect(body).not.toMatch(/text-overflow\s*:/);
  });

  it("the shortcut hint is never cut either", () => {
    const body = bodyFor(css(), ".ctx-menu kbd");
    expect(declares(body, "flex", "none")).toBe(true);
    expect(declares(body, "white-space", "nowrap")).toBe(true);
  });

  it("two rows with the same title and different leads both render without a key clash", () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    open([
      { lead: "SUB-1 · Todo · Unassigned · ", label: "Same title", onSelect: () => {} },
      { lead: "SUB-2 · Todo · Unassigned · ", label: "Same title", onSelect: () => {} },
    ]);
    expect(screen.getAllByRole("menuitem")).toHaveLength(2);
    const keyWarnings = error.mock.calls.filter((call) => String(call[0]).includes("same key"));
    expect(keyWarnings).toEqual([]);
  });
});

describe("a short label (Done when 3)", () => {
  it("renders as today: label then hint, no lead, no tooltip", () => {
    open([{ label: "Open", hint: "↵", onSelect: () => {} }]);
    const row = screen.getByRole("menuitem", { name: /Open/ });
    expect(row.textContent).toBe("Open↵");
    expect(row.querySelector(".ctx-lead")).toBeNull();
    expect(row.querySelector(".ctx-label")?.textContent).toBe("Open");
    expect(row.hasAttribute("title")).toBe(false);
  });

  it("keeps the row height and the menus' minimum widths", () => {
    expect(declares(bodyFor(globalCss, ".ctx-menu button"), "height", "28px")).toBe(true);
    expect(declares(bodyFor(globalCss, ".ctx-menu"), "min-width", "200px")).toBe(true);
    expect(declares(bodyFor(globalCss, ".ctx-menu.wide"), "min-width", "320px")).toBe(true);
  });

  it("the new stylesheet does not redeclare what styles.css sets on the shared selectors", () => {
    for (const selector of [".ctx-menu", ".ctx-menu button", ".ctx-menu kbd", ".ctx-head"]) {
      const shared = bodyFor(globalCss, selector);
      const own = bodyFor(css(), selector);
      for (const match of own.matchAll(/([a-z-]+)\s*:/g)) {
        expect(shared, `${selector} ${match[1]}`).not.toMatch(new RegExp(`(^|[;\\s])${match[1]}\\s*:`));
      }
    }
  });
});
