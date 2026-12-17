/**
 * A pull request's detail on a phone, checked as stylesheet text: what the
 * measuring check in WebKitGTK cannot see. iOS enlarges text in blocks wider
 * than the screen, and WebKitGTK never does, so only this text check (and a
 * device) shows the diff is kept at its own size. Keeping every new rule
 * scoped to the phone is what leaves the desktop and iPad views as they are.
 */
import { describe, expect, it } from "vitest";
import css from "./styles.css?raw";
import phoneCss from "./phone.css?raw";
import phonePullsCss from "./phone.pulls.css?raw";

const componentSheets = import.meta.glob<string>("./components/*.css", { query: "?raw", import: "default", eager: true });
const diffViewCss = componentSheets["./components/DiffView.css"] ?? "";

const PHONE = '[data-device="phone"]';

interface Rule {
  selectors: string[];
  body: string;
}

/** Splits a selector list on its top-level commas, so `:is(a, b)` stays whole. */
function selectorList(list: string): string[] {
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

/** The flat rules of a sheet, comments left out. */
function rulesOf(text: string): Rule[] {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({ selectors: selectorList(match[1]), body: match[2] }));
}

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property.replace(/-/g, "\\-")}:\\s*${value.replace(/[()+*.%]/g, "\\$&")}\\s*(;|$)`).test(body.trim());

describe("the diff's phone sheet", () => {
  it("exists and is read as text (css.include in vitest.config.ts)", () => {
    expect(diffViewCss.trim().length, "components/DiffView.css").toBeGreaterThan(0);
  });

  it("scopes every rule to the phone, so the desktop and iPad diff do not change", () => {
    const unscoped = rulesOf(diffViewCss).flatMap((rule) => rule.selectors).filter((selector) => !selector.startsWith(PHONE));
    expect(unscoped).toEqual([]);
  });

  it("keeps iOS from enlarging the diff's code", () => {
    const bodies = rulesOf(diffViewCss)
      .filter((rule) => rule.selectors.includes(`${PHONE} .diff-code`))
      .map((rule) => rule.body);
    expect(bodies.some((body) => declares(body, "-webkit-text-size-adjust", "100%")), "-webkit-text-size-adjust: 100%").toBe(true);
    expect(bodies.some((body) => declares(body, "text-size-adjust", "100%")), "text-size-adjust: 100%").toBe(true);
  });

  it("switches inflation off nowhere else", () => {
    for (const [name, text] of [
      ["styles.css", css],
      ["phone.css", phoneCss],
      ["phone.pulls.css", phonePullsCss],
    ]) {
      expect(text, name).not.toMatch(/text-size-adjust/);
    }
  });
});

describe("the pull requests' phone sheet", () => {
  it("scopes every rule to the phone", () => {
    const unscoped = rulesOf(phonePullsCss).flatMap((rule) => rule.selectors).filter((selector) => !selector.startsWith(PHONE));
    expect(unscoped).toEqual([]);
  });

  it("re-values the badge height in the pull request's header only", () => {
    const head = rulesOf(phonePullsCss).filter((rule) => rule.selectors.includes(`${PHONE} .pr-head`));
    expect(head.some((rule) => declares(rule.body, "--h-chip", "24px"))).toBe(true);
  });
});

describe("the phone's tap floor", () => {
  const floor = rulesOf(phoneCss)
    .flatMap((rule) => rule.selectors)
    .find((selector) => selector.startsWith(`${PHONE} :is(button)`));

  it("leaves out the pull request's badge, buttons and diff controls, which keep a tap area of their own", () => {
    expect(floor, "the tap-floor selector").toBeDefined();
    for (const left of [":not(.pr-cluster > .chip)", ":not(.pr-actions .btn)", ":not(.diff-show)", ":not(.diff-fold)", ":not(.diff-cbtn)"]) {
      expect(floor, left).toContain(left);
    }
  });

  it("still leaves out the connection banner's line", () => {
    expect(floor).toContain(":not(.conn-banner-line)");
  });
});

describe("the hunk row's colour", () => {
  it("is a token in every theme block that has the diff's colours", () => {
    const themes = rulesOf(css).filter((rule) => /--del-bg\s*:/.test(rule.body));
    expect(themes.length).toBe(9);
    const missing = themes.filter((rule) => !/--hunk-bg\s*:\s*#[0-9a-fA-F]{6}\s*;/.test(rule.body)).map((rule) => rule.selectors.join(", "));
    expect(missing).toEqual([]);
  });
});
