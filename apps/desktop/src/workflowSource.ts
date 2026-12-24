import type { WorkflowSection } from "./api";

/** One status as this screen edits it, before it is written back into the text. */
export interface Editable {
  owner: "human" | "agent";
  /** A person is named on the `Users:` line, alongside any agents. */
  people: boolean;
  agents: string[];
  any: boolean;
  moves: { to: string; when: string }[];
}

const KEYWORDS = /^(users|user|next|when)\s*:/i;

/** The section whose heading is `title`, when the document has one. */
export function sectionOf(sections: WorkflowSection[], title: string): WorkflowSection | undefined {
  return sections.find((section) => section.title === title);
}

/** The metadata lines of the section whose heading is `title`, as line indexes. */
function block(source: string, title: string): { heading: number; start: number; end: number } | null {
  const lines = source.split("\n");
  const heading = lines.findIndex(
    (line) => /^##\s+(.*)$/.exec(line)?.[1]?.trim() === title,
  );
  if (heading === -1) return null;
  let end = heading + 1;
  while (end < lines.length && KEYWORDS.test(lines[end].trim())) end += 1;
  return { heading, start: heading + 1, end };
}

/**
 * The `Users:` line: who handles the status, in one sentence. `human` means a
 * person, a name means that agent, `any` means whichever agent the project binds
 * to the column. A status with no agents is a person's column.
 */
function usersLine(state: Editable): string[] {
  if (state.any) return ["Users: any"];
  const names = [
    ...(state.people ? ["human"] : []),
    ...state.agents.map((name) => `@${name}`),
  ];
  return [`Users: ${names.length ? names.join(", ") : "human"}`];
}

function nextLines(state: Editable): string[] {
  if (state.moves.length === 0) return ["Next: none"];
  return state.moves.map((move) => `Next: ${move.to}${move.when ? ` - ${move.when}` : ""}`);
}

/** Replace one section's metadata, leaving its body and every other line alone. */
export function apply(source: string, title: string, state: Editable): string {
  const spot = block(source, title);
  if (!spot) return source;
  const lines = source.split("\n");
  const written = [...usersLine(state), ...nextLines(state)];
  return [...lines.slice(0, spot.start), ...written, ...lines.slice(spot.end)].join("\n");
}

/** The prose under a section's metadata: everything from the first blank line after it. */
function bodyRange(source: string, title: string): { from: number; to: number } | null {
  const spot = block(source, title);
  if (!spot) return null;
  const lines = source.split("\n");
  let from = spot.end;
  while (from < lines.length && lines[from].trim() === "") from += 1;
  let to = from;
  while (to < lines.length && !/^##\s/.test(lines[to])) to += 1;
  while (to > from && lines[to - 1].trim() === "") to -= 1;
  return { from, to };
}

/**
 * Replace one section's prose, leaving its metadata and every other section alone.
 *
 * This is what lets a rich editor sit above a file whose first lines are machine
 * metadata: markdown goes back exactly where the paragraph was, and `Users:` and
 * `Next:` never travel through a rich document.
 */
export function applyBody(source: string, title: string, markdown: string): string {
  const spot = block(source, title);
  const range = bodyRange(source, title);
  if (!spot || !range) return source;
  const lines = source.split("\n");
  const written = markdown.replace(/\s+$/, "").split("\n").filter((line, i, all) =>
    !(i === all.length - 1 && line === ""),
  );
  const head = lines.slice(0, range.from);
  const tail = lines.slice(range.to);
  const gap = written.length > 0 ? [""] : [];
  const after = tail.length > 0 ? [""] : [];
  return [...head, ...gap, ...written, ...after, ...tail].join("\n");
}

const PEOPLE = new Set(["human", "you", "me", "i", "person", "people", "user", "us"]);

/** A parsed section as the inspector edits it. */
export function editable(section: WorkflowSection): Editable {
  const named = section.agents ?? [];
  const line = section.users ?? [];
  return {
    owner: section.owner === "agent" ? "agent" : "human",
    people: line.some((entry) => PEOPLE.has(entry.toLowerCase())),
    agents: named.filter((name) => name.toLowerCase() !== "any"),
    any: section.anyAgent ?? named.some((name) => name.toLowerCase() === "any"),
    moves: (section.transitions ?? []).map((move) => ({
      to: sectionOfTitle(move.title),
      when: move.when ?? "",
    })),
  };
}

/** The server names a move by its target's title; the document names it the same way. */
function sectionOfTitle(title: string): string {
  return title;
}
