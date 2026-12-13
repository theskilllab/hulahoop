/**
 * A routine's report in Lumi's panel: the `routine` tag and the title on top,
 * the body clamped, what it carries below, and Full report opening it in
 * place while the panel goes wide.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import LumiReport, { RoutineTag } from "./LumiReport";

const BODY = "## Today\n\n- Watered the tomatoes\n- Moved the gnomes";

function renderReport(title: string | null = "Garden recap · 11 Dec") {
  const onExpand = vi.fn();
  const view = render(
    <LumiReport title={title} body={BODY} onExpand={onExpand}>
      <div data-testid="carried">the action list</div>
    </LumiReport>,
  );
  return { ...view, onExpand };
}

const body = (container: HTMLElement) => {
  const node = container.querySelector<HTMLElement>(".as-md");
  if (!node) throw new Error("no report body");
  return node;
};

describe("RoutineTag", () => {
  it("reads routine, as the accent chip", () => {
    const { container } = render(<RoutineTag />);
    const tag = container.querySelector(".chip.info");
    expect(tag?.textContent).toBe("routine");
  });
});

describe("a report", () => {
  it("heads with the routine tag and the title in bold", () => {
    const { container } = renderReport();
    const head = container.querySelector<HTMLElement>(".as-from");
    if (!head) throw new Error("no head line");
    expect(head.querySelector(".chip.info")?.textContent).toBe("routine");
    expect(head.querySelector("strong")?.textContent).toBe("Garden recap · 11 Dec");
  });

  it("names a report without a title", () => {
    const { container } = renderReport(null);
    expect(container.querySelector(".as-from strong")?.textContent).toBe("Routine report");
  });

  it("draws the body as markdown, clamped", async () => {
    const { container } = renderReport();
    await screen.findByText("Watered the tomatoes");
    expect(body(container).querySelector("h2")?.textContent).toBe("Today");
    expect(body(container).classList.contains("as-clamp")).toBe(true);
  });

  it("draws what it carries between the body and the button", async () => {
    const { container } = renderReport();
    await screen.findByText("Watered the tomatoes");
    const carried = screen.getByTestId("carried");
    const button = screen.getByRole("button", { name: "Full report" });
    const follows = (a: Node, b: Node) => Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(follows(body(container), carried)).toBe(true);
    expect(follows(carried, button)).toBe(true);
  });

  it("Full report removes the clamp and asks for the wide panel; Show less clamps again", async () => {
    const { container, onExpand } = renderReport();
    await screen.findByText("Watered the tomatoes");
    const full = screen.getByRole("button", { name: "Full report" });
    expect(full.getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(full);
    expect(body(container).classList.contains("as-clamp")).toBe(false);
    expect(onExpand).toHaveBeenCalledTimes(1);
    const less = screen.getByRole("button", { name: "Show less" });
    expect(less.getAttribute("aria-expanded")).toBe("true");
    await userEvent.click(less);
    expect(body(container).classList.contains("as-clamp")).toBe(true);
    expect(onExpand).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Full report" })).toBeTruthy();
  });
});
