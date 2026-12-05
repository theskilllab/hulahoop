import { useEffect } from "react";
import { dismissUpdate, installUpdate, startUpdateChecks, useUpdateState, type UpdateState } from "../appUpdate";
import { useConnection } from "../connection";
import { useOutdated } from "../serverAge";
import "./ConnectionBanner.css";
import "./UpdateBanner.css";

const LOCAL_RUN = " A local run is active; it installs when the run has finished.";

interface Line {
  text: string;
  /** The label of the button that installs, or null when there is none. */
  install: string | null;
  dismiss: boolean;
}

function line(state: Exclude<UpdateState, { kind: "none" }>): Line {
  const v = state.version;
  switch (state.kind) {
    case "available": {
      const offer = state.serverLacks
        ? `Version ${v} needs a newer server. Update the server first.`
        : `Version ${v} is available.`;
      return {
        text: state.localRun ? offer + LOCAL_RUN : offer,
        install: state.serverLacks ? "Update anyway" : "Restart to update",
        dismiss: true,
      };
    }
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
 * restarts the app by itself. It gives the row to the connection banner while
 * that one has something to say: a lost connection is the more urgent.
 */
export function UpdateBanner() {
  const state = useUpdateState();
  const connection = useConnection();
  const outdated = useOutdated();
  useEffect(() => startUpdateChecks(), []);
  if (state.kind === "none" || connection !== "ok" || outdated) return null;
  const { text, install, dismiss } = line(state);
  return (
    <div className="conn-banner update-banner" role="status">
      <span>{text}</span>
      {install && (
        <button className="linkbtn" onClick={() => void installUpdate()}>
          {install}
        </button>
      )}
      {dismiss && (
        <button className="linkbtn" onClick={dismissUpdate}>
          Dismiss
        </button>
      )}
    </div>
  );
}
