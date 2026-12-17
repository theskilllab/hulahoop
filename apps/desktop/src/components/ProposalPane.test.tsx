import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { TaskProposal } from "../proposals";
import ProposalPane from "./ProposalPane";

const proposal: TaskProposal = {
  id: "prop-1",
  title: "Keep the reviewer's reply to a request for changes",
  body: [
    "Where: `crates/server/src/engine/issues.rs::request_changes_as`.",
    "What: the reply is dropped when the task has moved on.",
    "Done when:\n\n- a reply after the move is kept\n- the developer reads it",
  ].join("\n\n"),
  reason: "The reply is lost without a trace.",
  state: "open",
  createdAt: "2026-12-07T12:00:00Z",
  projectId: null,
  proposedBy: "Reviewer",
  fromTask: { id: "t-313", key: "HUL-313", title: "Rework request changes" },
  task: null,
};

function show(change: Partial<TaskProposal> = {}) {
  return render(
    <ProposalPane proposal={{ ...proposal, ...change }} projects={[]} busy={false} onOpenTask={() => {}} onAccept={() => {}} onDismiss={() => {}} />,
  );
}

describe("ProposalPane", () => {
  it("renders the body as markdown: each paragraph its own p, the list as items", () => {
    const { container } = show();
    const body = container.querySelector(".proposal-pane-desc .md");
    expect(body, "the body sits in the Description section").not.toBeNull();
    // The editor's renderer wraps each list item in a p and ends with an empty one.
    expect(body!.querySelectorAll(":scope > p:not(:empty)")).toHaveLength(3);
    expect([...body!.querySelectorAll("li")].map((item) => item.textContent)).toEqual(["a reply after the move is kept", "the developer reads it"]);
    expect(body!.querySelector("code")?.textContent).toBe("crates/server/src/engine/issues.rs::request_changes_as");
  });

  it("heads the body with a Description section heading", () => {
    const { container } = show();
    const heading = container.querySelector("section.proposal-pane-desc > h3");
    expect(heading?.textContent).toBe("Description");
    expect(heading!.nextElementSibling?.classList.contains("md"), "the body follows the heading").toBe(true);
  });

  it("reads the meta line as one sentence, with spaces between its parts", () => {
    const { container } = show();
    const origin = container.querySelector(".proposal-pane-origin");
    expect(origin, "the meta line has its class").not.toBeNull();
    expect(origin!.textContent).toBe("Proposed by Reviewer while working on HUL-313 Rework request changes");
    expect(screen.getByRole("button", { name: /HUL-313/ })).toBeTruthy();
  });

  it("marks the pane's root so the phone can reorder it", () => {
    const { container } = show();
    expect(container.firstElementChild?.classList.contains("inbox-task")).toBe(true);
    expect(container.firstElementChild?.classList.contains("proposal-pane")).toBe(true);
  });
});
