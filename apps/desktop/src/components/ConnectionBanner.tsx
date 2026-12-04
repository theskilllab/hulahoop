import { retryNow, useConnection } from "../connection";
import "./ConnectionBanner.css";

/**
 * One line along the bottom of the window while the app cannot hear the server.
 * It shows nothing while connected: there is no "online" indicator.
 */
export function ConnectionBanner({ onSignIn }: { onSignIn: () => void }) {
  const connection = useConnection();
  if (connection === "ok") return null;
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
