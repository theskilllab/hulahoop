/**
 * A proposal row highlights as one row: the selected and the hover background
 * are on `.proposal-row`, which holds the checkbox, and the button inside it
 * paints none of its own. jsdom paints nothing, so the colours are read from
 * the stylesheet's text.
 */
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { TaskProposal } from "../proposals";
import ProposalRow from "./ProposalRow";
import css from "./ProposalRow.css?raw";

const proposal: TaskProposal = {
  id: "p1",
  title: "Retry a failed upload",
  body: "What to do.",
  reason: "Seen in the log",
  state: "open",
  createdAt: new Date().toISOString(),
  projectId: null,
  proposedBy: "Reviewer",
  fromTask: null,
  task: null,
};

function renderRow(selected: boolean) {
  render(<ProposalRow proposal={proposal} selected={selected} checked={false} onSelect={vi.fn()} onCheck={vi.fn()} />);
  const box = screen.getByRole("checkbox", { name: "Select Retry a failed upload" });
  const row = box.closest(".proposal-row");
  if (!row) throw new Error("the checkbox is not inside .proposal-row");
  return { box, row, button: screen.getByRole("button") };
}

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

const declares = (body: string, property: string, value: string) =>
  new RegExp(`(^|[;\\s])${property}:\\s*${value.replace(/[()]/g, "\\$&")}\\s*(;|$)`).test(body.trim());

/** Whether some rule naming `selector` declares `property: value`. */
const ruleDeclares = (selector: string, property: string, value: string) =>
  rules(css).some((rule) => rule.selectors.includes(selector) && declares(rule.body, property, value));

/** Index of the first rule naming `selector`, or -1. */
const indexOf = (selector: string) => rules(css).findIndex((rule) => rule.selectors.includes(selector));

describe("the selected state is on the row that holds the checkbox", () => {
  it("marks the row current when selected", () => {
    const { row, box, button } = renderRow(true);
    expect(row.getAttribute("data-current")).toBe("true");
    expect(row.contains(box)).toBe(true);
    expect(row.contains(button)).toBe(true);
    // The checkbox stays outside the button, and the button still says it is current.
    expect(button.contains(box)).toBe(false);
    expect(button.getAttribute("aria-current")).toBe("true");
  });

  it("does not mark the row current when not selected", () => {
    const { row } = renderRow(false);
    expect(row.getAttribute("data-current")).toBe("false");
  });
});

describe("ProposalRow.css paints the row, not the button", () => {
  it("the selected row has the accent background", () => {
    expect(ruleDeclares('.proposal-row[data-current="true"]', "background", "var(--accent-soft)")).toBe(true);
  });

  it("the hovered row has the hover background", () => {
    expect(ruleDeclares(".proposal-row:hover", "background", "var(--bg-2)")).toBe(true);
  });

  it("the selected rule comes after the hover rule, so selected wins", () => {
    const hover = indexOf(".proposal-row:hover");
    const current = indexOf('.proposal-row[data-current="true"]');
    expect(hover).toBeGreaterThanOrEqual(0);
    expect(current).toBeGreaterThan(hover);
  });

  it("the button inside paints no hover or selected background of its own", () => {
    expect(ruleDeclares(".proposal-row .inbox-item:hover", "background", "none")).toBe(true);
    expect(ruleDeclares('.proposal-row .inbox-item[aria-current="true"]', "background", "none")).toBe(true);
  });
});
