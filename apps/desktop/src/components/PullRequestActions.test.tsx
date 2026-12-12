import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PullRequest } from "../api";

// Contract (HUL-203, sub-task 2): "Re-run failed checks" and "Update from {base}" each show only under the
// server's flag, call their mutation once per press, toast and hand the returned row on; a refusal is shown
// and changes nothing else; without a GitHub token both are disabled and carry the reason.

const { rerunFailedChecks, updatePullRequestBranch } = vi.hoisted(() => ({
  rerunFailedChecks: vi.fn(),
  updatePullRequestBranch: vi.fn(),
}));
vi.mock("../pullActionsApi", () => ({ rerunFailedChecks, updatePullRequestBranch }));

import PullRequestActions from "./PullRequestActions";

afterEach(() => {
  cleanup();
  rerunFailedChecks.mockReset();
  updatePullRequestBranch.mockReset();
});

type Flags = Pick<PullRequest, "repoId" | "number" | "baseRef" | "canRerunChecks" | "canUpdateBranch" | "upkeepBlockedReason">;

const flags = (over: Partial<Flags> = {}): Flags => ({
  repoId: "repo1",
  number: 12,
  baseRef: "main",
  canRerunChecks: true,
  canUpdateBranch: true,
  upkeepBlockedReason: null,
  ...over,
});

const returned = { id: "repo1#12", ciState: "RUNNING", headSha: "def" } as unknown as PullRequest;

function setup(over: Partial<Flags> = {}, disabled?: boolean) {
  const onChanged = vi.fn();
  const showToast = vi.fn();
  const view = render(<PullRequestActions pr={flags(over)} onChanged={onChanged} showToast={showToast} disabled={disabled} />);
  return { ...view, onChanged, showToast };
}

const rerun = () => screen.queryByRole("button", { name: /Re-run failed checks|Re-running…/ });
const update = () => screen.queryByRole("button", { name: /Update from|Updating…/ });

describe("PullRequestActions", () => {
  it("shows only Re-run when only canRerunChecks is set", () => {
    setup({ canUpdateBranch: false });
    expect(rerun()?.textContent).toBe("Re-run failed checks");
    expect(update()).toBeNull();
  });

  it("shows only Update when only canUpdateBranch is set", () => {
    setup({ canRerunChecks: false });
    expect(update()?.textContent).toBe("Update from main");
    expect(rerun()).toBeNull();
  });

  it("renders nothing when neither flag is set, as for a merged or closed pull request", () => {
    const { container } = setup({ canRerunChecks: false, canUpdateBranch: false });
    expect(container.innerHTML).toBe("");
  });

  it("names the base branch on the Update button", () => {
    setup({ baseRef: "release" });
    expect(update()?.textContent).toBe("Update from release");
  });

  it("re-runs the checks once per press, toasts, then hands the returned row on", async () => {
    rerunFailedChecks.mockResolvedValue(returned);
    const { onChanged, showToast } = setup();
    await userEvent.click(rerun()!);
    expect(rerunFailedChecks).toHaveBeenCalledTimes(1);
    expect(rerunFailedChecks).toHaveBeenCalledWith("repo1", 12);
    expect(updatePullRequestBranch).not.toHaveBeenCalled();
    expect(showToast).toHaveBeenCalledWith("Checks are running again");
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(onChanged).toHaveBeenCalledWith(returned);
    expect(showToast.mock.invocationCallOrder[0]).toBeLessThan(onChanged.mock.invocationCallOrder[0]);
  });

  it("updates the branch once per press, toasts with the base, then hands the returned row on", async () => {
    updatePullRequestBranch.mockResolvedValue(returned);
    const { onChanged, showToast } = setup({ baseRef: "release" });
    await userEvent.click(update()!);
    expect(updatePullRequestBranch).toHaveBeenCalledTimes(1);
    expect(updatePullRequestBranch).toHaveBeenCalledWith("repo1", 12);
    expect(rerunFailedChecks).not.toHaveBeenCalled();
    expect(showToast).toHaveBeenCalledWith("Updated from release");
    expect(onChanged).toHaveBeenCalledWith(returned);
    expect(showToast.mock.invocationCallOrder[0]).toBeLessThan(onChanged.mock.invocationCallOrder[0]);
  });

  it("reads Re-running… while the re-run is out and does not call again", async () => {
    let finish: (value: PullRequest) => void = () => {};
    rerunFailedChecks.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
    setup();
    await userEvent.click(rerun()!);
    expect(rerun()?.textContent).toBe("Re-running…");
    await userEvent.click(rerun()!);
    await userEvent.click(update()!);
    expect(rerunFailedChecks).toHaveBeenCalledTimes(1);
    expect(updatePullRequestBranch).not.toHaveBeenCalled();
    await act(async () => finish(returned));
    expect(rerun()?.textContent).toBe("Re-run failed checks");
  });

  it("reads Updating… while the update is out and does not call again", async () => {
    let finish: (value: PullRequest) => void = () => {};
    updatePullRequestBranch.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
    setup();
    await userEvent.click(update()!);
    expect(update()?.textContent).toBe("Updating…");
    await userEvent.click(update()!);
    await userEvent.click(rerun()!);
    expect(updatePullRequestBranch).toHaveBeenCalledTimes(1);
    expect(rerunFailedChecks).not.toHaveBeenCalled();
    await act(async () => finish(returned));
  });

  it("shows a refusal and changes nothing else; the next press clears it", async () => {
    rerunFailedChecks.mockRejectedValueOnce(new Error("CI is still running on #12"));
    const { onChanged, showToast } = setup();
    await userEvent.click(rerun()!);
    expect(screen.getByRole("alert").textContent).toBe("CI is still running on #12");
    expect(onChanged).not.toHaveBeenCalled();
    expect(showToast).not.toHaveBeenCalled();
    expect(rerun()?.textContent).toBe("Re-run failed checks");
    expect(update()?.textContent).toBe("Update from main");

    let finish: (value: PullRequest) => void = () => {};
    updatePullRequestBranch.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
    await userEvent.click(update()!);
    expect(screen.queryByRole("alert")).toBeNull();
    await act(async () => finish(returned));
  });

  it("disables both without a GitHub token, carries the reason and calls nothing", async () => {
    const why = "Add your GitHub token in Settings → Personal";
    setup({ upkeepBlockedReason: why });
    for (const button of [rerun()!, update()!]) {
      expect((button as HTMLButtonElement).disabled).toBe(true);
      expect(button.getAttribute("title")).toBe(why);
      await userEvent.click(button);
    }
    expect(rerunFailedChecks).not.toHaveBeenCalled();
    expect(updatePullRequestBranch).not.toHaveBeenCalled();
  });

  it("disables both when the owner says so", () => {
    setup({}, true);
    expect((rerun() as HTMLButtonElement).disabled).toBe(true);
    expect((update() as HTMLButtonElement).disabled).toBe(true);
  });
});
