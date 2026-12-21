/**
 * Artifacts at 820 on a tablet (iPad piece 3, D5, T5): the screen arrives with
 * the full table in `.asplit.nodetail`; opening an artifact puts it beside the
 * table in a pane titled Artifact; its close button returns to the full table;
 * picking again reopens. On the Mac an open artifact still replaces the table.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Artifact, IssueSummary, Milestone, Project } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), createArtifact: vi.fn(), deleteArtifact: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { atTablet, leaveTablet } from "../test/tablet";
import Artifacts from "./Artifacts";

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const projects = [{ id: "p1", name: "Balance", prefix: "BAL", color: "#2f7ad8", repos: [] }] as Project[];
const milestones = [] as Milestone[];
const issues = [{ id: "i1", key: "BAL-1", title: "Fix login", projectId: "p1", status: "in_progress" }] as unknown as IssueSummary[];

const art = (over: Partial<Artifact>): Artifact =>
  ({
    id: "a",
    projectId: null,
    milestoneId: null,
    issueId: null,
    title: "Untitled",
    type: "file",
    content: "",
    files: [],
    author: "Rina",
    authorIsAgent: false,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    ...over,
  }) as Artifact;

const list = [
  art({ id: "a1", title: "Login plan", type: "plan", issueId: "i1", projectId: "p1", updatedAt: "2026-03-01T00:00:00Z" }),
  art({ id: "a2", title: "Launch report", type: "report", projectId: "p1", updatedAt: "2026-02-01T00:00:00Z" }),
] as Artifact[];

function setup() {
  return render(
    <Artifacts workspaceId="w1" projects={projects} milestones={milestones} issues={issues} artifacts={list} onChanged={vi.fn()} />,
  );
}

const table = () => document.querySelector<HTMLElement>(".alist");
const rowFor = (title: string) =>
  Array.from(document.querySelectorAll<HTMLElement>(".arow:not(.head)")).find((row) => row.textContent?.includes(title)) as HTMLElement;
const split = () => document.querySelector<HTMLElement>(".asplit");
const detail = () => document.querySelector<HTMLElement>(".art-detail");
const closeButton = () => screen.queryByRole("button", { name: "Close Artifacts detail" });

beforeEach(() => {
  api.deleteArtifact.mockResolvedValue(true);
  api.gql.mockResolvedValue({});
});

describe("Artifacts on a tablet", () => {
  beforeEach(async () => {
    await atTablet();
  });
  afterEach(() => leaveTablet());

  it("arrives with the full table and no close button", () => {
    setup();
    expect(split()).toBeTruthy();
    expect(split()!.classList.contains("nodetail")).toBe(true);
    expect(split()!.querySelector(".asplit-list .alist")).toBeTruthy();
    expect(split()!.querySelector(".asplit-detail")).toBeNull();
    expect(detail()).toBeNull();
    expect(closeButton()).toBeNull();
  });

  it("opens an artifact beside the table, in a pane titled Artifact", async () => {
    setup();
    await userEvent.click(rowFor("Login plan"));
    expect(split()).toBeTruthy();
    expect(split()!.classList.contains("nodetail")).toBe(false);
    expect(table()).toBeTruthy();
    expect(split()!.querySelector(".asplit-list .alist")).toBeTruthy();
    const pane = split()!.querySelector(".asplit-detail .detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Artifact");
    expect(within(pane).getByRole("button", { name: "Close Artifacts detail" })).toBeTruthy();
    expect(pane.querySelector(".art-detail")).toBeTruthy();
  });

  it("returns to the full table on close", async () => {
    setup();
    await userEvent.click(rowFor("Login plan"));
    await userEvent.click(closeButton()!);
    expect(split()!.classList.contains("nodetail")).toBe(true);
    expect(detail()).toBeNull();
    expect(closeButton()).toBeNull();
    expect(table()).toBeTruthy();
  });

  it("opens again on a second pick", async () => {
    setup();
    await userEvent.click(rowFor("Login plan"));
    await userEvent.click(closeButton()!);
    await userEvent.click(rowFor("Launch report"));
    expect(split()!.classList.contains("nodetail")).toBe(false);
    expect(detail()?.textContent).toContain("Launch report");
    expect(closeButton()).toBeTruthy();
  });
});

describe("Artifacts on the Mac", () => {
  it("has no split, and an open artifact replaces the table", async () => {
    setup();
    expect(split()).toBeNull();
    expect(table()).toBeTruthy();
    await userEvent.click(rowFor("Login plan"));
    expect(split()).toBeNull();
    expect(detail()).toBeTruthy();
    expect(table()).toBeNull();
    expect(closeButton()).toBeNull();
  });
});
