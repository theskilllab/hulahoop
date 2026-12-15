import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ReleaseRow } from "../releaseApi";
import ReleasesSection from "./ReleasesSection";

const row = (over: Partial<ReleaseRow>): ReleaseRow => ({
  id: "r1",
  milestoneId: "m1",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.0.0",
  name: null,
  state: "draft",
  prerelease: false,
  taskCount: 3,
  date: "2026-03-01T12:00:00Z",
  ...over,
});

const releases = [
  row({ id: "d", version: "v1.1.0-rc1", repoName: "app", state: "draft", prerelease: true, taskCount: 4, date: "2026-05-02T12:00:00Z" }),
  row({ id: "p1", version: "v1.0.0", name: "Spring", repoName: "server", state: "published", taskCount: 7, date: "2026-03-01T12:00:00Z" }),
  row({ id: "p2", version: "v1.0.0", repoName: "app", state: "published", taskCount: 1, date: "2026-03-02T12:00:00Z" }),
];

function setup(list: ReleaseRow[], missingContentsWrite?: boolean) {
  const onNew = vi.fn();
  const onOpen = vi.fn();
  const view = render(<ReleasesSection releases={list} onNew={onNew} onOpen={onOpen} missingContentsWrite={missingContentsWrite} />);
  return { onNew, onOpen, view };
}

const rowFor = (container: HTMLElement, id: string) => {
  const rows = [...container.querySelectorAll<HTMLElement>(".mt-list .mt-row")];
  const order = ["d", "p2", "p1"];
  return rows[order.indexOf(id)];
};

describe("ReleasesSection", () => {
  it("counts the releases in its heading and offers New release", async () => {
    const { onNew } = setup(releases);
    expect(screen.getByText(/Releases · 3/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "New release" }));
    expect(onNew).toHaveBeenCalled();
  });

  it("lists the same version together, newest first", () => {
    const { view } = setup(releases);
    const versions = [...view.container.querySelectorAll(".mt-list .mt-row .mt-main")].map(
      (main) => main.querySelector(".mono")?.textContent,
    );
    expect(versions).toEqual(["v1.1.0-rc1", "v1.0.0", "v1.0.0"]);
  });

  it("shows each row's chips, repository, name, task count and date", () => {
    const { view } = setup(releases);
    const draft = within(rowFor(view.container, "d"));
    expect(draft.getByText("Draft").className).toMatch(/\bchip\b.*\bdashed\b|\bdashed\b.*\bchip\b/);
    expect(draft.getByText("Pre-release").classList.contains("chip")).toBe(true);
    expect(draft.getByText("app")).toBeTruthy();
    expect(draft.getByText(/4 tasks/)).toBeTruthy();
    expect(draft.queryByText("Published")).toBeNull();

    const published = within(rowFor(view.container, "p1"));
    expect(published.getByText("Published").className).toMatch(/\bchip\b.*\bok\b|\bok\b.*\bchip\b/);
    expect(published.getByText("Spring")).toBeTruthy();
    expect(published.getByText("server")).toBeTruthy();
    expect(published.getByText(/7 tasks/)).toBeTruthy();
    expect(published.queryByText("Pre-release")).toBeNull();
    expect(rowFor(view.container, "p1").textContent).toMatch(/Mar 1/);
  });

  it("opens a release from its row", async () => {
    const { onOpen, view } = setup(releases);
    await userEvent.click(rowFor(view.container, "p1").querySelector("button.mt-main") as HTMLElement);
    expect(onOpen).toHaveBeenCalledWith("p1");
  });

  it("shows the empty section with New release when there are none", () => {
    setup([]);
    expect(screen.getByText(/Releases · 0/)).toBeTruthy();
    expect(screen.getByText("No releases yet")).toBeTruthy();
    expect(screen.getByRole("button", { name: "New release" })).toBeTruthy();
  });

  it("shows Missing · Contents write in the header when the connection lacks it", () => {
    const { view } = setup(releases, true);
    const chip = screen.getByText("Missing · Contents write").closest(".chip") as HTMLElement;
    expect(chip.className).toMatch(/\bwarn\b/);
    expect(chip.title).toBe("Publishing needs Contents write on the GitHub connection");
    expect(view.container.querySelector(".rel-head")?.contains(chip)).toBe(true);
  });

  it("shows no permission chip when nothing is missing", () => {
    setup(releases, false);
    expect(screen.queryByText("Missing · Contents write")).toBeNull();
    setup(releases);
    expect(screen.queryByText("Missing · Contents write")).toBeNull();
  });
});
