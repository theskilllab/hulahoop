import { useEffect, useState } from "react";
import type { LumiMessage } from "./api";
import { readSeen, seenAfter, unreadReports, writeSeen } from "./lumiUnread";

const NONE: LumiMessage[] = [];

/**
 * The reports this person has not seen on this device; none while the panel
 * is open or before a load. Opening the panel marks everything loaded as seen.
 */
export function useLumiUnread(workspaceId: string, messages: LumiMessage[] | null, open: boolean): LumiMessage[] {
  const [seen, setSeen] = useState(() => ({ workspaceId, at: readSeen(workspaceId) }));
  // Another workspace's value is never used, not even for the render before the state catches up.
  const seenAt = seen.workspaceId === workspaceId ? seen.at : readSeen(workspaceId);

  useEffect(() => {
    if (messages === null) return;
    const next = seenAfter(seenAt, messages, open);
    if (next === seenAt) return;
    writeSeen(workspaceId, next);
    setSeen({ workspaceId, at: next });
  }, [workspaceId, messages, open, seenAt]);

  if (open || messages === null || seenAt === null) return NONE;
  return unreadReports(messages, seenAt);
}
