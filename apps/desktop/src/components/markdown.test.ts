import { Editor } from "@tiptap/core";
import { afterAll, describe, expect, it } from "vitest";
import { editorMarkdown, markdownExtensions } from "./markdown";

const editor = new Editor({ extensions: markdownExtensions() });
afterAll(() => editor.destroy());

/** Markdown in, markdown out, through the editor's own reader. Not through
 *  `normalizeMarkdown`: its `trim()` would hide a trailing newline. */
function roundTrip(markdown: string): string {
  editor.commands.setContent(markdown, { emitUpdate: false });
  return editorMarkdown(editor);
}

const TABLE = "| a | b |\n| --- | --- |\n| 1 | 2 |";

describe("markdown round trip", () => {
  it.each([
    ["a tight task list", "- [ ] one\n- [x] two\n- [ ] three"],
    ["a nested task list", "- [ ] one\n  - [x] sub\n  - [ ] sub2\n- [ ] three"],
    ["bullets inside a task", "- [ ] one\n  - a\n  - b\n- [ ] three"],
    ["a loose task list", "- [ ] one\n\n- [ ] two"],
    ["a task list between paragraphs", "intro\n\n- [ ] one\n- [x] two\n\noutro"],
    ["a table alone", TABLE],
    ["a table last after a paragraph", `before\n\n${TABLE}`],
    ["a table followed by a paragraph", `${TABLE}\n\nafter`],
    [
      "a whole description",
      `# T\n\ntext\n\n- [ ] one\n- [x] two\n\n${TABLE}\n\n\`\`\`rs\nfn x() {}\n\`\`\`\n\n> q\n\n![a](b.png) \`c<d>\``,
    ],
    ["a nested bullet list", "- one\n  - a\n  - b\n- two"],
    ["an ordered list", "1. one\n2. two"],
    ["a code block", "```\ncode\n```"],
  ])("keeps %s unchanged", (_name, markdown) => {
    expect(roundTrip(markdown)).toBe(markdown);
  });

  it.each([
    ["star bullets", "* one\n* two"],
    ["a trailing newline", "hello\n"],
    ["a task item with a second paragraph", "- [ ] one\n\n  more\n- [ ] two"],
  ])("settles %s after one pass", (_name, markdown) => {
    const once = roundTrip(markdown);
    expect(roundTrip(once)).toBe(once);
  });

  it.each([
    ["a table", TABLE],
    ["a paragraph", "hello\n"],
    ["a task list", "- [ ] one\n- [x] two"],
  ])("never ends the output in a newline after %s", (_name, markdown) => {
    expect(roundTrip(markdown)).not.toMatch(/\n$/);
  });
});
