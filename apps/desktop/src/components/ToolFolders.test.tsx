import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolFolder } from "../toolFolders";

const mutations = vi.hoisted(() => ({
  addToolFolder: vi.fn(),
  decideToolFolder: vi.fn(),
  removeToolFolder: vi.fn(),
}));

vi.mock("../toolFolders", () => mutations);

import ToolFolders from "./ToolFolders";

function folder(change: Partial<ToolFolder>): ToolFolder {
  return {
    id: "f1",
    path: "/home/reza/.local/share/mise/installs/go/1.23",
    onPath: ["bin"],
    why: "the setup command runs go, which is installed there",
    state: "pending",
    askedBy: "Developer",
    issueKey: "HUL-12",
    decidedBy: null,
    createdAt: "2026-12-05T12:00:00Z",
    decidedAt: null,
    ...change,
  };
}

const pending = folder({});
const approved = folder({ state: "approved", decidedBy: "Reza", decidedAt: "2026-12-05T13:00:00Z" });

beforeEach(() => {
  for (const mutation of Object.values(mutations)) mutation.mockReset();
});

describe("ToolFolders, closed", () => {
  it("shows a pending folder's path, its reason and that it waits for approval", () => {
    render(<ToolFolders repoId="r1" folders={[pending]} editing={false} />);
    expect(screen.getByText(pending.path)).toBeTruthy();
    expect(screen.getByText(/the setup command runs go/)).toBeTruthy();
    expect(screen.getByText("Waiting for approval")).toBeTruthy();
    expect(screen.getByText(/on PATH: bin/)).toBeTruthy();
  });

  it("names an approved and a refused folder's state", () => {
    render(<ToolFolders repoId="r1" folders={[approved, folder({ id: "f2", path: "/opt/x", state: "refused" })]} editing={false} />);
    expect(screen.getByText("Approved")).toBeTruthy();
    expect(screen.getByText("Refused")).toBeTruthy();
  });

  it("offers no action while closed", () => {
    render(<ToolFolders repoId="r1" folders={[pending]} editing={false} />);
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("ToolFolders, open", () => {
  it("approves a pending folder and shows the reply", async () => {
    mutations.decideToolFolder.mockResolvedValue([approved]);
    render(<ToolFolders repoId="r1" folders={[pending]} editing />);
    await userEvent.click(screen.getByRole("button", { name: /approve/i }));
    expect(mutations.decideToolFolder).toHaveBeenCalledWith("f1", true);
    await waitFor(() => expect(screen.getByText("Approved")).toBeTruthy());
    expect(screen.queryByText("Waiting for approval")).toBeNull();
  });

  it("refuses a pending folder and shows the reply", async () => {
    mutations.decideToolFolder.mockResolvedValue([folder({ state: "refused" })]);
    render(<ToolFolders repoId="r1" folders={[pending]} editing />);
    await userEvent.click(screen.getByRole("button", { name: /refuse/i }));
    expect(mutations.decideToolFolder).toHaveBeenCalledWith("f1", false);
    await waitFor(() => expect(screen.getByText("Refused")).toBeTruthy());
  });

  it("offers approve and refuse only on a pending folder", () => {
    render(<ToolFolders repoId="r1" folders={[approved]} editing />);
    expect(screen.queryByRole("button", { name: /approve/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /refuse/i })).toBeNull();
    expect(screen.getByRole("button", { name: /remove/i })).toBeTruthy();
  });

  it("removes a folder and shows the reply", async () => {
    mutations.removeToolFolder.mockResolvedValue([]);
    render(<ToolFolders repoId="r1" folders={[approved]} editing />);
    await userEvent.click(screen.getByRole("button", { name: /remove/i }));
    expect(mutations.removeToolFolder).toHaveBeenCalledWith("f1");
    await waitFor(() => expect(screen.queryByText(approved.path)).toBeNull());
  });

  it("adds a folder with its sub-folders on PATH, one per line, and shows the reply", async () => {
    const added = folder({ id: "f3", path: "/opt/tools", onPath: ["bin", "sbin"], why: "", state: "approved", askedBy: null, issueKey: null });
    mutations.addToolFolder.mockResolvedValue([added]);
    render(<ToolFolders repoId="r1" folders={[]} editing />);
    await userEvent.type(screen.getByLabelText(/^Folder/), "/opt/tools");
    await userEvent.type(screen.getByLabelText(/on PATH/), "bin\nsbin");
    await userEvent.click(screen.getByRole("button", { name: /^add/i }));
    expect(mutations.addToolFolder).toHaveBeenCalledWith("r1", "/opt/tools", ["bin", "sbin"], "");
    await waitFor(() => expect(screen.getByText("/opt/tools")).toBeTruthy());
  });
});
