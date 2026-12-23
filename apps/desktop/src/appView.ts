/** The screen App shows, with what that screen needs to open on. */
export type View =
  | { name: "inbox" }
  | { name: "tasks" }
  | { name: "projects" }
  | { name: "milestones" }
  | { name: "artifacts" }
  | { name: "agents" }
  | { name: "skills" }
  | { name: "routines"; selected?: string }
  | { name: "workflow" }
  | { name: "connectors" }
  | { name: "cost" }
  | { name: "prs" }
  | { name: "activity" }
  | { name: "issue"; id: string }
  | { name: "lumi" }
  | { name: "settings" }
  | { name: "connect" };
