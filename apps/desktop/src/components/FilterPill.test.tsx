/**
 * The phone's filter pill, as the mobile prototype's `.fpill`: a button that
 * says whether it is on, with an optional count; and the row that holds pills.
 */
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import FilterPill, { FilterPillRow } from "./FilterPill";

describe("FilterPill", () => {
  it("is a button drawn as a pill that says whether it is pressed", () => {
    render(
      <>
        <FilterPill pressed onClick={() => undefined}>Open</FilterPill>
        <FilterPill pressed={false} onClick={() => undefined}>Merged</FilterPill>
      </>,
    );
    const open = screen.getByRole("button", { name: "Open" });
    const merged = screen.getByRole("button", { name: "Merged" });
    expect(open.classList.contains("fpill")).toBe(true);
    expect(open.getAttribute("aria-pressed")).toBe("true");
    expect(merged.getAttribute("aria-pressed")).toBe("false");
  });

  it("carries a count in its own element", () => {
    render(<FilterPill pressed={false} onClick={() => undefined} count={7}>To do</FilterPill>);
    const pill = screen.getByRole("button", { name: /To do/ });
    expect(pill.querySelector(".fpill-n")?.textContent).toBe("7");
  });

  it("draws no count when given none", () => {
    render(<FilterPill pressed={false} onClick={() => undefined}>Mine</FilterPill>);
    expect(screen.getByRole("button", { name: "Mine" }).querySelector(".fpill-n")).toBeNull();
  });

  it("calls onClick when pressed", () => {
    const onClick = vi.fn();
    render(<FilterPill pressed={false} onClick={onClick}>Failing CI</FilterPill>);
    fireEvent.click(screen.getByRole("button", { name: "Failing CI" }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("keeps a class it is given beside its own", () => {
    render(<FilterPill pressed={false} onClick={() => undefined} className="tt-new">New task</FilterPill>);
    const pill = screen.getByRole("button", { name: "New task" });
    expect(pill.classList.contains("fpill")).toBe(true);
    expect(pill.classList.contains("tt-new")).toBe(true);
  });
});

describe("FilterPillRow", () => {
  it("is one named row holding its pills", () => {
    render(
      <FilterPillRow label="Filter">
        <FilterPill pressed onClick={() => undefined}>Open</FilterPill>
        <FilterPill pressed={false} onClick={() => undefined}>Merged</FilterPill>
      </FilterPillRow>,
    );
    const row = screen.getByRole("group", { name: "Filter" });
    expect(row.classList.contains("fpill-row")).toBe(true);
    expect(row.querySelectorAll(".fpill")).toHaveLength(2);
  });
});
