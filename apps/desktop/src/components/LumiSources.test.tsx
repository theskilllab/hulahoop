/**
 * The sources under Lumi's answer: the tasks it read, then the artifacts it
 * read, each a link that opens it. All names here are invented.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { LumiArtifactSource, LumiSource } from "../api";
import LumiSources from "./LumiSources";

const tasks: LumiSource[] = [{ issueId: "i1", key: "EX-1", title: "Write the brief" }];
const artifacts: LumiArtifactSource[] = [
  { artifactId: "a1", title: "Launch notes", attachedTo: "Launch" },
  { artifactId: "a2", title: "Loose page", attachedTo: "" },
];

function renderSources(sources: LumiSource[], read: LumiArtifactSource[]) {
  const onOpen = vi.fn();
  const onOpenArtifact = vi.fn();
  const view = render(
    <LumiSources
      sources={sources}
      artifacts={read}
      onOpen={onOpen}
      onOpenArtifact={onOpenArtifact}
    />,
  );
  return { ...view, onOpen, onOpenArtifact };
}

describe("LumiSources", () => {
  it("shows the tasks, then the artifacts by title with what keeps them", () => {
    renderSources(tasks, artifacts);
    expect(screen.getByText("Sources:")).toBeTruthy();
    const links = screen.getAllByRole("button");
    expect(links.map((link) => link.textContent)).toEqual([
      "EX-1",
      "Launch notes",
      "Loose page",
    ]);
    expect(links[0].getAttribute("title")).toBe("Write the brief");
    expect(links[1].getAttribute("title")).toBe("Launch");
    expect(links[2].hasAttribute("title")).toBe(false);
  });

  it("shows artifacts when Lumi read no task", () => {
    renderSources([], artifacts);
    expect(screen.getByText("Sources:")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Launch notes" })).toBeTruthy();
  });

  it("renders nothing when Lumi read nothing", () => {
    const { container } = renderSources([], []);
    expect(container.innerHTML).toBe("");
  });

  it("opens an artifact by its id, not as a task", async () => {
    const { onOpen, onOpenArtifact } = renderSources(tasks, artifacts);
    await userEvent.click(screen.getByRole("button", { name: "Launch notes" }));
    expect(onOpenArtifact).toHaveBeenCalledWith("a1");
    expect(onOpen).not.toHaveBeenCalled();
  });
});
