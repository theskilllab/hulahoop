import { useCallback, useEffect, useRef, useState } from "react";
// Imported through the module so a test that stands in for the requests reaches the hook too.
import { releaseCi, type CiLine, type Release } from "./releaseApi";

const message = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

/** Asks a saved release's CI; a failed read is an answer with no result, never a rejection. */
async function readCi(releaseId: string): Promise<CiLine> {
  try {
    return await releaseCi(releaseId);
  } catch (cause) {
    return { state: "none", failedCheck: null, problem: message(cause) };
  }
}

/**
 * The CI line of the release sheet. The server reads CI only for a saved
 * draft's fixed commit, so there is a line only while the typed target is the
 * saved one; it is asked when the draft is loaded and on request, never as the
 * target is typed. Only the answer to the latest question is kept.
 */
export function useReleaseCi(saved: Release | null, target: string) {
  const [read, setRead] = useState<{ releaseId: string; ci: CiLine } | null>(null);
  const [checking, setChecking] = useState(false);
  const ticket = useRef(0);
  const current = saved?.state === "draft" && target === saved.target;

  /** Reads the CI of a release just saved and answers it; used before the publish question. */
  const ask = useCallback(async (releaseId: string): Promise<CiLine> => {
    const mine = ++ticket.current;
    setChecking(true);
    const ci = await readCi(releaseId);
    if (mine === ticket.current) {
      setRead({ releaseId, ci });
      setChecking(false);
    }
    return ci;
  }, []);

  const savedId = saved?.state === "draft" ? saved.id : null;
  // Only the draft the sheet opened on is asked here; a draft saved from the
  // sheet is read by the save that made it.
  useEffect(() => {
    if (savedId && ticket.current === 0) void ask(savedId);
  }, [savedId, ask]);

  return {
    /** Null while there is nothing to show CI for. */
    ci: current && read?.releaseId === saved.id ? read.ci : null,
    checking: current && checking,
    again: () => {
      if (savedId) void ask(savedId);
    },
    read: ask,
  };
}
