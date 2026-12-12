import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import ActiveAllSeg from "./ActiveAllSeg";

function setup(all: boolean, hidden: number, onChange = vi.fn()) {
  render(
    <ActiveAllSeg
      all={all}
      hidden={hidden}
      onChange={onChange}
      label="Which milestones to show"
      activeTitle="Open milestones only"
      allTitle="Include closed milestones"
    />,
  );
  return onChange;
}

const group = () => screen.getByRole("group", { name: "Which milestones to show" });
const button = (name: RegExp) => screen.getByRole("button", { name });

describe("ActiveAllSeg", () => {
  it("presses Active and counts the hidden items on All", () => {
    setup(false, 3);
    expect(group()).toBeTruthy();
    expect(button(/^Active$/).getAttribute("aria-pressed")).toBe("true");
    expect(button(/^All/).getAttribute("aria-pressed")).toBe("false");
    expect(button(/^All/).textContent).toBe("All +3");
    expect(button(/^All/).querySelector(".dim")?.textContent?.trim()).toBe("+3");
  });

  it("reads a bare All when nothing is hidden", () => {
    setup(false, 0);
    expect(button(/^All/).textContent).toBe("All");
  });

  it("shows no count while All is chosen", () => {
    setup(true, 3);
    expect(button(/^All/).getAttribute("aria-pressed")).toBe("true");
    expect(button(/^All/).textContent).toBe("All");
  });

  it("carries the titles", () => {
    setup(false, 1);
    expect(button(/^Active$/).getAttribute("title")).toBe("Open milestones only");
    expect(button(/^All/).getAttribute("title")).toBe("Include closed milestones");
  });

  it("reports true for All and false for Active", async () => {
    const onChange = setup(false, 2);
    await userEvent.click(button(/^All/));
    expect(onChange).toHaveBeenLastCalledWith(true);
    await userEvent.click(button(/^Active$/));
    expect(onChange).toHaveBeenLastCalledWith(false);
  });
});
