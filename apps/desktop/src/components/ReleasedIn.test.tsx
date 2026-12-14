import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { IssueRelease } from "../releaseApi";
import ReleasedIn from "./ReleasedIn";

function setup(release: IssueRelease) {
  const onOpen = vi.fn();
  const view = render(
    <dl>
      <ReleasedIn release={release} onOpen={onOpen} />
    </dl>,
  );
  return { onOpen, view };
}

describe("ReleasedIn", () => {
  it("links the version when Hulahoop has the release", async () => {
    const { onOpen } = setup({ kind: "released", version: "v1.2.0", releaseId: "r1", milestoneId: "m1" });
    expect(screen.getByText("Released in").tagName).toBe("DT");
    const link = screen.getByRole("button", { name: "v1.2.0" });
    expect(link.classList.contains("linkbtn")).toBe(true);
    await userEvent.click(link);
    expect(onOpen).toHaveBeenCalledWith({ releaseId: "r1", milestoneId: "m1" });
  });

  it("shows the version as plain text for a release made outside Hulahoop", () => {
    setup({ kind: "released", version: "v1.1.0", releaseId: null, milestoneId: null });
    expect(screen.getByText("v1.1.0").closest("dd")).not.toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says Unreleased, dimmed, for a merged task not in a release yet", () => {
    setup({ kind: "unreleased" });
    expect(screen.getByText("Unreleased").classList.contains("dim")).toBe(true);
  });

  it("shows nothing when the task has no merge to place", () => {
    const { view } = setup(null);
    expect(view.container.querySelector("dt")).toBeNull();
    expect(view.container.textContent).toBe("");
  });
});
