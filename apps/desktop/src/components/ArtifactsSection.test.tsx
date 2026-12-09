import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Artifact } from "../api";
import ArtifactsSection from "./ArtifactsSection";

const api = vi.hoisted(() => ({
  uploadArtifact: vi.fn(async () => ({}) as never),
  deleteArtifact: vi.fn(async () => true),
  downloadArtifact: vi.fn(async () => undefined),
  removeArtifactFile: vi.fn(async () => undefined),
}));

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  ...api,
}));

const artifact = (over: Partial<Artifact>): Artifact => ({
  id: "a1",
  projectId: "p1",
  milestoneId: null,
  issueId: "i1",
  title: "screenshot.png",
  createdAt: "2026-01-01T00:00:00Z",
  type: "file",
  content: "",
  files: [{ id: "f1", filename: "screenshot.png", mime: "image/png", size: 3 }],
  author: "Reza",
  authorIsAgent: false,
  updatedAt: "2026-01-01T00:00:00Z",
  ...over,
});

const plan = () =>
  artifact({ id: "plan1", title: "Plan", type: "plan", content: "# Plan", files: [], author: "Architect", authorIsAgent: true });

function setup(artifacts: Artifact[], dragging = false) {
  const onOpen = vi.fn();
  const onChanged = vi.fn();
  const onError = vi.fn();
  const view = render(
    <ArtifactsSection
      artifacts={artifacts}
      workspaceId="w1"
      projectId="p1"
      issueId="i1"
      dragging={dragging}
      onOpen={onOpen}
      onChanged={onChanged}
      onError={onError}
    />,
  );
  return { onOpen, onChanged, onError, ...view };
}

const section = () => screen.getByRole("region", { name: /^Artifacts/ });
const dropBox = () => screen.queryByText("Drop files here, or use Add files");
const fileOf = (name: string) => new File(["abc"], name, { type: "image/png" });

beforeEach(() => {
  vi.spyOn(window, "confirm").mockReturnValue(true);
});

afterEach(() => {
  vi.restoreAllMocks();
  for (const mock of Object.values(api)) mock.mockClear();
});

describe("ArtifactsSection rows", () => {
  it("lists an uploaded file once, with its chip, size, a download and a delete, and opens it", async () => {
    const { onOpen } = setup([artifact({})]);
    expect(section().textContent).toMatch(/Artifacts\s*·\s*1/);
    const rows = within(section()).getAllByRole("listitem");
    expect(rows).toHaveLength(1);
    const row = rows[0];
    expect(within(row).getByText("File")).toBeTruthy();
    expect(within(row).getByText(/\b3 B\b/)).toBeTruthy();
    expect(within(row).getByRole("button", { name: "Download screenshot.png" })).toBeTruthy();
    expect(within(row).getByRole("button", { name: "Delete screenshot.png" })).toBeTruthy();
    await userEvent.click(within(row).getByRole("button", { name: /^screenshot\.png$/ }));
    expect(onOpen).toHaveBeenCalledWith("a1");
  });

  it("downloads the artifact's one file", async () => {
    setup([artifact({})]);
    await userEvent.click(screen.getByRole("button", { name: "Download screenshot.png" }));
    expect(api.downloadArtifact).toHaveBeenCalledWith(expect.objectContaining({ id: "f1", filename: "screenshot.png" }));
  });

  it("lists an agent's plan with its chip, no size and no download, and opens it", async () => {
    const { onOpen } = setup([plan()]);
    const row = within(section()).getByRole("listitem");
    expect(within(row).getByText("Plan", { selector: ".chip" })).toBeTruthy();
    expect(within(row).queryByText(/\d+ (B|KB|kB|MB)\b/)).toBeNull();
    expect(within(row).queryByRole("button", { name: /^Download/ })).toBeNull();
    expect(within(row).getByRole("button", { name: "Delete Plan" })).toBeTruthy();
    await userEvent.click(within(row).getByRole("button", { name: /^Plan$/ }));
    expect(onOpen).toHaveBeenCalledWith("plan1");
  });

  it("shows an artifact with two files as one row with their count and total, and no download", () => {
    setup([
      artifact({
        id: "spec",
        title: "Spec",
        type: "spec",
        files: [
          { id: "f1", filename: "a.png", mime: "image/png", size: 1 },
          { id: "f2", filename: "b.png", mime: "image/png", size: 2 },
        ],
      }),
    ]);
    const rows = within(section()).getAllByRole("listitem");
    expect(rows).toHaveLength(1);
    expect(within(rows[0]).getByText(/2 files · 3 B/)).toBeTruthy();
    expect(within(rows[0]).queryByRole("button", { name: /^Download/ })).toBeNull();
  });

  it("has no New button", () => {
    setup([artifact({}), plan()]);
    expect(screen.queryByRole("button", { name: /^New/ })).toBeNull();
  });
});

describe("ArtifactsSection adding files", () => {
  it("+ Add files opens the picker, and each chosen file is uploaded as an artifact named after it", async () => {
    const { container, onChanged } = setup([]);
    const add = screen.getByRole("button", { name: /Add files/ });
    const input = container.querySelector<HTMLInputElement>('input[type="file"]');
    expect(input, "the hidden file picker").not.toBeNull();
    const click = vi.spyOn(input!, "click");
    await userEvent.click(add);
    expect(click).toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.change(input!, { target: { files: [fileOf("one.png"), fileOf("two.png")] } });
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(api.uploadArtifact).toHaveBeenCalledTimes(2);
    expect(api.uploadArtifact).toHaveBeenNthCalledWith(
      1,
      expect.objectContaining({ workspaceId: "w1", projectId: "p1", milestoneId: null, issueId: "i1", title: "one.png" }),
    );
    expect(api.uploadArtifact).toHaveBeenNthCalledWith(2, expect.objectContaining({ issueId: "i1", title: "two.png" }));
  });

  it("a file dropped on the section is uploaded the same way", async () => {
    const { onChanged } = setup([artifact({})]);
    const files = [fileOf("dropped.png")];
    const dataTransfer = { files, types: ["Files"] };
    const over = fireEvent.dragOver(section(), { dataTransfer });
    expect(over, "dragover must be accepted (preventDefault)").toBe(false);
    fireEvent.drop(section(), { dataTransfer });
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(api.uploadArtifact).toHaveBeenCalledTimes(1);
    expect(api.uploadArtifact).toHaveBeenCalledWith(expect.objectContaining({ issueId: "i1", title: "dropped.png" }));
  });

  it("a failed upload is reported", async () => {
    api.uploadArtifact.mockRejectedValueOnce(new Error("too big"));
    const { container, onError } = setup([]);
    const input = container.querySelector<HTMLInputElement>('input[type="file"]')!;
    fireEvent.change(input, { target: { files: [fileOf("big.png")] } });
    await waitFor(() => expect(onError).toHaveBeenCalledWith("too big"));
  });
});

describe("ArtifactsSection delete", () => {
  it("asks, deletes the artifact and reloads", async () => {
    const { onChanged } = setup([artifact({})]);
    await userEvent.click(screen.getByRole("button", { name: "Delete screenshot.png" }));
    expect(window.confirm).toHaveBeenCalled();
    expect(api.deleteArtifact).toHaveBeenCalledWith("a1");
    expect(api.removeArtifactFile).not.toHaveBeenCalled();
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
  });

  it("deletes an agent's plan the same way", async () => {
    setup([plan()]);
    await userEvent.click(screen.getByRole("button", { name: "Delete Plan" }));
    expect(api.deleteArtifact).toHaveBeenCalledWith("plan1");
  });

  it("does nothing when the person declines", async () => {
    vi.mocked(window.confirm).mockReturnValue(false);
    const { onChanged } = setup([artifact({})]);
    await userEvent.click(screen.getByRole("button", { name: "Delete screenshot.png" }));
    expect(api.deleteArtifact).not.toHaveBeenCalled();
    expect(onChanged).not.toHaveBeenCalled();
  });

  it("shows the server's refusal", async () => {
    api.deleteArtifact.mockRejectedValueOnce(new Error("only the owner may delete"));
    const { onError } = setup([artifact({})]);
    await userEvent.click(screen.getByRole("button", { name: "Delete screenshot.png" }));
    await waitFor(() => expect(onError).toHaveBeenCalledWith("only the owner may delete"));
  });
});

describe("ArtifactsSection drop box", () => {
  it("is shown when the section is empty", () => {
    setup([]);
    expect(dropBox()).not.toBeNull();
  });

  it("is gone once an artifact is listed", () => {
    setup([artifact({})]);
    expect(dropBox()).toBeNull();
  });

  it("comes back while a file is dragged over the panel", () => {
    setup([artifact({})], true);
    expect(dropBox()).not.toBeNull();
  });
});
