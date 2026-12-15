import { useCallback, useEffect, useRef, type Dispatch } from "react";
import { touches, useReloadOnChange } from "./changes";
import type { FormAction, FormState } from "./releaseForm";
// Imported through the module so a test that stands in for the requests reaches the hook too.
import { writeReleaseNotes } from "./releaseApi";

/** How long the ticks must rest before the notes are asked for again. */
const TICK_PAUSE_MS = 2000;

const message = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

/**
 * Asks the server to write the sheet's notes: when the sheet opens on a
 * repository and once a burst of ticks has rested, only while the person has
 * not touched the notes, and when a button asks. While a writing runs, a change
 * to the writings asks the preview again (`reload`), which brings the text.
 */
export function useReleaseNotes({
  state,
  dispatch,
  target,
  published,
  reload,
}: {
  state: FormState;
  dispatch: Dispatch<FormAction>;
  target: string | null;
  published: boolean;
  reload: () => Promise<unknown>;
}) {
  const latest = useRef({ state, target });
  latest.current = { state, target };
  const ticket = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const write = useCallback(
    async (again: boolean) => {
      const { state: now, target: at } = latest.current;
      if (!again && now.notes !== null) return;
      const mine = ++ticket.current;
      try {
        const writing = await writeReleaseNotes(now.repoId, at, now.leftOut, again);
        if (mine === ticket.current) dispatch({ type: "writing", writing });
      } catch (cause) {
        // An automatic ask that fails leaves the plain lines; only a pressed button says why.
        if (again && mine === ticket.current) dispatch({ type: "refused", message: message(cause) });
      }
    },
    [dispatch],
  );

  useEffect(() => {
    if (state.repoId && !published) void write(false);
  }, [state.repoId, published, write]);

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  useReloadOnChange(reload, (change) => touches(change, ["release_writings"]), state.writing.state === "writing" && !published);

  return {
    /** A task was ticked or unticked: ask once the ticks rest. */
    ticked() {
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => void write(false), TICK_PAUSE_MS);
    },
    /** Write the untouched notes again. */
    again() {
      void write(true);
    },
    /** Drop the person's notes, write them again, and show the server's text meanwhile. */
    replace() {
      dispatch({ type: "notesReset" });
      void write(true).then(reload);
    },
  };
}
