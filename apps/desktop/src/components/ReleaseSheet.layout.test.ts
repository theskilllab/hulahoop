/**
 * The New release sheet's layout, checked as stylesheet text: jsdom does no
 * layout, so what keeps the sheet from scrolling sideways is asserted on the
 * rules themselves.
 */
import { describe, expect, it } from "vitest";
import css from "../styles.css?raw";
import sheetCss from "./ReleaseSheet.css?raw";
import tasksCss from "./ReleaseTasks.css?raw";

interface Rule {
  selectors: string[];
  body: string;
}

/** The flat rules of a sheet, comments left out. */
function rulesOf(text: string): Rule[] {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({
    selectors: match[1]
      .split(",")
      .map((part) => part.trim().replace(/\s+/g, " "))
      .filter(Boolean),
    body: match[2],
  }));
}

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property.replace(/-/g, "\\-")}:\\s*${value.replace(/[()+*.%]/g, "\\$&")}\\s*(;|$)`).test(body.trim());

/** Whether some rule for `selector` in `text` declares `property: value`. */
const ruleDeclares = (text: string, selector: string, property: string, value: string) =>
  rulesOf(text).some((rule) => rule.selectors.includes(selector) && declares(rule.body, property, value));

const MINMAX = "minmax(0, 1fr)";

describe("the release sheet's stylesheets", () => {
  it("are read as text (css.include in vitest.config.ts)", () => {
    expect(sheetCss.trim().length, "ReleaseSheet.css").toBeGreaterThan(0);
    expect(tasksCss.trim().length, "ReleaseTasks.css").toBeGreaterThan(0);
  });

  it("keeps the task list in a 160px box that scrolls only up and down", () => {
    expect(ruleDeclares(tasksCss, ".rel-task-list", "max-height", "160px")).toBe(true);
    expect(ruleDeclares(tasksCss, ".rel-task-list", "overflow-y", "auto")).toBe(true);
    expect(ruleDeclares(tasksCss, ".rel-task-list", "overflow-x", "hidden")).toBe(true);
  });

  it("gives the task list a column no wider than the sheet", () => {
    expect(ruleDeclares(tasksCss, ".rel-tasks", "grid-template-columns", MINMAX)).toBe(true);
  });

  it("cuts a task title off on one line with an ellipsis", () => {
    for (const [property, value] of [
      ["white-space", "nowrap"],
      ["overflow", "hidden"],
      ["text-overflow", "ellipsis"],
      ["min-width", "0"],
    ]) {
      expect(ruleDeclares(tasksCss, ".rel-task-title", property, value), `${property}: ${value}`).toBe(true);
    }
  });

  it("keeps the sheet's own column no wider than the sheet", () => {
    expect(ruleDeclares(sheetCss, ".rel-sheet .settings-content", "grid-template-columns", MINMAX)).toBe(true);
  });

  it("gives Version 160px and Name the rest of the row", () => {
    expect(ruleDeclares(sheetCss, ".rel-sheet-ident", "grid-template-columns", `160px ${MINMAX}`)).toBe(true);
  });

  it("splits Repository and Target into two equal halves", () => {
    expect(ruleDeclares(sheetCss, ".rel-sheet-place", "grid-template-columns", `${MINMAX} ${MINMAX}`)).toBe(true);
  });

  it("colours the task and pre-release checkboxes with the accent", () => {
    expect(ruleDeclares(tasksCss, ".rel-task input", "accent-color", "var(--accent)")).toBe(true);
    expect(ruleDeclares(sheetCss, ".rel-sheet-check input", "accent-color", "var(--accent)")).toBe(true);
  });

  it("boxes the notes editor with the theme's shared rule, not a second copy", () => {
    expect(ruleDeclares(css, ".richtext", "background", "var(--bg)")).toBe(true);
    expect(ruleDeclares(css, ".richtext", "border", "1px solid var(--line)")).toBe(true);
    expect(sheetCss).not.toMatch(/\.richtext/);
  });

  it("leaves the New milestone dialog's pair rule as it is, and no longer uses it", () => {
    const pair = rulesOf(css).filter((rule) => rule.selectors.includes(".new-milestone-pair"));
    expect(pair.map((rule) => rule.body.trim())).toEqual([
      "display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: var(--s3);",
    ]);
    expect(sheetCss).not.toMatch(/new-milestone-pair/);
    expect(tasksCss).not.toMatch(/new-milestone-pair/);
  });
});
