/**
 * Every script the measuring check sends into the page is constant text; a
 * value reaches the page only as one of the script's `arguments`. A script
 * built from a value is code injection waiting for the wrong value (code
 * scanning alert 37), so this reads every file under `src/measure/` and fails
 * on a script that is a template with `${…}`, a concatenation or a
 * `JSON.stringify`.
 */
import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>("./*.ts", { query: "?raw", import: "default", eager: true });

/** Calls that send their first (or, for `waitFor`, second) argument to the page as a script. */
const SCRIPT_CALL = /\.run(?:Async)?(?:<[^>()]*>)?\(|\bwaitFor\(\s*[\w.]+(?:\(\))?\s*,/g;

/** The text of the argument that starts at `from`, up to its top-level `,` or `)`. */
function argumentAt(text: string, from: number): string {
  let depth = 0;
  let quote: string | null = null;
  for (let index = from; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (char === "\\") index += 1;
      else if (char === quote) quote = null;
      continue;
    }
    if (char === '"' || char === "'" || char === "`") quote = char;
    else if (char === "(" || char === "[" || char === "{") depth += 1;
    else if (char === ")" || char === "]" || char === "}") {
      if (depth === 0) return text.slice(from, index);
      depth -= 1;
    } else if (char === "," && depth === 0) return text.slice(from, index);
  }
  return text.slice(from);
}

/** Whether a script argument is built from a value rather than written out. */
function builtFromValue(script: string): boolean {
  const plain = script.trim();
  if (/^`[\s\S]*\$\{/.test(plain)) return true;
  if (/JSON\.stringify/.test(plain)) return true;
  // A `+` outside the quotes joins text to a value.
  const outsideQuotes = plain.replace(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`/g, '""');
  return /\+/.test(outsideQuotes);
}

/** Every script argument in the measuring check's files, with where it is. */
function scripts(): { where: string; script: string }[] {
  const found: { where: string; script: string }[] = [];
  for (const [file, text] of Object.entries(sources)) {
    for (const match of text.matchAll(SCRIPT_CALL)) {
      const start = match.index! + match[0].length;
      const line = text.slice(0, match.index).split("\n").length;
      found.push({ where: `${file}:${line}`, script: argumentAt(text, start) });
    }
  }
  return found;
}

describe("the measuring check's scripts", () => {
  it("finds the scripts it is meant to read", () => {
    const where = scripts().map((found) => found.where.split(":")[0]);
    expect(where).toContain("./page.ts");
    expect(where).toContain("./frame.measure.test.ts");
  });

  it("tells a built script from a written one", () => {
    expect(builtFromValue("`return ${name}`")).toBe(true);
    expect(builtFromValue('"return " + name')).toBe(true);
    expect(builtFromValue("`return window.__measure.read[${JSON.stringify(name)}](...arguments)`")).toBe(true);
    expect(builtFromValue('"return window.__measure.read[arguments[0]].apply(null, Array.prototype.slice.call(arguments, 1))"')).toBe(false);
    expect(builtFromValue("condition")).toBe(false);
  });

  it("builds no script string from a value under src/measure/", () => {
    const built = scripts()
      .filter((found) => builtFromValue(found.script))
      .map((found) => `${found.where}: ${found.script.trim().slice(0, 100)}`);
    expect(built).toEqual([]);
  });
});
