import type { ActivityLine } from "../api";

/** An agent's activity log: a time and a sentence per step, newest first. */
export default function AgentLog(_props: { workspaceId: string; agentId: string; onOpen: (line: ActivityLine) => void }) {
  return null;
}
