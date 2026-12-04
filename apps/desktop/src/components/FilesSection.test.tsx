import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TaskFile } from "../api";
import FilesSection from "./FilesSection";

const api = vi.hoisted(() => ({
  deleteArtifact: vi.fn(async () => true),
  removeArtifactFile: vi.fn(async () => undefined),
}));

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  deleteArtifact: api.deleteArtifact,
  removeArtifactFile: api.removeArtifactFile,
}));

const taskFile = (over: Partial<TaskFile>): TaskFile => ({
  id: "f1",
  artifactId: "a1",
  title: "Upload",
  filename: "upload.bin",
  mime: "application/octet-stream",
  size: 3,
  createdAt: "2026-01-01T00:00:00Z",
  whole: true,
  ...over,
});

function renderFiles(files: TaskFile[]) {
  const onChanged = vi.fn();
  render(
    <FilesSection files={files} workspaceId="w1" projectId={null} issueId="i1" onChanged={onChanged} onError={vi.fn()} />,
  );
  return onChanged;
}

describe("FilesSection remove", () => {
  beforeEach(() => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    api.deleteArtifact.mockClear();
    api.removeArtifactFile.mockClear();
  });

  // A plain upload is the whole artifact: removing it must leave no empty
  // artifact behind on the Artifacts page.
  it("removes the artifact when the file is all it holds", async () => {
    const onChanged = renderFiles([taskFile({ id: "f1", artifactId: "a1", filename: "upload.bin", whole: true })]);
    await userEvent.click(screen.getByRole("button", { name: "Remove upload.bin" }));
    expect(api.deleteArtifact).toHaveBeenCalledWith("a1");
    expect(api.removeArtifactFile).not.toHaveBeenCalled();
    expect(onChanged).toHaveBeenCalled();
  });

  // A spec's attachment is one file of a document: removing it keeps the spec.
  it("removes only the file when the artifact holds more", async () => {
    const onChanged = renderFiles([
      taskFile({ id: "f2", artifactId: "spec", title: "Spec", filename: "diagram.png", mime: "image/png", whole: false }),
    ]);
    await userEvent.click(screen.getByRole("button", { name: "Remove diagram.png" }));
    expect(api.removeArtifactFile).toHaveBeenCalledWith("f2");
    expect(api.deleteArtifact).not.toHaveBeenCalled();
    expect(onChanged).toHaveBeenCalled();
  });
});
