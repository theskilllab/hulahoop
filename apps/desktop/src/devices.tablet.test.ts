/**
 * The iPad plan's additions to devices.ts (HUL-235 piece 1, D3 and D6/D7):
 * the sidebar's two groups, the width it opens from, and which views the
 * stage draws, where Lumi and Settings are screens only on a tablet.
 */
import { describe, expect, it } from "vitest";

import * as devices from "./devices";

type Additions = {
  RAIL_OPEN_FROM?: number;
  TABLET_RAIL?: { main: readonly string[]; workspace: readonly string[] };
  stageShows?: (device: devices.Device, view: string) => boolean;
};
const added = devices as unknown as Additions;

describe("the tablet sidebar's rows", () => {
  it("opens from 1000px", () => {
    expect(added.RAIL_OPEN_FROM).toBe(1000);
  });

  it("lists the five main rows, then the ten Workspace rows with Settings last", () => {
    expect(added.TABLET_RAIL?.main).toEqual(["inbox", "tasks", "lumi", "prs", "cost"]);
    expect(added.TABLET_RAIL?.workspace).toEqual([
      "projects",
      "milestones",
      "artifacts",
      "agents",
      "skills",
      "routines",
      "workflow",
      "activity",
      "connectors",
      "settings",
    ]);
  });

  it("never lists Workspace settings", () => {
    const all = [...(added.TABLET_RAIL?.main ?? []), ...(added.TABLET_RAIL?.workspace ?? [])];
    expect(all).toHaveLength(15);
    expect(all).not.toContain("workspace-settings");
  });
});

describe("stageShows", () => {
  const stageShows = (device: devices.Device, view: string) => {
    expect(added.stageShows, "devices.stageShows").toBeTypeOf("function");
    return added.stageShows!(device, view);
  };

  it.each(["lumi", "settings"])("draws %s as a screen on a tablet only", (view) => {
    expect(stageShows("tablet", view)).toBe(true);
    expect(stageShows("phone", view)).toBe(false);
    expect(stageShows("desktop", view)).toBe(false);
  });

  it.each([
    ["desktop", "milestones"],
    ["tablet", "milestones"],
    ["phone", "milestones"],
    ["phone", "prs"],
    ["tablet", "issue"],
    ["phone", "connect"],
    ["tablet", "workspace-settings"],
  ] as const)("agrees with showsView for %s %s", (device, view) => {
    expect(stageShows(device, view)).toBe(devices.showsView(device, view));
  });
});
