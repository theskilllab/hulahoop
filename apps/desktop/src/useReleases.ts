import { useCallback, useEffect, useRef, useState } from "react";
import { touches, useReloadOnChange } from "./changes";
// Imported through the module so a test that stands in for the requests reaches the hooks too.
import { contentsWriteMissing, issueRelease, milestoneReleases, type IssueRelease, type ReleaseRow } from "./releaseApi";

const NONE: ReleaseRow[] = [];
const RELEASE_TABLES = ["releases"];

/**
 * Loads `ask` for `key` now and whenever the server says a release changed.
 * A failed load keeps the last answer; an answer for an older key is dropped.
 */
function useReleaseRead<T>(key: string | null, ask: (key: string) => Promise<T>, empty: T): T {
  const [loaded, setLoaded] = useState<{ key: string | null; value: T }>({ key, value: empty });
  const ticket = useRef(0);

  const reload = useCallback(async () => {
    const mine = ++ticket.current;
    if (!key) return;
    try {
      const value = await ask(key);
      if (mine === ticket.current) setLoaded({ key, value });
    } catch {
      // The next change or poll tries again.
    }
  }, [key, ask]);

  useEffect(() => {
    void reload();
  }, [reload]);
  useReloadOnChange(reload, (change) => touches(change, RELEASE_TABLES), key !== null);

  return loaded.key === key ? loaded.value : empty;
}

/** The releases made from a milestone, kept current. */
export function useMilestoneReleases(milestoneId: string | null): ReleaseRow[] {
  return useReleaseRead(milestoneId, milestoneReleases, NONE);
}

/** Which release brought a done task; null for a task that is not done. */
export function useIssueRelease(issue: { id: string; status: string }): IssueRelease {
  return useReleaseRead(issue.status === "done" ? issue.id : null, issueRelease, null);
}

/** Whether the key's repositories, joined by commas, include one whose connection lacks Contents write. */
async function anyMissing(repoIds: string): Promise<boolean> {
  const answers = await Promise.all(repoIds.split(",").map((id) => contentsWriteMissing(id)));
  return answers.includes(true);
}

/** Whether publishing on one of the repositories lacks Contents write; false until known. */
export function useContentsWriteMissing(repoIds: string[]): boolean {
  return useReleaseRead(repoIds.length ? repoIds.join(",") : null, anyMissing, false);
}
