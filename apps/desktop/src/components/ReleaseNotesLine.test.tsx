import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { NotesWriting } from "../releaseApi";
import ReleaseNotesLine from "./ReleaseNotesLine";

// The line under the notes box, one row per state of the plan's table. It never
// disables anything; its buttons only ask.

const writing = (state: NotesWriting["state"], over: Partial<NotesWriting> = {}): NotesWriting => ({
  state,
  written: state === "ready",
  reason: null,
  taskCount: 3,
  ...over,
});

function setup(state: NotesWriting, touched: boolean) {
  const onAgain = vi.fn();
  const onReplace = vi.fn();
  const { container } = render(<ReleaseNotesLine writing={state} touched={touched} onAgain={onAgain} onReplace={onReplace} />);
  return { container, onAgain, onReplace };
}

describe("ReleaseNotesLine", () => {
  it("says nothing without a writer", () => {
    for (const touched of [false, true]) {
      const { container } = setup(writing("none"), touched);
      expect(container.textContent).toBe("");
    }
  });

  it("says the notes are being written, and that touched ones are kept", () => {
    setup(writing("writing"), false);
    expect(screen.getByText("Writing the notes…")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("keeps the person's notes while writing", () => {
    setup(writing("writing"), true);
    expect(screen.getByText("Notes were being written. Yours are kept.")).toBeTruthy();
  });

  it("says how many tasks untouched written notes came from, and writes again", async () => {
    const { onAgain } = setup(writing("ready"), false);
    expect(screen.getByText("Written from 3 tasks.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Write again" }));
    expect(onAgain).toHaveBeenCalledTimes(1);
  });

  it("says why the notes could not be written, and tries again", async () => {
    const { onAgain } = setup(writing("failed", { reason: "the writer took too long" }), false);
    expect(screen.getByText("The notes could not be written: the writer took too long.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onAgain).toHaveBeenCalledTimes(1);
  });

  for (const state of ["ready", "failed"] as const) {
    it(`asks before replacing touched notes (${state})`, async () => {
      const { onAgain, onReplace } = setup(writing(state, { reason: state === "failed" ? "no answer" : null }), true);
      await userEvent.click(screen.getByRole("button", { name: "Write the notes again" }));
      expect(screen.getByText("This replaces your edits.")).toBeTruthy();
      await userEvent.click(screen.getByRole("button", { name: "Keep mine" }));
      expect(onReplace).not.toHaveBeenCalled();
      expect(screen.queryByText("This replaces your edits.")).toBeNull();

      await userEvent.click(screen.getByRole("button", { name: "Write the notes again" }));
      await userEvent.click(screen.getByRole("button", { name: "Replace" }));
      expect(onReplace).toHaveBeenCalledTimes(1);
      expect(onAgain).not.toHaveBeenCalled();
    });
  }
});
