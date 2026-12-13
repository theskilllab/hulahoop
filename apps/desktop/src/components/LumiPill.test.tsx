/**
 * Lumi's pill with the panel closed: the ⌘J hint, or a badge counting unread
 * reports and a notice above it naming the newest one. Either opens Lumi.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { LumiMessage } from "../api";
import LumiPill from "./LumiPill";

function report(id: string, title: string | null, createdAt: string): LumiMessage {
  return {
    id,
    role: "lumi",
    body: "",
    context: null,
    createdAt,
    askedBy: null,
    reading: null,
    sources: [],
    artifactSources: [],
    actions: [],
    chips: [],
    skipped: [],
    routineId: "r1",
    title,
    createdRoutines: [],
  };
}

const older = report("m1", "Garden recap · 10 Dec", "2026-12-10T18:00:00Z");
const newer = report("m2", "Garden recap · 11 Dec", "2026-12-11T18:00:00Z");

function renderPill(unread: LumiMessage[]) {
  const onOpen = vi.fn();
  const view = render(<LumiPill unread={unread} onOpen={onOpen} />);
  return { ...view, onOpen };
}

const pill = (container: HTMLElement) => {
  const node = container.querySelector<HTMLElement>(".as-pill");
  if (!node) throw new Error("no pill");
  return node;
};

describe("the pill with nothing unread", () => {
  it("shows ⌘J, no badge and no notice, and is labelled Open Lumi", () => {
    const { container } = renderPill([]);
    expect(pill(container).getAttribute("aria-label")).toBe("Open Lumi");
    expect(pill(container).getAttribute("aria-expanded")).toBe("false");
    expect(pill(container).querySelector("kbd")?.textContent).toBe("⌘J");
    expect(container.querySelector(".as-badge")).toBeNull();
    expect(container.querySelector(".as-peek")).toBeNull();
  });
});

describe("the pill with unread reports", () => {
  it("shows a badge with their number in place of ⌘J", () => {
    const { container } = renderPill([older, newer]);
    const badge = container.querySelector<HTMLElement>(".as-badge");
    expect(badge?.textContent).toBe("2");
    expect(badge?.getAttribute("aria-label")).toBe("2 unread reports in Lumi");
    expect(pill(container).querySelector("kbd")).toBeNull();
    expect(pill(container).getAttribute("aria-label")).toBe("Open Lumi, 2 unread reports");
  });

  it("says report, not reports, for one", () => {
    const { container } = renderPill([newer]);
    expect(container.querySelector(".as-badge")?.getAttribute("aria-label")).toBe("1 unread report in Lumi");
    expect(pill(container).getAttribute("aria-label")).toBe("Open Lumi, 1 unread report");
  });

  it("puts a notice naming the newest unread report above the pill, with the routine tag", () => {
    const { container } = renderPill([older, newer]);
    const notice = screen.getByRole("button", { name: "Open Lumi: Garden recap · 11 Dec" });
    expect(notice.classList.contains("as-peek")).toBe(true);
    expect(notice.querySelector(".chip.info")?.textContent).toBe("routine");
    expect(notice.querySelector(".truncate")?.textContent).toBe("Garden recap · 11 Dec");
    expect(notice.compareDocumentPosition(pill(container)) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("names a report without a title Routine report", () => {
    renderPill([report("m3", null, "2026-12-12T18:00:00Z")]);
    expect(screen.getByRole("button", { name: "Open Lumi: Routine report" })).toBeTruthy();
  });

  it("opens Lumi from the notice and from the pill", async () => {
    const { container, onOpen } = renderPill([older, newer]);
    await userEvent.click(screen.getByRole("button", { name: /^Open Lumi: / }));
    expect(onOpen).toHaveBeenCalledTimes(1);
    await userEvent.click(pill(container));
    expect(onOpen).toHaveBeenCalledTimes(2);
  });
});
