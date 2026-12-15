import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CiLine } from "../releaseApi";
import ReleaseCiLine from "./ReleaseCiLine";

const line = (over: Partial<CiLine>): CiLine => ({ state: "passing", failedCheck: null, problem: null, ...over });

function setup(ci: CiLine | null, checking = false) {
  const onAgain = vi.fn();
  const view = render(<ReleaseCiLine ci={ci} checking={checking} target="main" commit="0123456" onAgain={onAgain} />);
  return { onAgain, view };
}

const chip = (text: string) => screen.getByText(text).closest(".chip") as HTMLElement;
const again = () => screen.queryByRole("button", { name: "Check CI again" });

describe("ReleaseCiLine", () => {
  it("announces politely", () => {
    const { view } = setup(line({}));
    expect(view.container.querySelector(".rel-ci")?.getAttribute("aria-live")).toBe("polite");
  });

  it("shows passing as an ok chip with the target and commit", () => {
    const { view } = setup(line({ state: "passing" }));
    expect(chip("CI passing").className).toMatch(/\bok\b/);
    expect(view.container.textContent).toContain("main · 0123456");
  });

  it("shows failing as a bad chip naming the failed check", () => {
    const { view } = setup(line({ state: "failing", failedCheck: "build-docs" }));
    expect(chip("CI failing").className).toMatch(/\bbad\b/);
    expect(view.container.textContent).toContain("main · 0123456 · build-docs failed");
  });

  it("says a check failed when the server names none", () => {
    const { view } = setup(line({ state: "failing" }));
    expect(view.container.textContent).toContain("a check failed");
  });

  it("shows running as a warn chip, without a count", () => {
    const { view } = setup(line({ state: "running" }));
    expect(chip("CI running").className).toMatch(/\bwarn\b/);
    expect(view.container.textContent).not.toMatch(/checks done/);
  });

  it("shows no result as a dashed chip, with the server's problem or the commit", () => {
    const { view } = setup(line({ state: "none" }));
    expect(chip("No CI result").className).toMatch(/\bdashed\b/);
    expect(view.container.textContent).toContain("No checks found for 0123456");
    view.unmount();

    const withProblem = setup(line({ state: "none", problem: "GitHub did not answer." }));
    expect(withProblem.view.container.textContent).toContain("GitHub did not answer.");
  });

  it("asks again from its button", async () => {
    const { onAgain } = setup(line({ state: "running" }));
    await userEvent.click(again() as HTMLElement);
    expect(onAgain).toHaveBeenCalledTimes(1);
  });

  it("reads Checking CI… without a button while it asks", () => {
    setup(line({}), true);
    expect(screen.getByText("Checking CI…")).toBeTruthy();
    expect(again()).toBeNull();
  });

  it("asks for a save while there is no saved target to check", () => {
    setup(null);
    expect(screen.getByText("Save the draft to check CI.")).toBeTruthy();
    expect(again()).toBeNull();
  });
});
