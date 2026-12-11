import { useUpdateAnswer, useUpdateState, type UpdateAnswer } from "../appUpdate";
import { retryNow, useConnection } from "../connection";
import { useOutdated, useOutdatedScreens } from "../serverAge";
import "./ConnectionBanner.css";

/**
 * One line along the bottom of the window while the app cannot hear the server,
 * or while the server lacks something the app asked of it. A lost or
 * refused connection takes the line over: it is the more urgent of the two.
 * While the server lacks something it leaves the row to the update banner
 * whenever that one has a state to show, since the app's own update may be the
 * fix. It shows nothing otherwise: there is no "online" indicator.
 */
export function ConnectionBanner({ onSignIn }: { onSignIn: () => void }) {
  const connection = useConnection();
  const outdated = useOutdated();
  const screens = useOutdatedScreens();
  const update = useUpdateState();
  const answer = useUpdateAnswer();
  if (connection === "ok") {
    if (!outdated || update.kind !== "none") return null;
    return (
      <div className="conn-banner" role="status">
        <span>
          {mismatch(answer)}
          {affected(screens)}
        </span>
      </div>
    );
  }
  return (
    <div className="conn-banner" role="status">
      {connection === "refused" ? (
        <>
          <span>Signed out of the server.</span>
          <button className="linkbtn" onClick={onSignIn}>
            Sign in
          </button>
        </>
      ) : (
        <>
          <span>Connection to the server lost. Reconnecting…</span>
          <button className="linkbtn" onClick={retryNow}>
            Retry now
          </button>
        </>
      )}
    </div>
  );
}

/**
 * Blames the server only once the app knows no newer version of itself
 * exists; until then, or when it could not find out, it blames neither side.
 */
function mismatch(answer: UpdateAnswer): string {
  if (answer === "none" || answer === "unasked") return "This server is older than the app needs. Update the server.";
  return "The app and the server are not the same version. They should match.";
}

/** How many screens the line names before it only counts the rest. */
const NAMED_SCREENS = 3;

/** " Affected: Tasks, Agents and 2 more." or nothing when no screen is known. */
export function affected(screens: readonly string[]): string {
  if (screens.length === 0) return "";
  const named = screens.slice(0, NAMED_SCREENS).join(", ");
  const rest = screens.length - NAMED_SCREENS;
  return rest > 0 ? ` Affected: ${named} and ${rest} more.` : ` Affected: ${named}.`;
}
