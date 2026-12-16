import { useState } from "react";
import { useUpdateAnswer, useUpdateState, type UpdateAnswer } from "../appUpdate";
import { retryNow, useConnection } from "../connection";
import { useOutdated, useOutdatedScreens } from "../serverAge";
import { useDevice } from "../useDevice";
import Sheet from "./Sheet";
import "./ConnectionBanner.css";

/** What the banner says now: a short line for the phone, the whole sentence, and the one thing to do. */
export interface BannerState {
  /** The phone's line, short enough for one line on the narrowest screen. */
  line: string;
  sentence: string;
  /** The screens that failed for this reason; empty for a lost connection. */
  screens: readonly string[];
  action?: { label: string; run: () => void };
}

/**
 * One line along the bottom of the window while the app cannot hear the server,
 * or while the server lacks something the app asked of it. A lost or
 * refused connection takes the line over: it is the more urgent of the two.
 * While the server lacks something it leaves the row to the update banner
 * whenever that one has a state to show, since the app's own update may be the
 * fix. It shows nothing otherwise: there is no "online" indicator. On a phone
 * the line is short and opens a sheet with the rest.
 */
export function ConnectionBanner({ onSignIn }: { onSignIn: () => void }) {
  const state = useBannerState(onSignIn);
  const phone = useDevice() === "phone";
  if (!state) return null;
  if (phone) return <PhoneBanner state={state} />;
  return (
    <div className="conn-banner" role="status">
      <span>
        {state.sentence}
        {affected(state.screens)}
      </span>
      {state.action ? (
        <button className="linkbtn" onClick={state.action.run}>
          {state.action.label}
        </button>
      ) : null}
    </div>
  );
}

function useBannerState(onSignIn: () => void): BannerState | null {
  const connection = useConnection();
  const outdated = useOutdated();
  const screens = useOutdatedScreens();
  const update = useUpdateState();
  const answer = useUpdateAnswer();
  if (connection === "refused") {
    return { line: "Signed out of the server", sentence: "Signed out of the server.", screens: [], action: { label: "Sign in", run: onSignIn } };
  }
  if (connection === "down") {
    return {
      line: "Reconnecting…",
      sentence: "Connection to the server lost. Reconnecting…",
      screens: [],
      action: { label: "Retry now", run: retryNow },
    };
  }
  if (!outdated || update.kind !== "none") return null;
  return { ...mismatch(answer), screens };
}

/** The one line on a phone; pressed, a sheet with the sentence, the screens affected and the action. */
function PhoneBanner({ state }: { state: BannerState }) {
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  const named = affected(state.screens, Infinity).trim();
  const action = state.action;
  return (
    <div className="conn-banner" role="status">
      <button type="button" className="conn-banner-line" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <span>{state.line}</span>
      </button>
      {open ? (
        <Sheet title={state.line} onClose={close}>
          <p>{state.sentence}</p>
          {named ? <p>{named}</p> : null}
          {action ? (
            <button
              type="button"
              className="primary"
              onClick={() => {
                action.run();
                close();
              }}
            >
              {action.label}
            </button>
          ) : null}
        </Sheet>
      ) : null}
    </div>
  );
}

/**
 * Blames the server only once the app knows no newer version of itself
 * exists; until then, or when it could not find out, it blames neither side.
 */
function mismatch(answer: UpdateAnswer): { line: string; sentence: string } {
  if (answer === "none" || answer === "unasked") {
    return { line: "Server is older than the app", sentence: "This server is older than the app needs. Update the server." };
  }
  return { line: "App and server versions differ", sentence: "The app and the server are not the same version. They should match." };
}

/** How many screens the Mac's line names before it only counts the rest. */
const NAMED_SCREENS = 3;

/** " Affected: Tasks, Agents and 2 more." or nothing when no screen is known. */
export function affected(screens: readonly string[], limit = NAMED_SCREENS): string {
  if (screens.length === 0) return "";
  const named = screens.slice(0, limit).join(", ");
  const rest = screens.length - limit;
  return rest > 0 ? ` Affected: ${named} and ${rest} more.` : ` Affected: ${named}.`;
}
