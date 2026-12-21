/**
 * The server the measuring check's app talks to: each top-level field of a
 * GraphQL document is answered from a table of invented content, shaped to
 * stress the layout (long titles, many rows, a parent with sub-tasks).
 *
 * A field with no fixture is reported by name and fails the check, so a new
 * query cannot render an error screen that happens to fit.
 */
import { FIXTURES } from "./data";

/** The iPhone frame the check lays the app out in, in CSS pixels. */
export const MEASURE_SCREEN = { width: 390, height: 844 };
/** The prototype's iPhone safe areas; WebKitGTK reports none. */
export const MEASURE_SAFE_AREA = { top: 47, bottom: 34 };
/** The prototype's iPad safe areas: a status bar on top and no home indicator. */
export const MEASURE_TABLET_SAFE_AREA = { top: 24, bottom: 0 };

/** One top-level field: the key its answer goes under, and the field asked. */
interface RootField {
  key: string;
  name: string;
}

/** The top-level fields of the first operation in `query`. */
export function rootFields(query: string): RootField[] {
  const text = query.replace(/#[^\n]*/g, "");
  const open = text.indexOf("{");
  const fields: RootField[] = [];
  let depth = 0;
  let parens = 0;
  let index = open;
  while (index < text.length) {
    const char = text[index];
    if (char === "(") parens += 1;
    else if (char === ")") parens -= 1;
    else if (parens === 0 && char === "{") depth += 1;
    else if (parens === 0 && char === "}") {
      depth -= 1;
      if (depth === 0) break;
    } else if (depth === 1 && parens === 0 && /[A-Za-z_]/.test(char)) {
      const match = /^([A-Za-z_]\w*)\s*(?::\s*([A-Za-z_]\w*))?/.exec(text.slice(index));
      if (match) {
        fields.push({ key: match[1], name: match[2] ?? match[1] });
        index += match[0].length;
        continue;
      }
    }
    index += 1;
  }
  return fields;
}

/** What a fixture is: a value, or a function of the field's variables. */
export type Fixture = unknown | ((variables: Record<string, unknown>) => unknown);

/** The answer to one document: its data, the fields asked and those no fixture has. */
export interface Answer {
  data: Record<string, unknown>;
  fields: string[];
  missing: string[];
}

/** Answers read over the fixtures, set before the app starts; empty unless a run needs its own. */
let overlay: Record<string, Fixture> = {};

/** Answers `extra`'s fields from `extra` instead of the fixtures, for the rest of the page's life. */
export function overlayFixtures(extra: Record<string, Fixture>): void {
  overlay = { ...overlay, ...extra };
}

/** Answers `query` from the overlay, then the fixtures. */
export function answer(query: string, variables: Record<string, unknown>): Answer {
  const fields = rootFields(query);
  const data: Record<string, unknown> = {};
  const missing: string[] = [];
  for (const field of fields) {
    const table = field.name in overlay ? overlay : FIXTURES;
    if (!(field.name in table)) {
      missing.push(field.name);
      continue;
    }
    const fixture: Fixture = table[field.name];
    data[field.key] = typeof fixture === "function" ? (fixture as (v: Record<string, unknown>) => unknown)(variables) : fixture;
  }
  return { data, fields: fields.map((field) => field.name), missing };
}
