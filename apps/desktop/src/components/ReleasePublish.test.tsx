import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CiLine } from "../releaseApi";
import ReleasePublish from "./ReleasePublish";

const line = (over: Partial<CiLine>): CiLine => ({ state: "passing", failedCheck: null, problem: null, ...over });

function setup(ci: CiLine, busy = false) {
  const onNo = vi.fn();
  const onYes = vi.fn();
  const view = render(<ReleasePublish version="v1.3.0" repository="app" ci={ci} busy={busy} onNo={onNo} onYes={onYes} />);
  return { onNo, onYes, view };
}

const bar = () => screen.getByRole("alert");
const button = (name: string | RegExp) => screen.getByRole("button", { name }) as HTMLButtonElement;

describe("ReleasePublish", () => {
  it("asks to create the tag on the repository and publish", () => {
    setup(line({}));
    expect(bar().className).toMatch(/\breview-bar\b/);
    expect(bar().textContent).toContain("Create tag v1.3.0 on app and publish?");
  });

  it("offers a primary Publish and no CI sentence while CI passes", async () => {
    const { onYes } = setup(line({ state: "passing" }));
    expect(button("Publish").className).toMatch(/\bprimary\b/);
    expect(screen.queryByRole("button", { name: "Publish anyway" })).toBeNull();
    expect(bar().textContent).not.toMatch(/CI is|CI has/);
    await userEvent.click(button("Publish"));
    expect(onYes).toHaveBeenCalledTimes(1);
  });

  it("repeats a failing check and offers a red Publish anyway", async () => {
    const { onYes } = setup(line({ state: "failing", failedCheck: "build-docs" }));
    expect(bar().textContent).toContain("CI is failing: build-docs.");
    expect(button("Publish anyway").className).toMatch(/\bdanger\b/);
    expect(screen.queryByRole("button", { name: "Publish" })).toBeNull();
    await userEvent.click(button("Publish anyway"));
    expect(onYes).toHaveBeenCalledTimes(1);
  });

  it("says CI is failing without a name when none is given", () => {
    setup(line({ state: "failing" }));
    expect(bar().textContent).toContain("CI is failing.");
  });

  it("repeats running and no result", () => {
    const { view } = setup(line({ state: "running" }));
    expect(bar().textContent).toContain("CI is still running.");
    expect(button("Publish anyway").className).toMatch(/\bdanger\b/);
    view.unmount();

    setup(line({ state: "none" }));
    expect(bar().textContent).toContain("CI has no result.");
    expect(button("Publish anyway").className).toMatch(/\bdanger\b/);
  });

  it("closes on Not yet", async () => {
    const { onNo, onYes } = setup(line({}));
    await userEvent.click(button("Not yet"));
    expect(onNo).toHaveBeenCalledTimes(1);
    expect(onYes).not.toHaveBeenCalled();
  });

  it("disables both buttons while publishing and says so", () => {
    setup(line({ state: "failing", failedCheck: "build-docs" }), true);
    expect(button("Not yet").disabled).toBe(true);
    expect(button("Publishing…").disabled).toBe(true);
  });
});
