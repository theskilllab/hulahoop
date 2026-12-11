import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import type { InboxItem } from "../inbox";

const api = vi.hoisted(() => ({ gql: vi.fn(), moveIssue: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import InboxTaskPane from "./InboxTaskPane";

const REFUSAL = "Pull request #7 is still open on GitHub. Merge it there, or from Pull requests here, then move HUL-12 to Done again.";

const stopped = {
  id: "t12",
  key: "HUL-12",
  number: 12,
  title: "Build the go tool",
  status: "blocked",
  priority: "medium",
  projectId: null,
  moves: ["in_progress", "done"],
} as unknown as IssueSummary;

const item: InboxItem = { id: stopped.id, issue: stopped, kind: "stopped", raisedBy: "Hulahoop", since: "2026-12-07T12:00:00Z", reason: null };

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({ issue: { id: "t12", splitProposal: null } });
  api.moveIssue.mockReset().mockRejectedValue(new Error(REFUSAL));
});

describe("The Inbox pane, when the server refuses a move to Done", () => {
  it("passes the server's reason on and does not count the move as made", async () => {
    const onError = vi.fn();
    const onChanged = vi.fn();
    render(
      <InboxTaskPane item={item} projects={[]} titleOf={(status) => status} onOpenTask={vi.fn()} onChanged={onChanged} onError={onError} />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Move to done" }));

    expect(api.moveIssue).toHaveBeenCalledWith("t12", "done");
    await waitFor(() => expect(onError).toHaveBeenCalledWith(REFUSAL));
    expect(onChanged).not.toHaveBeenCalled();
  });
});
