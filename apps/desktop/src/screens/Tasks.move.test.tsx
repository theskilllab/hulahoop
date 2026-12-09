import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import { TASK_DRAG_TYPE } from "../components/TaskCard";

const api = vi.hoisted(() => ({ gql: vi.fn(), moveIssue: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import Tasks from "./Tasks";

const REFUSAL = "Pull request #7 is still open on GitHub. Merge it there, or from Pull requests here, then move HUL-1 to Done again.";

const inReview = {
  id: "i1",
  key: "HUL-1",
  title: "Title HUL-1",
  status: "in_review",
  priority: "medium",
  projectId: null,
  labels: [],
  moves: ["done"],
} as unknown as IssueSummary;

function setup(onChanged = vi.fn()) {
  localStorage.setItem("hulahoop.tasks.layout", "board");
  render(
    <Tasks
      workspaceId="w1"
      issues={[inReview]}
      projects={[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={true}
      onShowDone={() => {}}
      doneCount={0}
      openId={null}
      onOpen={() => {}}
      onNew={() => {}}
      onChanged={onChanged}
    />,
  );
  return onChanged;
}

function column(title: string): HTMLElement {
  return screen.getAllByRole("listitem").find((item) => item.getAttribute("aria-label")?.startsWith(`${title},`))!;
}

function dropOn(target: HTMLElement, id: string) {
  const dataTransfer = { types: [TASK_DRAG_TYPE], getData: () => id, dropEffect: "move" };
  fireEvent.dragOver(target, { dataTransfer });
  fireEvent.drop(target, { dataTransfer });
}

beforeEach(() => {
  localStorage.clear();
  api.gql.mockReset().mockResolvedValue({});
  api.moveIssue.mockReset();
});

describe("A drag to Done the server refuses", () => {
  it("shows the server's reason, keeps the card in its column and reloads the board", async () => {
    api.moveIssue.mockRejectedValue(new Error(REFUSAL));
    const onChanged = setup();

    dropOn(column("Done"), "i1");

    await waitFor(() => expect(api.moveIssue).toHaveBeenCalledWith("i1", "done"));
    expect((await screen.findByRole("alert")).textContent).toContain(REFUSAL);
    expect(within(column("In review")).getByText("Title HUL-1")).toBeTruthy();
    expect(within(column("Done")).queryByText("Title HUL-1")).toBeNull();
    // After a refusal the board shows what the server holds, not what it last drew.
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });
});
