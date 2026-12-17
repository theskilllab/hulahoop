/**
 * The Inbox detail's sheets, checked as text: the phone's fixes are scoped to
 * the phone, so the Mac and iPad draw every Inbox detail as before. The
 * measuring check (measure/inbox.measure.test.ts) shows what the phone draws.
 */
import { describe, expect, it } from "vitest";

const componentSheets = import.meta.glob<string>("./components/*.css", { query: "?raw", import: "default", eager: true });
const phoneSheets = import.meta.glob<string>("./phone*.css", { query: "?raw", import: "default", eager: true });
const phoneCss = Object.values(phoneSheets).join("\n");

const PHONE = '[data-device="phone"]';

/** A component's sheet as text; an empty one means it is missing or Vitest was not told to keep it. */
function sheet(name: string): string {
  const text = componentSheets[`./components/${name}.css`] ?? "";
  expect(text.trim().length, `components/${name}.css read as text (see css.include in vitest.config.ts)`).toBeGreaterThan(0);
  return text;
}

/** Each rule as its selector list and its declarations, whitespace folded. */
function rules(text: string): { selector: string; body: string }[] {
  const plain = text.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({
    selector: match[1].trim().replace(/\s+/g, " "),
    body: match[2]
      .split(";")
      .map((declaration) => declaration.trim().replace(/\s+/g, " "))
      .filter(Boolean)
      .join("; "),
  }));
}

const unscoped = (text: string) => rules(text).filter((rule) => !rule.selector.startsWith(PHONE));

/** What the Mac and iPad draw: the rules these sheets held before the phone's fixes, and the two that hide the phone's Description heading. */
const OFF_THE_PHONE: Record<string, { selector: string; body: string }[]> = {
  InboxTaskPane: [
    { selector: ".inbox-task", body: "display: grid; align-content: start; gap: var(--s4); max-width: 880px; padding: var(--s5) var(--s6) var(--s6); overflow-y: auto" },
    { selector: ".inbox-task h2", body: "margin: 0; font-size: var(--fs-xl)" },
    { selector: ".inbox-task-head", body: "display: flex; align-items: center; justify-content: space-between; gap: var(--s2)" },
    { selector: ".inbox-task-moves", body: "display: flex; flex-wrap: wrap; gap: var(--s2)" },
  ],
  LumiAskPane: [
    { selector: ".lumi-ask", body: "display: grid; align-content: start; gap: var(--s4); max-width: 880px; padding: var(--s5) var(--s6) var(--s6); overflow-y: auto" },
    { selector: ".lumi-ask h2", body: "margin: 0; font-size: var(--fs-xl)" },
    { selector: ".lumi-ask-head", body: "display: flex; align-items: center; justify-content: space-between; gap: var(--s2)" },
    {
      selector: ".lumi-ask-question",
      body: "display: grid; gap: var(--s2); padding: var(--s3); border-radius: var(--r-md); border-left: 3px solid var(--accent); background: var(--accent-soft)",
    },
    { selector: ".lumi-ask-form", body: "display: grid; gap: var(--s2)" },
  ],
  ProposalPane: [
    { selector: ".proposal-pane-when", body: "font-size: var(--fs-xs)" },
    { selector: ".proposal-pane-reason", body: "margin: 0; color: var(--muted)" },
    { selector: ".proposal-pane-desc", body: "display: contents" },
    { selector: ".proposal-pane-desc > h3", body: "display: none" },
  ],
};

describe("the Inbox detail off the phone", () => {
  it.each(Object.keys(OFF_THE_PHONE))("%s.css adds nothing outside the phone but the Description section's two base rules", (name) => {
    const found = unscoped(sheet(name));
    expect(found).toEqual(expect.arrayContaining(OFF_THE_PHONE[name]));
    expect(found).toHaveLength(OFF_THE_PHONE[name].length);
  });
});

describe("the Inbox detail on the phone", () => {
  const phoneRules = (name: string) => rules(sheet(name)).filter((rule) => rule.selector.startsWith(PHONE));

  it.each([
    ["InboxTaskPane", ".inbox-task"],
    ["LumiAskPane", ".lumi-ask"],
  ])("%s.css gives %s a track that can shrink and 16pt padding on the phone", (name, pane) => {
    const bodies = phoneRules(name)
      .filter((rule) => rule.selector.split(",").some((part) => part.trim() === `${PHONE} ${pane}`))
      .map((rule) => rule.body);
    expect(bodies.some((body) => /grid-template-columns: minmax\(0, 1fr\)/.test(body)), `${pane} track`).toBe(true);
    expect(bodies.some((body) => /(^|; )padding: var\(--s4\)($|;)/.test(body)), `${pane} padding`).toBe(true);
  });

  it("phone.css gives inline code in prose --fs-md on --bg-3 with --r-xs corners", () => {
    const code = rules(phoneCss).filter((rule) => rule.selector.startsWith(PHONE) && /\.richtext-prose :not\(pre\) > code$/.test(rule.selector));
    expect(code, "a phone rule for inline code in prose").toHaveLength(1);
    expect(code[0].body).toMatch(/font-size: var\(--fs-md\)/);
    expect(code[0].body).toMatch(/background: var\(--bg-3\)/);
    expect(code[0].body).toMatch(/border-radius: var\(--r-xs\)/);
  });

  it("does not set text-size-adjust for the Inbox", () => {
    for (const name of Object.keys(OFF_THE_PHONE)) expect(sheet(name)).not.toMatch(/text-size-adjust/);
  });
});
