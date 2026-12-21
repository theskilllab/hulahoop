/**
 * Which screens each kind of device shows. The phone layout is chosen by the
 * window's width, so a narrow window on the Mac shows it too; a tablet is the
 * mobile shell at a wider width. A row's order is that device's navigation.
 */

/** The kinds of device the app lays itself out for. */
export type Device = "desktop" | "tablet" | "phone";

/** Below this width the app is laid out for a phone. */
export const PHONE_BELOW = 700;

/** Every screen a device can list. */
export type ScreenName =
  | "inbox"
  | "tasks"
  | "projects"
  | "milestones"
  | "artifacts"
  | "agents"
  | "skills"
  | "routines"
  | "workflow"
  | "connectors"
  | "cost"
  | "prs"
  | "activity"
  | "settings"
  | "workspace-settings"
  | "lumi";

/** How navigation names and draws each screen. */
export const SCREEN_INFO: Record<ScreenName, { label: string; icon: string }> = {
  inbox: { label: "Inbox", icon: "inbox" },
  tasks: { label: "Tasks", icon: "tasks" },
  projects: { label: "Projects", icon: "folder" },
  milestones: { label: "Milestones", icon: "flag" },
  artifacts: { label: "Artifacts", icon: "file" },
  agents: { label: "Agents", icon: "bot" },
  skills: { label: "Skills", icon: "book" },
  routines: { label: "Routines", icon: "clock" },
  workflow: { label: "Workflow", icon: "flow" },
  connectors: { label: "Connectors", icon: "plug" },
  cost: { label: "Cost control", icon: "coin" },
  prs: { label: "Pull requests", icon: "pr" },
  activity: { label: "Activity", icon: "activity" },
  settings: { label: "Settings", icon: "gear" },
  "workspace-settings": { label: "Workspace settings", icon: "gear" },
  lumi: { label: "Lumi", icon: "spark" },
};

const MAC_SCREENS: readonly ScreenName[] = [
  "inbox",
  "tasks",
  "projects",
  "milestones",
  "artifacts",
  "agents",
  "skills",
  "routines",
  "workflow",
  "connectors",
  "cost",
  "prs",
  "activity",
  "settings",
  "workspace-settings",
  "lumi",
];

/** The screens each device shows, in the order of its navigation. */
export const DEVICE_SCREENS: Record<Device, readonly ScreenName[]> = {
  desktop: MAC_SCREENS,
  // Workspace settings are a Mac-only screen. The tablet's sidebar draws
  // TABLET_RAIL, and its stage draws Lumi and Settings as screens (stageShows).
  tablet: MAC_SCREENS.filter((name) => name !== "workspace-settings"),
  phone: ["inbox", "tasks", "prs", "cost", "settings", "lumi"],
};

/** The device a window of `width` is laid out for. */
export function deviceFor(width: number, mobileShell: boolean): Device {
  if (width < PHONE_BELOW) return "phone";
  return mobileShell ? "tablet" : "desktop";
}

/** True when `device` lists `screen`. */
export function shows(device: Device, screen: ScreenName): boolean {
  return DEVICE_SCREENS[device].includes(screen);
}

/** The view names App can show on `device`; `issue` goes with `tasks`, `connect` is always allowed. */
export function showsView(device: Device, view: string): boolean {
  if (view === "connect") return true;
  const screen = view === "issue" ? "tasks" : view;
  return (DEVICE_SCREENS[device] as readonly string[]).includes(screen);
}

/** From this width the tablet's sidebar starts open; below it, folded to icons. */
export const RAIL_OPEN_FROM = 1000;

/** The tablet sidebar's rows, in order: the main group, then the group named Workspace. */
export const TABLET_RAIL: { main: readonly ScreenName[]; workspace: readonly ScreenName[] } = {
  main: ["inbox", "tasks", "lumi", "prs", "cost"],
  workspace: ["projects", "milestones", "artifacts", "agents", "skills", "routines", "workflow", "activity", "connectors", "settings"],
};

/** Views only a tablet draws in its stage; elsewhere Lumi is the pill or a full screen, and Settings a dialog. */
const TABLET_STAGE_ONLY: readonly string[] = ["lumi", "settings"];

/** True when App's stage draws `view` on `device`: as `showsView`, except that Lumi and Settings are screens on a tablet only. */
export function stageShows(device: Device, view: string): boolean {
  if (TABLET_STAGE_ONLY.includes(view)) return device === "tablet";
  return showsView(device, view);
}

/** Screens reached from somewhere other than the navigation on every device. */
const OFF_NAV: readonly ScreenName[] = ["workspace-settings", "lumi"];

/** The device's navigation, in order: its row without "workspace-settings" and "lumi";
 *  on desktop and tablet also without "settings" (the rail has no Settings row). */
export function navOf(device: Device): ScreenName[] {
  const hidden: readonly ScreenName[] = device === "phone" ? OFF_NAV : [...OFF_NAV, "settings"];
  return DEVICE_SCREENS[device].filter((name) => !hidden.includes(name));
}

/** The name of the screen a view is drawn under, for a Back that returns to it: a task is under Tasks, and so is a view with no screen of its own. */
export function screenLabelOf(view: string): string {
  const screen = view === "issue" ? "tasks" : view;
  return (SCREEN_INFO as Record<string, { label: string } | undefined>)[screen]?.label ?? SCREEN_INFO.tasks.label;
}
