import { describe, expect, it } from "vitest";

// The editor (TipTap, ProseMirror, markdown-it) is about 620 kB and loads lazily
// through `components/prose.tsx`. One static import of it from anywhere else puts
// all of that back in the first screen's script, and nothing else would notice:
// the app and every other test keep working.

const sources = import.meta.glob<string>("./**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
});

/** The files that make up the lazy side; they may import the editor directly. */
const LAZY_SIDE = new Set([
  "./RichText.tsx",
  "./metaLine.ts",
  "./components/markdown.ts",
  "./components/MarkdownView.tsx",
  "./components/MentionEditor.tsx",
  "./components/Transcript.tsx",
  "./components/TranscriptRows.tsx",
  "./components/WorkflowText.tsx",
]);

const HEAVY_IMPORT =
  /^import (?!type )[^;]*? from "(@tiptap\/[^"]*|tiptap-markdown|[./]*(?:components\/)?(?:RichText|MentionEditor|MarkdownView|Transcript|WorkflowText|markdown|metaLine))";/m;

function isEntrySide(path: string) {
  return !/\.test\.tsx?$/.test(path) && !path.startsWith("./test/") && !LAZY_SIDE.has(path);
}

describe("the entry bundle", () => {
  it("recognises the imports that would pull the editor in, and only those", () => {
    expect(HEAVY_IMPORT.test('import MarkdownView from "./components/MarkdownView";')).toBe(true);
    expect(HEAVY_IMPORT.test('import { Editor } from "@tiptap/react";')).toBe(true);
    expect(HEAVY_IMPORT.test('import MentionEditor, { type MentionCandidate } from "./MentionEditor";')).toBe(true);
    expect(HEAVY_IMPORT.test('import {\n  normalizeMarkdown,\n} from "../components/markdown";')).toBe(true);
    expect(HEAVY_IMPORT.test('import type { MentionCandidate } from "./MentionEditor";')).toBe(false);
    expect(HEAVY_IMPORT.test('const { normalizeMarkdown } = await import("../components/markdown");')).toBe(false);
    expect(HEAVY_IMPORT.test('import { RichText } from "../components/prose";')).toBe(false);
  });

  it("has no static import of the editor outside the lazy side", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(20);
    const offenders = Object.entries(sources)
      .filter(([path, text]) => isEntrySide(path) && HEAVY_IMPORT.test(text))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});
