import { useCallback, useEffect, useRef, useState } from "react";
import { touches, useReloadOnChange } from "./changes";
// Imported through the module so a test that stands in for `loadRoutines` reaches the hook too.
import { loadRoutines, type Routine } from "./routineApi";

const NONE: Routine[] = [];

/**
 * A workspace's routines with their run history, loaded again when the server
 * says a routine or a firing changed. A failed load keeps the last list.
 */
export function useRoutines(workspaceId: string | null): { routines: Routine[]; reload: () => Promise<void> } {
  const [loaded, setLoaded] = useState<{ workspaceId: string | null; routines: Routine[] }>({
    workspaceId,
    routines: NONE,
  });
  const ticket = useRef(0);

  const reload = useCallback(async () => {
    const mine = ++ticket.current;
    if (!workspaceId) return;
    try {
      const routines = await loadRoutines(workspaceId);
      if (mine === ticket.current) setLoaded({ workspaceId, routines });
    } catch {
      // The rail count and the screen keep the last list; the next change or poll tries again.
    }
  }, [workspaceId]);

  useEffect(() => {
    void reload();
  }, [reload]);
  useReloadOnChange(reload, (change) => touches(change, ["routines", "routine_firings"]), workspaceId !== null);

  // Another workspace's routines are never shown, not even until the new ones land.
  const routines = loaded.workspaceId === workspaceId ? loaded.routines : NONE;
  return { routines, reload };
}
