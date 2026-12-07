import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { RemovedRepo, UnlinkButton } from "./RepoUnlink";
import css from "./RepoUnlink.css?raw";

const HISTORY = "This repository has run history, which unlinking would delete.";

describe("UnlinkButton", () => {
  it("unlinks when the server gives no reason not to", async () => {
    const onUnlink = vi.fn();
    render(<UnlinkButton name="api" refusal={null} onUnlink={onUnlink} />);
    const button = screen.getByRole("button", { name: "Unlink api" });
    expect(button.getAttribute("aria-disabled")).not.toBe("true");
    await userEvent.click(button);
    expect(onUnlink).toHaveBeenCalledTimes(1);
  });

  it("treats an absent reason as none", async () => {
    const onUnlink = vi.fn();
    render(<UnlinkButton name="api" onUnlink={onUnlink} />);
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    expect(onUnlink).toHaveBeenCalledTimes(1);
  });

  it("is disabled with the server's reason, which stays reachable", async () => {
    const onUnlink = vi.fn();
    render(<UnlinkButton name="api" refusal={HISTORY} onUnlink={onUnlink} />);
    const button = screen.getByRole("button", { name: `Cannot unlink api: ${HISTORY}` });
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.getAttribute("title")).toBe(HISTORY);
    // aria-disabled, not disabled: WebKit shows no tooltip on a disabled button.
    expect((button as HTMLButtonElement).disabled).toBe(false);
    await userEvent.click(button);
    expect(onUnlink).not.toHaveBeenCalled();
  });
});

describe("the disabled unlink icon's style", () => {
  // jsdom applies no CSS, so the stylesheet text is the only guard here.
  const disabled = css.slice(css.indexOf('[aria-disabled="true"]'));
  const rule = disabled.slice(0, disabled.indexOf("}"));

  it("is dimmed in the muted text colour, not the divider colour", () => {
    expect(rule).toContain("color: var(--muted)");
    expect(rule).not.toContain("var(--line)");
  });
});

describe("RemovedRepo", () => {
  it("says it is unlinked on save and offers Undo", async () => {
    const onUndo = vi.fn();
    render(<RemovedRepo name="api" onUndo={onUndo} />);
    expect(screen.getByText("api")).toBeTruthy();
    expect(screen.getByText("Unlinked when you save")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Undo unlinking api" }));
    expect(onUndo).toHaveBeenCalledTimes(1);
  });
});
