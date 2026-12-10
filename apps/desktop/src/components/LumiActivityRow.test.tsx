import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { LumiAction } from "../lumiApi";
import LumiActivityRow from "./LumiActivityRow";
import css from "./LumiActivityRow.css?raw";

const action = (over: Partial<LumiAction> = {}): LumiAction => ({
  id: "call-1",
  state: "done",
  text: "Started EX-5",
  activity: "started this task",
  reason: null,
  group: null,
  task: { issueId: "i5", key: "EX-5", title: "Water the ferns" },
  undo: "none",
  for: "Dana",
  forMe: true,
  createdAt: "2026-03-01T11:00:00Z",
  ...over,
});

function row(over: Partial<LumiAction> = {}): HTMLElement {
  const { container } = render(
    <ol>
      <LumiActivityRow action={action(over)} />
    </ol>,
  );
  const li = container.querySelector<HTMLElement>("li.act.lumi");
  if (!li) throw new Error("no Lumi row rendered");
  return li;
}

describe("LumiActivityRow", () => {
  it("says Lumi did it for you when the asking person is the reader", () => {
    const li = row();
    expect(li.textContent).toMatch(/Lumi, for you\s*· started this task/);
    expect(li.querySelector(".av.lumi")?.getAttribute("aria-hidden")).toBe("true");
    expect(li.querySelector("time")).not.toBeNull();
  });

  it("names the person Lumi acted for when it was someone else", () => {
    const li = row({ forMe: false, for: "Dana", activity: "moved this task to review" });
    expect(li.textContent).toMatch(/Lumi, for Dana\s*· moved this task to review/);
    expect(li.textContent).not.toContain("for you");
  });

  it("owns its soft accent background, in tokens", () => {
    expect(css).toMatch(/\.act\.lumi\s*\{[^}]*background:\s*var\(--accent-soft\)/);
  });
});
