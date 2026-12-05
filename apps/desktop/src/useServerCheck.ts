import { useCallback, useRef, useState } from "react";
import { checkServer } from "./serverCheck";

/** A check this quick is never mentioned. */
export const CHECKING_AFTER_MS = 400;
/** The longest the app waits for the check before it goes on; a later answer still raises the banner. */
export const CHECK_WAIT_MS = 5_000;
/** What the app says while it waits on the check alone. */
export const CHECKING_TEXT = "Checking compatibility…";

/**
 * The compatibility check as part of connecting. `start` sends it beside the
 * first load and returns a `wait` that the caller awaits once the load is in:
 * it holds the app for at most `CHECK_WAIT_MS`. `checking` turns true once
 * the check has been the only thing pending for `CHECKING_AFTER_MS`.
 */
export function useServerCheck() {
  const [checking, setChecking] = useState(false);
  // Only the newest connect may lower the notice another one raised.
  const ticket = useRef(0);

  const start = useCallback(() => {
    const check = checkServer();
    return async () => {
      const mine = ++ticket.current;
      let notice: ReturnType<typeof setTimeout> | undefined;
      let cap: ReturnType<typeof setTimeout> | undefined;
      try {
        notice = setTimeout(() => setChecking(true), CHECKING_AFTER_MS);
        await Promise.race([check, new Promise<void>((done) => (cap = setTimeout(done, CHECK_WAIT_MS)))]);
      } finally {
        clearTimeout(notice);
        clearTimeout(cap);
        if (mine === ticket.current) setChecking(false);
      }
    };
  }, []);

  return { checking, start };
}
