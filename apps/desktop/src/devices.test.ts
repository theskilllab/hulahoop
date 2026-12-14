import { describe, expect, it } from "vitest";
import { DEVICE_SCREENS, PHONE_BELOW, SCREEN_INFO, deviceFor, navOf, shows, showsView, type ScreenName } from "./devices";

// Contract: the plan's `src/devices.ts` (D1, D3, D4, D9). One table says which
// screens each device shows, and its row order is that device's navigation.

const MAC_ROW: ScreenName[] = [
  "inbox", "tasks", "projects", "milestones", "artifacts", "agents", "skills", "routines", "workflow",
  "connectors", "cost", "prs", "activity", "settings", "workspace-settings", "lumi",
];

describe("deviceFor", () => {
  it("is a phone below 700px and not at 700px", () => {
    expect(PHONE_BELOW).toBe(700);
    expect(deviceFor(699, false)).toBe("phone");
    expect(deviceFor(700, false)).toBe("desktop");
    expect(deviceFor(390, false)).toBe("phone");
  });

  it("is a phone below 700px under the mobile shell too", () => {
    expect(deviceFor(699, true)).toBe("phone");
    expect(deviceFor(390, true)).toBe("phone");
  });

  it("is a tablet at 700px and wider under the mobile shell, and desktop without it", () => {
    expect(deviceFor(700, true)).toBe("tablet");
    expect(deviceFor(1024, true)).toBe("tablet");
    expect(deviceFor(1024, false)).toBe("desktop");
  });
});

describe("DEVICE_SCREENS", () => {
  it("lists today's rail order on desktop, then Settings, Workspace settings and Lumi", () => {
    expect([...DEVICE_SCREENS.desktop]).toEqual(MAC_ROW);
  });

  it("lists the same on a tablet without Workspace settings", () => {
    expect([...DEVICE_SCREENS.tablet]).toEqual(MAC_ROW.filter((name) => name !== "workspace-settings"));
  });

  it("lists Inbox, Tasks, Pull requests, Cost, Settings and Lumi on a phone, in that order", () => {
    expect([...DEVICE_SCREENS.phone]).toEqual(["inbox", "tasks", "prs", "cost", "settings", "lumi"]);
  });

  it("names every screen with the rail's labels and icons", () => {
    expect(SCREEN_INFO.inbox).toEqual({ label: "Inbox", icon: "inbox" });
    expect(SCREEN_INFO.tasks).toEqual({ label: "Tasks", icon: "tasks" });
    expect(SCREEN_INFO.cost).toEqual({ label: "Cost control", icon: "coin" });
    expect(SCREEN_INFO.prs).toEqual({ label: "Pull requests", icon: "pr" });
    expect(SCREEN_INFO.settings).toEqual({ label: "Settings", icon: "gear" });
    expect(SCREEN_INFO["workspace-settings"]).toEqual({ label: "Workspace settings", icon: "gear" });
    expect(SCREEN_INFO.lumi).toEqual({ label: "Lumi", icon: "spark" });
    for (const name of MAC_ROW) expect(SCREEN_INFO[name], name).toBeTruthy();
  });
});

describe("shows", () => {
  it("never shows Workspace settings on a tablet or a phone", () => {
    expect(shows("tablet", "workspace-settings")).toBe(false);
    expect(shows("phone", "workspace-settings")).toBe(false);
    expect(shows("desktop", "workspace-settings")).toBe(true);
  });

  it("shows on a phone only what its row lists", () => {
    expect(shows("phone", "inbox")).toBe(true);
    expect(shows("phone", "milestones")).toBe(false);
    expect(shows("phone", "agents")).toBe(false);
  });
});

describe("showsView", () => {
  it("lets a phone open a task, which goes with Tasks", () => {
    expect(showsView("phone", "issue")).toBe(true);
  });

  it("does not let a phone show Milestones", () => {
    expect(showsView("phone", "milestones")).toBe(false);
  });

  it("does not let a phone show any screen that is not on iPhone", () => {
    const missing = ["agents", "milestones", "artifacts", "routines", "projects", "skills", "workflow", "connectors", "activity", "workspace-settings"];
    for (const name of missing) expect(showsView("phone", name), name).toBe(false);
  });

  it("lets a phone show its five tabs and Lumi", () => {
    for (const name of ["inbox", "tasks", "prs", "cost", "settings", "lumi"]) expect(showsView("phone", name), name).toBe(true);
  });

  it("always allows the sign-in screen", () => {
    for (const device of ["desktop", "tablet", "phone"] as const) expect(showsView(device, "connect"), device).toBe(true);
  });

  it("allows every rail screen on desktop", () => {
    for (const name of ["inbox", "tasks", "milestones", "agents", "activity", "issue"]) expect(showsView("desktop", name), name).toBe(true);
  });
});

describe("navOf", () => {
  it("is the five phone tabs, without Workspace settings and Lumi", () => {
    expect(navOf("phone")).toEqual(["inbox", "tasks", "prs", "cost", "settings"]);
  });

  it("is the rail's 13 rows on desktop and tablet, with no Settings row", () => {
    const rail = MAC_ROW.filter((name) => !["settings", "workspace-settings", "lumi"].includes(name));
    expect(rail).toHaveLength(13);
    expect(navOf("desktop")).toEqual(rail);
    expect(navOf("tablet")).toEqual(rail);
  });
});
