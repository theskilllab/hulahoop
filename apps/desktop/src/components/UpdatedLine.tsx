import { dismissUpdated, openInstalledNotes, useWhatsNew } from "../whatsNew";
import "./ConnectionBanner.css";
import "./UpdateBanner.css";

/**
 * "Updated to …" in the banner's row, the first time the app starts on a
 * version whose notes were saved. `UpdateBanner` decides when the row is free.
 */
export function UpdatedLine() {
  const { updatedTo } = useWhatsNew();
  if (updatedTo === null) return null;
  return (
    <div className="conn-banner update-banner" role="status">
      <span>Updated to {updatedTo}.</span>
      <button className="linkbtn" onClick={openInstalledNotes}>
        What&apos;s new
      </button>
      <button className="linkbtn" onClick={dismissUpdated}>
        Dismiss
      </button>
    </div>
  );
}
