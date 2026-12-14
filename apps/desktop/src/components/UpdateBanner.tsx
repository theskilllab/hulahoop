import { useEffect } from "react";
import {
  dismissUpdate,
  installUpdate,
  startUpdateChecks,
  useOfferedNotes,
  useUpdateState,
  type Blocked,
  type UpdateState,
} from "../appUpdate";
import { useConnection } from "../connection";
import { useOutdated, useOutdatedScreens } from "../serverAge";
import { openOfferNotes } from "../whatsNew";
import { affected } from "./ConnectionBanner";
import { UpdatedLine } from "./UpdatedLine";
import "./ConnectionBanner.css";
import "./UpdateBanner.css";

const LOCAL_RUN = " A local run is active; it installs when the run has finished.";
const UNREACHABLE = " This Mac's own server did not answer, so the app could not check for an active run.";

/** What the banner says about an update, and which of its buttons show. */
export interface Line {
  text: string;
  /** The label of the button that installs, or null when there is none. */
  install: string | null;
  dismiss: boolean;
}

/** A run blocks the install until it ends, and the offer comes back by itself, so there is nothing to press. */
function availableLine(offer: string, serverLacks: boolean, blocked: Blocked): Line {
  if (blocked === "run") return { text: offer + LOCAL_RUN, install: null, dismiss: true };
  if (blocked === "unreachable") {
    return { text: offer + UNREACHABLE, install: serverLacks ? "Update anyway" : "Install anyway", dismiss: true };
  }
  return { text: offer, install: serverLacks ? "Update anyway" : "Restart to update", dismiss: true };
}

/** While the server lacks something, an offer says the app is the older side and names the screens affected. */
function offerText(version: string, serverLacks: boolean, outdated: readonly string[] | null): string {
  if (serverLacks) return `Version ${version} needs a newer server. Update the server first.` + affected(outdated ?? []);
  if (outdated) return "This app is out of date. Update the app." + affected(outdated);
  return `Version ${version} is available.`;
}

/**
 * The banner's words and buttons for an update; the "What's new" dialog uses
 * it too, so its restart button follows the same rules. `outdated` holds the
 * affected screens while the server lacks something, else null.
 */
export function updateLine(state: Exclude<UpdateState, { kind: "none" }>, outdated: readonly string[] | null): Line {
  const v = state.version;
  switch (state.kind) {
    case "available":
      return availableLine(offerText(v, state.serverLacks, outdated), state.serverLacks, state.blocked);
    case "checking":
      return { text: `Checking whether version ${v} can be installed…`, install: null, dismiss: false };
    case "installing":
      return { text: `Downloading version ${v}…`, install: null, dismiss: false };
    case "failed":
      if (state.reason === "signature") {
        return { text: `Version ${v} was not installed: its signature does not match.`, install: null, dismiss: true };
      }
      return {
        text: state.reason === "download" ? `Version ${v} could not be downloaded.` : `Version ${v} could not be installed.`,
        install: "Try again",
        dismiss: true,
      };
  }
}

/**
 * Offers a newer version of the app along the bottom of the window. It never
 * restarts the app by itself. It gives the row to a lost or refused
 * connection, the more urgent. It shares the row with the connection banner's
 * "server lacks something" line and takes it whenever it has a state to show:
 * then it offers no Dismiss, as updating the app may be the fix. With nothing
 * to offer, the row says once that the app was updated.
 */
export function UpdateBanner() {
  const state = useUpdateState();
  const connection = useConnection();
  const outdated = useOutdated();
  const screens = useOutdatedScreens();
  const notes = useOfferedNotes();
  useEffect(() => startUpdateChecks(), []);
  if (connection !== "ok") return null;
  if (state.kind === "none") return outdated ? null : <UpdatedLine />;
  const { text, install, dismiss } = updateLine(state, outdated ? screens : null);
  return (
    <div className="conn-banner update-banner" role="status">
      <span>{text}</span>
      {notes !== null && (
        <button className="linkbtn" onClick={openOfferNotes}>
          What&apos;s new
        </button>
      )}
      {install && (
        <button className="linkbtn" onClick={() => void installUpdate()}>
          {install}
        </button>
      )}
      {dismiss && !outdated && (
        <button className="linkbtn" onClick={dismissUpdate}>
          Dismiss
        </button>
      )}
    </div>
  );
}
